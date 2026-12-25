//! Decompression: the formats around the compressed data, and the blocks in it
use crate::Format;
use crate::checksum::{checksum, crc32};
use crate::common::*;
use crate::mem::zeroed;
use DecompressError::{BadData, NoSpace, Truncated};
use alloc::boxed::Box;
use header::PreTable;
use input::{Input, Tail};
use single::Output;
use tables::{Scratch, StaticTables, Tables};

mod header;
mod input;
mod replay;
mod single;
mod tables;

/// Why decompression failed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecompressError {
    /// The input is invalid, its checksum is wrong, or it needs a preset dictionary, which isn't supported.
    BadData,
    /// The input ends before the stream does.
    Truncated,
    /// The output buffer is too small.
    NoSpace,
}

impl core::fmt::Display for DecompressError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            DecompressError::BadData => "the compressed data is invalid",
            DecompressError::Truncated => "the compressed data ends too early",
            DecompressError::NoSpace => "the output buffer is too small",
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
pub struct Decompressor {
    state: Box<State>,
}
zeroable! {
    #[repr(C, align(64))]
    struct State {
        tables: Tables,
        static_tables: StaticTables,
        pre: PreTable,
        scratch: Scratch,
        tail: Tail,
        small: [u8; SMALL_OUTPUT + single::ROOM],
    }
}
/// Up to this size, the output is made in a buffer of our own, where it doesn't matter if a copy goes past the end.
const SMALL_OUTPUT: usize = 2048;

impl Decompressor {
    /// Allocates the memory for the tables.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Decompressor {
        Decompressor::try_new().expect("out of memory")
    }
    /// The same, but returns `None` if there isn't enough memory.
    pub fn try_new() -> Option<Decompressor> {
        Some(Decompressor { state: zeroed()? })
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
        let (read, written) = self.state.inflate(&input[header..], output)?;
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

impl State {
    /// Decodes DEFLATE data. Returns the number of bytes read and written.
    fn inflate(&mut self, input: &[u8], out: &mut [u8]) -> Result<(usize, usize), DecompressError> {
        let State { tables, static_tables, pre, scratch, tail, small } = self;
        let mut s = Input::new(input, tail);
        let max = out.len();
        if max > SMALL_OUTPUT {
            let mut out = Output { data: out, at: 0, max };
            blocks(tables, static_tables, pre, scratch, &mut s, &mut out)?;
            return Ok((s.used(), out.at));
        }
        let mut o = Output { data: small, at: 0, max };
        blocks(tables, static_tables, pre, scratch, &mut s, &mut o)?;
        out[..o.at].copy_from_slice(&o.data[..o.at]);
        Ok((s.used(), o.at))
    }
}

/// Decodes all blocks.
fn blocks(
    tables: &mut Tables,
    static_tables: &mut StaticTables,
    pre: &mut PreTable,
    scratch: &mut Scratch,
    s: &mut Input,
    out: &mut Output,
) -> Result<(), DecompressError> {
    let mut size = usize::MAX; // of the last dynamic block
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
                let t = prof!(tables, static_tables.get(&mut tables.codes));
                prof!(single, single::decode(t, s, out))?;
            }
            BLOCK_DYNAMIC => {
                let ok = prof!(header, tables.codes.read(pre, s.data, &mut s.pos));
                if s.pos > s.end {
                    return Err(Truncated);
                }
                if !ok {
                    return Err(BadData);
                }
                // This one is probably no larger. The input may go on behind the stream, but there is no more output.
                prof!(tables, tables.build(scratch, size.min(s.bytes_left()).min(out.max - out.at)));
                let start = s.used();
                prof!(single, single::decode(tables.view(), s, out))?;
                size = s.used() - start;
            }
            _ => return Err(BadData),
        }
        if b & 1 != 0 {
            return Ok(());
        }
    }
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
