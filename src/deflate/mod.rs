//! Compression
use crate::Format;
use crate::checksum::checksum;
use crate::common::*;
use alloc::vec;
use alloc::vec::Vec;

/// Stores the data without compressing it
pub const MIN_LEVEL: u32 = 0;
/// The highest level
pub const MAX_LEVEL: u32 = 0;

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
}

impl Compressor {
    /// Returns `None` if there is no such level.
    pub fn new(level: u32) -> Option<Compressor> {
        (MIN_LEVEL..=MAX_LEVEL).contains(&level).then_some(Compressor { level })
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
        let end = head + compress_stored(input, output.get_mut(head..room).ok_or(NoSpace)?)?;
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

const STORED_MAX: usize = 65535;

/// The largest size that [`Compressor::compress`] can make out of `len` bytes, with any level
pub fn compress_bound(format: Format, len: usize) -> usize {
    let wrapper = match format {
        Format::Raw => 0,
        Format::Zlib => ZLIB_OVERHEAD,
        Format::Gzip => GZIP_OVERHEAD,
    };
    len + 5 * len.div_ceil(STORED_MAX).max(1) + wrapper
}

fn compress_stored(input: &[u8], output: &mut [u8]) -> Result<usize, NoSpace> {
    let size = compress_bound(Format::Raw, input.len());
    let (mut out, mut left) = (output.get_mut(..size).ok_or(NoSpace)?, input);
    loop {
        let (now, rest) = left.split_at(left.len().min(STORED_MAX));
        let n = now.len() as u16;
        put(out, 0, [rest.is_empty() as u8, n as u8, (n >> 8) as u8, !n as u8, (!n >> 8) as u8]);
        out[5..5 + now.len()].copy_from_slice(now);
        if rest.is_empty() {
            return Ok(size);
        }
        (out, left) = (&mut out[5 + now.len()..], rest);
    }
}
