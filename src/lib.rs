//! DEFLATE (RFC 1951), zlib (RFC 1950) and gzip (RFC 1952). This is an early work in progress: there are only two levels of
//! compression, 0 (stored) and 1, and a simple match finder still stands in for the real one.
//!
//! ```
//! use zmash::{Compressor, Decompressor, Format};
//!
//! let data = b"hello hello hello hello";
//! let packed = Compressor::new(1).unwrap().compress_to_vec(Format::Gzip, data);
//! let mut out = [0; 23];
//! let done = Decompressor::new().decompress(Format::Gzip, &packed, &mut out).unwrap();
//! assert_eq!((done.read, done.written), (packed.len(), data.len()));
//! assert_eq!(&out, data);
//! ```
//!
//! # Unsafe code
//!
//! It is denied everywhere except in the modules that say `#[allow(unsafe_code)]` below, and each block in there says why
//! it is sound. Those modules are as small as possible, and everything that they offer to the others is safe to call.
//! `prof` has some, too. It only exists for this repository's own tools, and reads the CPU's clock.
#![no_std]
#![deny(unsafe_code, unsafe_op_in_unsafe_fn, clippy::undocumented_unsafe_blocks)]
#![warn(missing_docs)]

extern crate alloc;
#[cfg(any(test, feature = "std"))]
extern crate std;

#[macro_use]
mod prof;
mod common;
#[allow(unsafe_code)] // calls code for the CPU's features after checking for them
#[macro_use]
mod cpu;
#[allow(unsafe_code)] // SIMD loads and stores, zeroed memory
#[macro_use]
mod mem;
mod checksum;
mod deflate;
mod inflate;

pub use checksum::{adler32, crc32};
pub use deflate::{Compressor, MAX_LEVEL, MIN_LEVEL, NoSpace, compress_bound};
pub use inflate::{DecompressError, Decompressed, Decompressor};

/// What is around the compressed data
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// Nothing: bare DEFLATE data
    Raw,
    /// A zlib header, and an Adler-32 checksum at the end
    Zlib,
    /// A gzip header, and a CRC-32 checksum and the size at the end
    Gzip,
}

/// For this repository's own tests and tools. Anything in here can change at any time.
#[doc(hidden)]
pub mod internals {
    pub use crate::cpu::{cpu_features, limit_cpu_features};
    #[cfg(feature = "prof")]
    pub use crate::prof::{Counters, take_counters, tick};
}

/// Tests the example in the README.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct Readme;
