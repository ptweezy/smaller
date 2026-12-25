//! Compression: match finders, and [`block`], which turns their matches into bits
mod bits;
mod block;
mod codes;
mod greedy;
mod header;
mod tables;
#[cfg(test)]
mod tests;

use crate::Format;
use crate::checksum::checksum;
use crate::common::*;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use block::{STORED_MAX, Stream};
use greedy::Greedy;

/// Stores the data without compressing it
pub const MIN_LEVEL: u32 = 0;
/// The highest level
pub const MAX_LEVEL: u32 = 1;

/// The compressed data doesn't fit in the output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoSpace;

impl core::fmt::Display for NoSpace {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("the output buffer is too small")
    }
}
impl core::error::Error for NoSpace {}

/// Compresses any number of buffers with one level.
pub struct Compressor {
    level: u32,
    /// For level 1
    greedy: Option<Box<Greedy>>,
}

impl Compressor {
    /// Returns `None` if there is no such level, or no memory.
    pub fn new(level: u32) -> Option<Compressor> {
        match level {
            0 => Some(Compressor { level, greedy: None }),
            1 => Some(Compressor { level, greedy: Some(Greedy::new()?) }),
            _ => None,
        }
    }

    /// Compresses `input` as one complete stream and returns its size. It always fits if `output` has at least
    /// [`compress_bound`] bytes.
    pub fn compress(&mut self, format: Format, input: &[u8], output: &mut [u8]) -> Result<usize, NoSpace> {
        let (head, tail) = match format {
            Format::Raw => (0, 0),
            Format::Zlib => (2, ZLIB_OVERHEAD - 2),
            Format::Gzip => (10, GZIP_OVERHEAD - 10),
        };
        let room = output.len().checked_sub(tail).ok_or(NoSpace)?;
        let out = output.get_mut(head..room).ok_or(NoSpace)?;
        let end = head
            + match &mut self.greedy {
                Some(greedy) => greedy.compress(input, out)?,
                None => {
                    let mut stream = Stream::new(input, out);
                    stream.store(input.len(), true)?;
                    stream.finish()
                }
            };
        match format {
            Format::Raw => (),
            Format::Zlib => {
                let flags = match self.level {
                    0..=1 => 0x01,
                    2..=5 => 0x5e,
                    6 => 0x9c,
                    _ => 0xda,
                };
                put(output, 0, [0x78, flags]);
                put(output, end, checksum(format, input).to_be_bytes());
            }
            Format::Gzip => {
                put(output, 0, [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255]); // 255 = unknown operating system
                put(output, end, checksum(format, input).to_le_bytes());
                put(output, end + 4, (input.len() as u32).to_le_bytes());
            }
        }
        Ok(end + tail)
    }

    /// The same with a new vector
    pub fn compress_to_vec(&mut self, format: Format, input: &[u8]) -> Vec<u8> {
        let mut v = vec![0; compress_bound(format, input.len())];
        let n = self.compress(format, input, &mut v).unwrap_or(0);
        v.truncate(n);
        v
    }
}

/// The largest size that [`Compressor::compress`] can make out of `len` bytes, with any level
pub fn compress_bound(format: Format, len: usize) -> usize {
    let wrapper = match format {
        Format::Raw => 0,
        Format::Zlib => ZLIB_OVERHEAD,
        Format::Gzip => GZIP_OVERHEAD,
    };
    len + 5 * len.div_ceil(STORED_MAX).max(1) + wrapper
}
