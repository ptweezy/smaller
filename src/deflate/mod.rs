//! Compression: match finders, and [`block`], which turns their matches into bits
#[macro_use]
mod simd;
mod batches;
mod bits;
mod block;
mod codes;
mod counts;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod fast_arm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod fast_avx2;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
mod fast_plain;
mod header;
mod lanes;
mod middle;
mod small;
mod stream;
mod table;
mod tables;
#[cfg(test)]
mod tests;
mod tokens;
mod write;
#[cfg(feature = "std")]
mod writer;

use crate::Format;
use crate::checksum::{adler32, crc32};
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
use crate::mem::{get, zeroed_bytes};
use CompressError::NoMemory;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use bits::{BitWriter, Bits};
use block::{HISTORY, STORED_MAX, Scratch, Segment, Stream, store};
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use fast_arm::FastArm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use fast_avx2::FastAvx2;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
use fast_plain::FastPlain;
use middle::Middle;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
use middle::chains::Chains;
use stream::Place;
pub use stream::{Flush, StreamCompressor};
#[cfg(feature = "std")]
pub use writer::CompressWriter;

/// Stores the data without compressing it
pub const MIN_LEVEL: u32 = 0;
/// The highest level
pub const MAX_LEVEL: u32 = 8;

/// Why there is no compressed data
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressError {
    /// It doesn't fit in the output.
    NoSpace,
    /// There isn't enough memory. Compressors get what they need when they first need it.
    NoMemory,
}

impl core::fmt::Display for CompressError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            CompressError::NoSpace => "the output buffer is too small",
            CompressError::NoMemory => "there isn't enough memory",
        })
    }
}
impl core::error::Error for CompressError {}

/// The only thing that can go wrong while something is compressed: the output is full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NoSpace;

#[cfg(feature = "std")]
impl From<CompressError> for std::io::Error {
    fn from(e: CompressError) -> std::io::Error {
        match e {
            CompressError::NoSpace => std::io::Error::new(std::io::ErrorKind::WriteZero, e),
            CompressError::NoMemory => std::io::ErrorKind::OutOfMemory.into(),
        }
    }
}

impl From<NoSpace> for CompressError {
    fn from(_: NoSpace) -> CompressError {
        CompressError::NoSpace
    }
}

/// Compresses any number of buffers with one level.
///
/// It gets its memory when it first needs it, and keeps it for the next buffers, so a new one costs nothing. That is up to 0.9 MB
/// at levels 1 to 3, and 1.4 MB from level 4 on. Inputs of up to a few KB need 0.7 MB, most of which is never touched, and
/// 0.3 MB come on top if there are such inputs and larger ones.
pub struct Compressor {
    level: u32,
    /// For small inputs
    small: Option<Box<small::Finder>>,
    /// For all others: a match finder, and what the block encoder needs
    finder: Option<Finder>,
    scratch: Option<Box<Scratch>>,
    /// Whether it's the finder for small inputs that has seen the last segment of the stream, and what was in front of it
    seen: Option<bool>,
    /// How many of the last segments were short ones
    short: u32,
    /// Where the stream begins for the finder that sees it now
    start: usize,
}

/// The match finders for everything but small inputs, and what the level decides
enum Finder {
    /// It looks up one of so many positions.
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    FastAvx2(Avx2, Box<FastAvx2>, usize),
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    FastArm(Box<FastArm>, usize),
    /// It works at two places at once, or only at one.
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    FastPlain(Box<FastPlain>, bool),
    Middle(middle::Cpu, Box<Middle>, middle::Effort),
    /// It tries so many positions for each match.
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    Chains(Box<Chains>, usize),
}

/// Small complete inputs go to a match finder of their own, at every level. So do short messages with a flush after each: it takes
/// over a stream if a segment has at most `TAKES` new bytes, and then keeps it until one has more than `KEEPS`. Without that
/// difference, streams with messages of all sizes would change their finder all the time.
const TAKES: usize = 256;
const KEEPS: usize = small::MOST;
/// So many segments in front of that one have to be short as well, unless the stream starts with it: the finder has to go through
/// what was before it first, which takes as long as some of them.
const MANY: u32 = 4;
/// Unit tests have all levels a second time, from this number on, without the finder for small inputs: otherwise it would
/// take most of the inputs that the others are tested with.
const ALONE: u32 = 100;

/// And a third time from this number on, as if the CPU had none of the SIMD instructions that they need
const PLAIN: u32 = 200;

impl Finder {
    /// Returns `None` if there is no memory. Level 0 doesn't need a finder.
    fn new(number: u32) -> Option<Finder> {
        let (level, plain) = ((number % ALONE).clamp(1, MAX_LEVEL) as usize, cfg!(test) && number > PLAIN);
        if let Some(cpu) = middle::Cpu::get()
            && !plain
        {
            return Some(match level {
                #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
                1..=3 => Finder::FastAvx2(Avx2::get()?, FastAvx2::new()?, 4 - level),
                #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
                1..=3 => Finder::FastArm(FastArm::new()?, 4 - level),
                _ => Finder::Middle(cpu, Middle::new()?, middle::LEVELS[level - 4]),
            });
        }
        #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
        return Some(match level {
            1 | 2 => Finder::FastPlain(FastPlain::new()?, level == 1),
            _ => Finder::Chains(Chains::new()?, 1 << (level - 1)),
        });
        #[cfg(not(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))))]
        None
    }
}

