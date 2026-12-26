//! Decompression: the formats around the compressed data, and the blocks in it
//!
//! The decoder can stop wherever the input or the room for the output ends, and go on from there later: in front of a
//! stream's header, a block's header, a symbol or the trailer, or inside of a stored block. [`Place`] is what it has to
//! remember then, together with the tables. Decompression in one go ([`Decompressor`]) and in pieces
//! ([`StreamDecompressor`]) use the same code. The first one only has everything in view, so that the end of the input or of
//! the output is an error instead of a reason to wait.
use crate::checksum::{adler32, crc32};
use crate::common::*;
use crate::mem::{Own, get, grow, own};
use crate::{Format, Progress, Status};
use DecompressError::{BadData, NoMemory, NoSpace, Truncated};
use alloc::boxed::Box;
use core::mem::replace;
use input::{ASKS, Input, PAD, padded};
use lanes::{Lanes, Parallel};
use single::Output;
use tables::{Large, STATIC, Small};

/// `lanes_fn! { fn name(...) { ... } }` defines a function for the CPUs that the lanes work on. In front of its parameters, it
/// has another one: `cpu` of the loop.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
macro_rules! lanes_fn {
    ($($f:tt)*) => { simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt"; $($f)* } };
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
macro_rules! lanes_fn {
    ($($f:tt)*) => { simd_fn! { Neon = "neon"; $($f)* } };
}
#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
macro_rules! lanes_fn {
    ($(#[$m:meta])* $v:vis fn $name:ident($($a:ident: $t:ty),* $(,)?) $(-> $r:ty)? $body:block) => {
        $(#[$m])*
        $v fn $name(_: crate::inflate::lanes_plain::AnyCpu, $($a: $t),*) $(-> $r)? $body
    };
}

/// The functions in `features! { ... }` can only be called by others that need the same features of the CPU, such as those of `lanes_fn!`.
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
macro_rules! features {
    ($($f:item)*) => {$(
        #[cfg_attr(target_arch = "x86_64", target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt"))]
        #[cfg_attr(target_arch = "aarch64", target_feature(enable = "neon"))]
        $f
    )*};
}

#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
mod copy;
mod header;
mod input;
mod lanes;
#[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
mod lanes_plain;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[allow(unsafe_code)] // the loop in assembly
mod lanes_x86;
#[cfg(feature = "std")]
mod reader;
mod replay;
mod scan;
mod single;
mod step_bits;
mod store;
mod stream;
mod tables;
#[cfg(test)]
mod tests;

#[cfg(feature = "std")]
pub use reader::DecompressReader;
pub use stream::StreamDecompressor;

/// Why decompression failed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecompressError {
    /// The input is invalid, its checksum is wrong, or it needs a preset dictionary that it didn't get.
    BadData,
    /// The input ends before the stream does. This is also what comes out if the last few bits are already wrong, or a header or
    /// trailer that isn't complete: more input would show that.
    Truncated,
    /// The output buffer is too small.
    NoSpace,
    /// There isn't enough memory. A [`Decompressor`] and a [`StreamDecompressor`] get what they need when they first need it.
    NoMemory,
}

impl core::fmt::Display for DecompressError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            DecompressError::BadData => "the compressed data is invalid",
            DecompressError::Truncated => "the compressed data ends too early",
            DecompressError::NoSpace => "the output buffer is too small",
            DecompressError::NoMemory => "there isn't enough memory",
        })
    }
}
impl core::error::Error for DecompressError {}

#[cfg(feature = "std")]
impl From<DecompressError> for std::io::Error {
    fn from(e: DecompressError) -> std::io::Error {
        use std::io::ErrorKind::*;
        let kind = match e {
            DecompressError::BadData => InvalidData,
            DecompressError::Truncated => UnexpectedEof,
            DecompressError::NoSpace => WriteZero,
            DecompressError::NoMemory => return OutOfMemory.into(), // with no more memory for this
        };
        std::io::Error::new(kind, e)
    }
}

/// What [`Decompressor::decompress`] has done
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Decompressed {
    /// Bytes of the input that belong to the stream. There can be more behind it.
    pub read: usize,
    /// Bytes of output
    pub written: usize,
}

