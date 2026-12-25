//! Decompression
use crate::Format;

/// Why decompression failed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecompressError {
    /// The input is invalid, or its checksum is wrong.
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
pub struct Decompressor {}

impl Decompressor {
    /// Allocates the memory for the tables.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Decompressor {
        Decompressor {}
    }

    /// Decompresses one stream (for gzip: one member) from the start of `input`. After an error, the contents of
    /// `output` are unspecified.
    pub fn decompress(
        &mut self,
        format: Format,
        input: &[u8],
        output: &mut [u8],
    ) -> Result<Decompressed, DecompressError> {
        let _ = (format, input, output);
        Err(DecompressError::BadData)
    }
}
