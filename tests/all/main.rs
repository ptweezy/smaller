//! Tests of the whole library, see tests/README.md.
#[path = "../util/mod.rs"]
mod util;

mod big;
#[cfg(not(miri))]
mod checksum;
#[cfg(not(miri))]
mod compress;
#[cfg(not(miri))]
mod cpu;
#[cfg(not(miri))]
mod decompress;
#[cfg(not(miri))]
mod disk;
#[cfg(not(miri))]
mod ends;
#[cfg(not(miri))]
mod exhaustive;
#[cfg(not(miri))]
mod files;
#[cfg(not(miri))]
mod flushes;
mod interface;
mod itself;
#[cfg(not(miri))]
mod limits;
mod pieces;
mod plain;
#[cfg(all(feature = "std", not(miri)))]
mod readers;
#[cfg(not(miri))]
mod seeds;
#[cfg(not(miri))]
mod slow;