/// Decompresses any number of buffers.
///
/// It gets its memory when it first needs it, and keeps it for the next buffers, so a new one costs nothing. That is up to 20 KB,
/// and for larger blocks up to 260 KB more, or 430 KB on 64-bit ARM. Without those, it works, too, just not as fast.
#[derive(Default)]
pub struct Decompressor {
    engine: Engine,
    /// First comes the space for the end of the input. Behind it, small outputs are made: there, it doesn't matter if a copy goes past
    /// the end, and the lanes need an output of a certain size.
    buffer: Option<Box<[u8]>>,
}
/// So much of `buffer` is for the end of the input: a block's header that isn't complete has up to 287 bytes, and nothing else that has to
/// be there as a whole is longer.
const TAIL: usize = 1024;
/// So much is for outputs of up to 2048 bytes.
const SMALL_OUTPUT: usize = 2048 + single::ROOM;

impl Decompressor {
    /// This doesn't allocate anything yet.
    pub const fn new() -> Decompressor {
        Decompressor { engine: Engine::new(), buffer: None }
    }

    /// Decompresses one stream (for gzip: one member) from the start of `input`. What is in `output` behind the bytes that
    /// it says are written can change, too, and after an error, all of it.
    pub fn decompress(
        &mut self,
        format: Format,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<Decompressed, DecompressError> {
        let is_first = self.buffer.is_none();
        let max = output.len();
        let mut own = size_of::<replay::Window>();
        if max + single::ROOM <= SMALL_OUTPUT {
            own = SMALL_OUTPUT;
        } else if max >= own || is_first && input.len() < lanes::INPUT_MIN_NEW as usize / 8 {
            own = 0; // New memory for it would take longer than what the lanes save.
        }
        let buffer = grow(self.buffer.get_or_insert_default(), TAIL + own).ok_or(NoMemory)?;
        let (tail, buffer) = buffer.split_first_chunk_mut::<TAIL>().ok_or(NoMemory)?;
        let (data, to) = if own == 0 { (output, Default::default()) } else { (buffer, output) };
        let (mut place, mut out) = (Place::new(format, is_first), Output { data, at: 0, max });
        // All but the last bytes are decoded where they are, and those from a copy with something behind it.
        let mut pos = 0;
        loop {
            no_unrolling();
            let rest = input.get((pos >> 3) as usize..).unwrap_or_default();
            let copy = padded(tail, 0, rest);
            let is_end = copy.is_some();
            let mut s = Input::new(copy.unwrap_or(rest), pos & 7, false);
            if is_end && !ASKS {
                s.near = s.data.len();
            }
            let result = self.engine.run(&mut place, &mut s, &mut out);
            pos = (pos & !7) + s.pos;
            if is_end || result != Err(Truncated) {
                result?;
                break;
            }
        }
        if let (Some(to), Some(from)) = (to.get_mut(..out.at), out.data.get(..out.at)) {
            to.copy_from_slice(from);
        }
        Ok(Decompressed { read: pos.div_ceil(8) as usize, written: out.at })
    }
}

/// What comes next in a stream
#[derive(Clone, Copy, PartialEq)]
enum Stage {
    /// Its header
    Header,
    /// The header of a block, after the optional fields of a gzip header that are left
    Block,
    /// The rest of a stored block
    Stored,
    /// The rest of a static block
    Static,
    /// The first symbol of a dynamic block, or of the rest of a long static one: its codes are there, but not its tables.
    Codes,
    /// The rest of such a block
    Symbols,
    /// What is behind the last block
    Trailer,
}

/// Where in a stream the decoder is, and what it has to know there about the part before
struct Place {
    format: Format,
    stage: Stage,
    /// This block is the last one.
    is_last: bool,
    /// What is still to come of a gzip header, from the lowest bit on: the two bytes with the size of the extra field, its other bytes, name,
    /// comment, CRC
    fields: u8,
    /// Bytes that are left of a stored block, or of the gzip header's extra field
    left: usize,
    /// Whether to decode in lanes
    parallel: Parallel,
    /// The checksum of the output so far. Before that, of the gzip header
    sum: u32,
    /// The size of the output so far, as far as gzip counts it
    size: u32,
    /// These two are only for the output up to here.
    summed: usize,
    /// The Adler-32 of the preset dictionary, if there is one in front of the output of a zlib stream
    dictionary: Option<u32>,
}

impl Place {
    /// In front of a stream, which can be the first one
    const fn new(format: Format, is_first: bool) -> Place {
        Place {
            format,
            stage: Stage::Header,
            is_last: false,
            fields: 0,
            left: 0,
            parallel: Parallel::new(is_first),
            sum: 0,
            size: 0,
            summed: 0,
            dictionary: None,
        }
    }

