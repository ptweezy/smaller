//! Decompression: the formats around the compressed data, and the blocks in it
use crate::Format;
use crate::checksum::{checksum, crc32};
use crate::common::*;
use crate::mem::get;
use DecompressError::{BadData, NoMemory, NoSpace, Truncated};
use alloc::boxed::Box;
use core::mem::replace;
use input::{Input, TAIL_MAX, TAIL_PAD};
use lanes::{Lanes, Parallel};
use single::Output;
use tables::{Built, LARGE, Large, STATIC, Small, View};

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

mod header;
mod input;
mod lanes;
#[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
mod lanes_plain;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[allow(unsafe_code)] // the loop in assembly
mod lanes_x86;
mod replay;
mod scan;
mod single;
mod step_bits;
mod store;
mod tables;

/// Why decompression failed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecompressError {
    /// The input is invalid, its checksum is wrong, or it needs a preset dictionary, which isn't supported.
    BadData,
    /// The input ends before the stream does. This is also what comes out if the last few bits, or the header of a block that isn't
    /// complete, are already wrong: more input would show that.
    Truncated,
    /// The output buffer is too small.
    NoSpace,
    /// There isn't enough memory. A [`Decompressor`] gets what it needs when it first needs it.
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
/// It gets its memory when it first needs it, and keeps it for the next buffers, so a new one costs nothing. That is 16 KB, and
/// for larger blocks up to 260 KB more, or 430 KB on 64-bit ARM. Without those, it works, too, just not as fast.
#[derive(Default)]
pub struct Decompressor {
    memory: Memory,
    buffers: Option<Box<Buffers>>,
    /// This isn't the first call.
    used: bool,
}
/// For blocks with codes of their own
#[derive(Default)]
struct Memory {
    small: Option<Box<Small>>,
    /// For blocks of more than about 1 KB
    large: Option<Box<Large>>,
    lanes: Option<Box<Lanes>>,
    /// See [`Once::get`](crate::mem::Once::get).
    static_tables: Option<Box<Small>>,
}
zeroable! {
    struct Buffers {
        /// For the end of the input
        tail: [u8; TAIL_MAX + TAIL_PAD],
        /// For small outputs
        small: [u8; SMALL_OUTPUT + single::ROOM],
    }
}
/// Up to this size, the output is made in a buffer of our own, where it doesn't matter if a copy goes past the end.
const SMALL_OUTPUT: usize = 2048;

impl Decompressor {
    /// This doesn't allocate anything yet.
    pub const fn new() -> Decompressor {
        Decompressor {
            memory: Memory { small: None, large: None, lanes: None, static_tables: None },
            buffers: None,
            used: false,
        }
    }

