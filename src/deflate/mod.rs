//! Compression: match finders, and [`block`], which turns their matches into bits
#[macro_use]
mod simd;
mod bits;
mod block;
mod codes;
mod counts;
mod greedy;
mod header;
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
use crate::mem::{get, zeroed};
use CompressError::NoMemory;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use bits::{BitWriter, Bits};
use block::{STORED_MAX, Scratch, Segment, Stream, store};
use greedy::Greedy;
use stream::Place;
pub use stream::{Flush, StreamCompressor};
#[cfg(feature = "std")]
pub use writer::CompressWriter;

/// Stores the data without compressing it
pub const MIN_LEVEL: u32 = 0;
/// The highest level
pub const MAX_LEVEL: u32 = 1;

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
/// It gets its memory when it first needs it, and keeps it for the next buffers, so a new one costs nothing.
pub struct Compressor {
    level: u32,
    /// What finds the matches, and what the block encoder needs
    finder: Option<Box<Greedy>>,
    scratch: Option<Box<Scratch>>,
}

impl Compressor {
    /// Returns `None` if there is no such level. This doesn't allocate anything yet.
    pub fn new(level: u32) -> Option<Compressor> {
        (MIN_LEVEL..=MAX_LEVEL).contains(&level).then_some(Compressor { level, finder: None, scratch: None })
    }

    /// Compresses `input` as one complete stream and returns its size. It always fits if `output` has at least
    /// [`compress_bound`] bytes.
    pub fn compress(&mut self, format: Format, input: &[u8], output: &mut [u8]) -> Result<usize, CompressError> {
        Place::new(format).segment(self, Segment::whole(input), Flush::Finish, output)
    }

    /// Compresses one segment of a stream. The segments have to follow each other. It always fits if there is room for the
    /// whole segment in stored blocks behind the bits that are in `out` already.
    fn segment<'a>(&mut self, segment: Segment, mut out: BitWriter<'a>) -> Result<BitWriter<'a>, CompressError> {
        let Segment { input, from, last, known, .. } = segment;
        if self.level == 0 {
            if !known {
                store(&input[from..], last, &mut out)?;
            }
            return Ok(out);
        }
        let (finder, scratch) = (get(&mut self.finder).ok_or(NoMemory)?, get(&mut self.scratch).ok_or(NoMemory)?);
        let mut stream = Stream::go_on(segment, out, scratch);
        finder.compress(&mut stream)?;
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
    len + 5 * blocks + wrapper
}