    /// Adds all output that is new to the checksum: what is in `data` up to `end`.
    #[inline(never)]
    fn sum_up(&mut self, data: &[u8], end: usize) {
        let new = data.get(self.summed..end).unwrap_or_default();
        self.sum = match self.format {
            Format::Raw => 0,
            Format::Zlib => adler32(self.sum, new),
            Format::Gzip => crc32(self.sum, new),
        };
        self.size = self.size.wrapping_add(new.len() as u32);
        self.summed = end;
    }

    /// Reads the header of a zlib or gzip stream, without its optional fields.
    fn header(&mut self, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
        if self.format == Format::Gzip {
            // It starts at a whole byte.
            let head: &[u8; 10] = s.bytes().first_chunk().ok_or(Truncated)?;
            let flags = head[3];
            if head[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
                return Err(BadData);
            }
            if flags & !1 != 0 {
                self.sum = crc32(0, head);
                self.fields = (flags >> 2 & 1) * 7 | flags & 0x18 | (flags & 2) << 4;
            }
            s.pos += 80;
            return Ok(());
        }
        let start = s.pos;
        let head = s.take(2)?;
        if !((head & 255) << 8 | head >> 8).is_multiple_of(31) || head & 0x8f != 8 {
            return Err(BadData);
        }
        if head & 0x2000 != 0 {
            // It needs a preset dictionary.
            let ours = self.dictionary.ok_or(BadData)?;
            if s.take(4).inspect_err(|_| s.pos = start)?.swap_bytes() != ours {
                return Err(BadData);
            }
        } else if self.dictionary.take().is_some() {
            // Then nothing in the stream may refer to the one that is there. This starts again without it.
            (s.pos, out.at, self.summed) = (start, 0, 0);
            return Err(NoSpace);
        }
        self.sum = 1;
        Ok(())
    }

    /// Goes past the optional fields of a gzip header. They can be longer than what is there at a time.
    #[cold]
    #[inline(never)]
    fn fields(&mut self, s: &mut Input) -> Result<(), DecompressError> {
        while self.fields != 0 {
            let field = self.fields & self.fields.wrapping_neg();
            if field == 4 && self.left == 0 {
                self.fields -= field;
                continue;
            }
            if field == 32 {
                if s.take(2)? != self.sum & 0xffff {
                    return Err(BadData);
                }
                break;
            }
            let byte = s.take(1)? as u8;
            self.sum = crc32(self.sum, &[byte]);
            if field < 4 {
                self.left = self.left >> 8 | (byte as usize) << 8;
            } else if field == 4 {
                self.left -= 1;
                continue;
            } else if byte != 0 {
                continue; // The name and the comment end with a zero.
            }
            self.fields -= field;
        }
        (self.fields, self.sum) = (0, 0);
        Ok(())
    }

    /// Copies what is there of a stored block, as far as there is room.
    fn stored(&mut self, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
        let (from, room) = (s.bytes(), out.data.get_mut(out.at..out.max).unwrap_or_default());
        let n = self.left.min(from.len()).min(room.len());
        room[..n].copy_from_slice(&from[..n]);
        out.at += n;
        s.pos += 8 * n as u64;
        self.left -= n;
        match self.left {
            0 => Ok(()),
            _ if n == from.len() => Err(Truncated),
            _ => Err(NoSpace),
        }
    }