impl Compressor {
    /// Returns `None` if there is no such level. This doesn't allocate anything yet.
    pub fn new(level: u32) -> Option<Compressor> {
        let in_tests = cfg!(test) && level < PLAIN + ALONE && (1..=MAX_LEVEL).contains(&(level % ALONE));
        (level <= MAX_LEVEL || in_tests).then_some(Compressor {
            level,
            small: None,
            finder: None,
            scratch: None,
            seen: None,
            short: MANY,
            start: 0,
        })
    }

    /// Compresses `input` as one complete stream and returns its size. It always fits if `output` has at least
    /// [`compress_bound`] bytes.
    pub fn compress(&mut self, format: Format, input: &[u8], output: &mut [u8]) -> Result<usize, CompressError> {
        Place::new(format).segment(self, Segment::whole(input), Flush::Finish, output)
    }

    /// Gets ready for another stream, which may also begin with a history.
    fn forget(&mut self) {
        (self.seen, self.short, self.start) = (None, MANY, 0);
    }

    /// Compresses one segment of a stream. The segments have to follow each other. It always fits if there is room for the
    /// whole segment in stored blocks behind the bits that are in `out` already.
    fn segment<'a>(&mut self, segment: Segment, mut out: BitWriter<'a>) -> Result<BitWriter<'a>, CompressError> {
        let Segment { input, from, base, last, .. } = segment;
        if self.level == 0 {
            store(&input[from..], last, &mut out)?;
            return Ok(out);
        }
        if from == 0 {
            self.forget();
        }
        let new = input.len() - from;
        self.short = if new <= TAKES { self.short.saturating_add(1) } else { 0 };
        let small = if from == 0 && last {
            // With more bytes, the finders of the first levels are 1.5 to 2 times as fast, and those of the others find more.
            new <= match self.level {
                ..4 => 1024,
                4 => small::MOST,
                _ => 2048,
            }
        } else {
            self.short > MANY || self.seen == Some(true) && new <= KEEPS
        };
        let small = small && (cfg!(not(test)) || self.level < ALONE);
        let seen = self.seen.replace(small);
        if from != 0 && seen != self.seen {
            let start = from.saturating_sub(if small { small::LIMIT } else { HISTORY });
            self.start = base + start;
            let history = Segment { last: false, known: true, ..Segment::whole(&input[start..from]) };
            out = self.run(small, history, out)?;
        }
        // Only the lowest bits matter, so this may go around.
        let base = base.wrapping_sub(self.start) % (1 << 29);
        self.run(small, Segment { base, ..segment }, out)
    }

    /// Compresses a segment with the finder for `small` inputs or with the other one, which has seen everything before.
    fn run<'a>(&mut self, small: bool, segment: Segment, out: BitWriter<'a>) -> Result<BitWriter<'a>, CompressError> {
        let Compressor { small: other, finder, scratch, .. } = self;
        let mut stream = Stream::go_on(segment, out, get(scratch).ok_or(NoMemory)?);
        if small {
            let few = if self.level == 1 { 192 } else { 64 };
            small::compress(get(other).ok_or(NoMemory)?, few, &mut stream)?;
            return Ok(stream.out);
        }
        if finder.is_none() {
            *finder = Finder::new(self.level);
        }
        match finder.as_mut().ok_or(NoMemory)? {
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Finder::FastAvx2(cpu, finder, step) => finder.compress(*cpu, *step, &mut stream)?,
            #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
            Finder::FastArm(finder, step) => finder.compress(*step, &mut stream)?,
            #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
            Finder::FastPlain(finder, two) => finder.compress(*two, &mut stream)?,
            Finder::Middle(cpu, finder, effort) => finder.compress(*cpu, *effort, &mut stream)?,
            #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
            Finder::Chains(finder, tries) => finder.compress(*tries, &mut stream)?,
        }
        Ok(stream.out)
    }

    /// The same with a new vector.
    ///
    /// # Panics
    /// If there isn't enough memory, like everything else that allocates vectors
    pub fn compress_to_vec(&mut self, format: Format, input: &[u8]) -> Vec<u8> {
        let mut v = vec![0; compress_bound(format, input.len())];
        let n = self.compress(format, input, &mut v).expect("there isn't enough memory");
        v.truncate(n);
        v
    }
}

/// The largest size that [`Compressor::compress`] can make out of `len` bytes, with any level
pub const fn compress_bound(format: Format, len: usize) -> usize {
    let wrapper = match format {
        Format::Raw => 0,
        Format::Zlib => ZLIB_OVERHEAD,
        Format::Gzip => GZIP_OVERHEAD,
    };
    let blocks = if len == 0 { 1 } else { len.div_ceil(STORED_MAX) };
    len.saturating_add(5 * blocks + wrapper)
}
