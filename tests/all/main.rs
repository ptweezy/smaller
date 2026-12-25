//! Tests of the whole library, see tests/README.md.
#[path = "../util/mod.rs"]
mod util;

#[cfg(not(miri))]
mod checksum;
#[cfg(not(miri))]
mod compress;
#[cfg(not(miri))]
mod decompress;
#[cfg(not(miri))]
mod exhaustive;
#[cfg(not(miri))]
mod files;
mod huge;
mod interface;
mod plain;
#[cfg(not(miri))]
mod seeds;
#[cfg(not(miri))]
mod slow;
