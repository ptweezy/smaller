//! What the tests and the fuzzers share
#![allow(dead_code, clippy::new_without_default, clippy::len_without_is_empty)]

pub mod check;
pub mod data;
pub mod flushes;
pub mod harness;
pub mod memory;
pub mod native;
pub mod pieces;
pub mod random;
pub mod reference;
pub mod rng;
pub mod stream;
pub mod subject;
#[cfg(windows)]
pub mod windows;