    /// Checks what comes behind the last block.
    fn trailer(&mut self, s: &mut Input, out: &Output) -> Result<(), DecompressError> {
        if self.format == Format::Raw {
            return Ok(());
        }
        self.sum_up(out.data, out.at);
        s.pos = s.pos.next_multiple_of(8);
        let found = s.peek(); // all 8 bytes, because this is the start of one
        let (bits, is_right) = if self.format == Format::Gzip {
            (64, found == self.sum as u64 | (self.size as u64) << 32)
        } else {
            (32, (found as u32).swap_bytes() == self.sum)
        };
        if s.pos + bits > s.end {
            return Err(Truncated);
        }
        s.pos += bits;
        if is_right { Ok(()) } else { Err(BadData) }
    }
}

/// The decoder's own memory, as soon as it needs it
#[derive(Default)]
struct Engine {
    /// For blocks with codes of their own. While it is inside of one, these are its tables.
    small: Option<Box<Small>>,
    /// For blocks of more than about 1 KB
    large: Option<Box<Large>>,
    lanes: Option<Box<Lanes>>,
    /// See [`Own`].
    static_tables: Own<Small>,
}

impl Engine {
    const fn new() -> Engine {
        Engine { small: None, large: None, lanes: None, static_tables: own() }
    }

    /// Goes on from `p` as far as the input and the room for output allow. `Truncated` and `NoSpace` say that one of them is
    /// used up. If this is a piece of the input, it can go on later with more of it, and with more room.
    fn run(&mut self, p: &mut Place, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
        if p.stage == Stage::Header {
            if p.format != Format::Raw {
                p.header(s, out)?;
            }
            p.stage = Stage::Block;
        }
        if p.fields != 0 {
            p.fields(s)?;
        }
        while p.stage != Stage::Trailer {
            if p.stage == Stage::Block {
                let start = s.pos;
                p.stage = self.block(p, s).inspect_err(|_| s.pos = start)?;
            }
            self.symbols(p, s, out)?;
            debug_assert!(s.pos <= s.end && out.at <= out.max, "a block that isn't there as a whole, or doesn't fit");
            if out.at - p.summed >= 32768 {
                p.sum_up(out.data, out.at); // while it is still in the cache
            }
            p.stage = if p.is_last { Stage::Trailer } else { Stage::Block };
        }
        p.trailer(s, out)
    }

    /// Reads a block's header.
    fn block(&mut self, p: &mut Place, s: &mut Input) -> Result<Stage, DecompressError> {
        let b = s.peek() as u32;
        if s.pos + 3 > s.end {
            return Err(Truncated);
        }
        s.pos += 3;
        p.is_last = b & 1 != 0;
        match b >> 1 & 3 {
            BLOCK_STORED => {
                let size = s.take(4)?;
                p.left = size as u16 as usize;
                if size >> 16 == !size & 0xffff { Ok(Stage::Stored) } else { Err(BadData) }
            }
            BLOCK_STATIC => Ok(Stage::Static),
            BLOCK_DYNAMIC => {
                let t = get(&mut self.small).ok_or(NoMemory)?;
                // The table can have this space, because the other one that it belongs to comes later.
                let space = t.litlen.first_chunk_mut().unwrap();
                let ok = prof!(header, t.codes.read(space, s.data, &mut s.pos, 286));
                if s.pos > s.end {
                    return Err(Truncated);
                }
                if ok { Ok(Stage::Codes) } else { Err(BadData) }
            }
            _ => Err(BadData),
        }
    }

    /// Decodes a block whose header has been read.
    fn symbols(&mut self, p: &mut Place, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
        if p.stage == Stage::Stored {
            return p.stored(s, out);
        }
        if p.stage == Stage::Static {
            let max = out.max;
            out.max = max.min(out.at + STATIC_MAX);
            let t = STATIC.get(&mut self.static_tables).ok_or(NoMemory)?;
            let result = prof!(single, single::decode(t, None, s, out));
            let is_short = out.max == max || result != Err(NoSpace);
            out.max = max;
            if is_short {
                return result;
            }
            get(&mut self.small).ok_or(NoMemory)?.set_static();
            p.stage = Stage::Codes;
        }
        let is_new = replace(&mut p.stage, Stage::Symbols) == Stage::Codes;
        let Engine { small, large, lanes, .. } = self;
        let t = small.as_deref_mut().ok_or(NoMemory)?;
        p.parallel.block(lanes, t, large, is_new, p.is_last, s, out)
    }
}

/// If a static block is longer than this, the rest is worth the tables of other blocks, and lanes.
const STATIC_MAX: usize = 8192;