    /// Decompresses one stream (for gzip: one member) from the start of `input`. What is in `output` behind the bytes that
    /// it says are written can change, too, and after an error, all of it.
    pub fn decompress(
        &mut self,
        format: Format,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<Decompressed, DecompressError> {
        let header = match format {
            Format::Raw => 0,
            Format::Zlib => zlib_header(input)?,
            Format::Gzip => gzip_header(input)?,
        };
        let (read, written) = self.inflate(&input[header..], output)?;
        let trailer = &input[header + read..];
        let sum = checksum(format, &output[..written]);
        let size = match format {
            Format::Raw => 0,
            Format::Zlib => {
                let t: &[u8; 4] = trailer.first_chunk().ok_or(Truncated)?;
                if u32::from_be_bytes(*t) != sum {
                    return Err(BadData);
                }
                4
            }
            Format::Gzip => {
                let t: &[u8; 8] = trailer.first_chunk().ok_or(Truncated)?;
                if u64::from_le_bytes(*t) != sum as u64 | (written as u64) << 32 {
                    return Err(BadData);
                }
                8
            }
        };
        Ok(Decompressed { read: header + read + size, written })
    }

    /// Decodes DEFLATE data. Returns the number of bytes read and written.
    fn inflate(&mut self, input: &[u8], out: &mut [u8]) -> Result<(usize, usize), DecompressError> {
        let max = out.len();
        let is_first = !replace(&mut self.used, true);
        let Buffers { tail, small } = get(&mut self.buffers).ok_or(NoMemory)?;
        let mut s = Input::new(input, tail);
        s.enter_tail();
        let is_small = max <= SMALL_OUTPUT;
        let mut o = Output { data: if is_small { &mut *small } else { &mut *out }, at: 0, max };
        blocks(&mut self.memory, is_first, &mut s, &mut o)?;
        let at = o.at;
        if is_small {
            out[..at].copy_from_slice(&small[..at]);
        }
        Ok((s.used(), at))
    }
}

/// Checks a zlib header and returns its size.
fn zlib_header(input: &[u8]) -> Result<usize, DecompressError> {
    let &[a, b] = input.first_chunk().ok_or(Truncated)?;
    // Bit 5 of the second byte: needs a preset dictionary
    let ok = u16::from_be_bytes([a, b]).is_multiple_of(31) && a & 15 == 8 && a >> 4 <= 7 && b & 0x20 == 0;
    if ok { Ok(2) } else { Err(BadData) }
}

/// Checks a gzip header and returns its size.
fn gzip_header(input: &[u8]) -> Result<usize, DecompressError> {
    let head: &[u8; 10] = input.first_chunk().ok_or(Truncated)?;
    let flags = head[3];
    if head[..3] != [0x1f, 0x8b, 8] || flags & 0xe0 != 0 {
        return Err(BadData);
    }
    let mut rest = &input[10..];
    if flags & 4 != 0 {
        // extra field
        let (n, r) = rest.split_first_chunk().ok_or(Truncated)?;
        rest = r.get(u16::from_le_bytes(*n) as usize..).ok_or(Truncated)?;
    }
    for flag in [8, 16] {
        // name, comment
        if flags & flag != 0 {
            let zero = rest.iter().position(|&b| b == 0).ok_or(Truncated)?;
            rest = &rest[zero + 1..];
        }
    }
    if flags & 2 != 0 {
        // CRC-16 of the header
        let (crc, r) = rest.split_first_chunk().ok_or(Truncated)?;
        if u16::from_le_bytes(*crc) != crc32(0, &input[..input.len() - rest.len()]) as u16 {
            return Err(BadData);
        }
        rest = r;
    }
    Ok(input.len() - rest.len())
}

/// Decodes all blocks.
fn blocks(memory: &mut Memory, is_first: bool, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
    let Memory { small, large, lanes, static_tables } = memory;
    let mut parallel = Parallel::new(lanes, is_first);
    loop {
        s.prepare_header();
        if s.pos + 3 > s.end {
            return Err(Truncated);
        }
        let b = s.peek() as u32;
        s.pos += 3;
        match b >> 1 & 3 {
            BLOCK_STORED => stored(s, out)?,
            BLOCK_STATIC => {
                let t = STATIC.get(static_tables).ok_or(NoMemory)?;
                if !prof!(single, decode_static(t.static_view(), s, out))? {
                    let mut t = match get(large) {
                        Some(large) => prof!(tables, t.with_pairs(large, 0)),
                        None => Built::Small(t.static_view()),
                    };
                    parallel.decode(&mut t, b & 1 != 0, s, out)?;
                }
            }
            BLOCK_DYNAMIC => {
                let t = get(small).ok_or(NoMemory)?;
                // The table can have this space, because the other one that it belongs to comes later.
                let space = t.litlen.first_chunk_mut().unwrap();
                let ok = prof!(header, t.codes.read(space, s.data, &mut s.pos, 286));
                if s.pos > s.end {
                    return Err(Truncated);
                }
                if !ok {
                    return Err(BadData);
                }
                // This one is probably no larger than the last ones. The input may go on behind the stream, but there is no more
                // output.
                let expected = (parallel.expected() / 8).min(s.bytes_left().min(out.max - out.at) as u64);
                let large = if expected >= LARGE as u64 { get(large) } else { None };
                let mut t = prof!(tables, t.build(large));
                parallel.decode(&mut t, b & 1 != 0, s, out)?;
            }
            _ => return Err(BadData),
        }
        if b & 1 != 0 {
            return Ok(());
        }
    }
}

/// Decodes a static block. If this returns false, it is a long one that hasn't ended yet, and the rest is worth the tables of other
/// blocks, and lanes.
fn decode_static(t: View, s: &mut Input, out: &mut Output) -> Result<bool, DecompressError> {
    // So much of it is decoded before that, and there has to be at least as much left.
    const PART: usize = 4096;
    let (left, at, max) = (s.bytes_left(), out.at, out.max);
    out.max = max.min(at + PART);
    let is_all = out.max == max;
    let mut result = single::decode(t, s, out);
    out.max = max;
    if !is_all && result == Err(NoSpace) {
        // The loop for static blocks is hard to beat if nearly all symbols are literals of 8 bits.
        let is_plain = 16 * (left - s.bytes_left()) >= 15 * (out.at - at);
        if !is_plain && s.bytes_left().min(max.saturating_sub(out.at)) >= PART {
            return Ok(false);
        }
        result = single::decode(t, s, out);
    }
    result.map(|()| true)
}

fn stored(s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
    let start = s.pos.div_ceil(8) as usize;
    let data = &s.data[..(s.end >> 3) as usize];
    let ([a, b, c, d], rest) = data.get(start..).unwrap_or(&[]).split_first_chunk().ok_or(Truncated)?;
    let len = u16::from_le_bytes([*a, *b]);
    if len != !u16::from_le_bytes([*c, *d]) {
        return Err(BadData);
    }
    let len = len as usize;
    let from = rest.get(..len).ok_or(Truncated)?;
    out.data[..out.max].get_mut(out.at..out.at + len).ok_or(NoSpace)?.copy_from_slice(from);
    out.at += len;
    s.pos = (start + 4 + len) as u64 * 8;
    Ok(())
}
