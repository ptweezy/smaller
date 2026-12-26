//! Turns the records that the lanes leave into output.
//!
//! A lane finds out where symbols are, but not where their output goes, or what was written before. So for every step it
//! only leaves a record:
//! - `entry`: the litlen entry (see `tables.rs`)
//! - `rest`: the next 32 bits of the input after what the entry uses, so from the offset code on
//!
//! Except on x86-64 (see [`HAS_X`]), a record has three parts:
//! - `entry`: the same
//! - `rest`: 32 bits of the input from the start of the step on
//! - `x`: what [`offset_x`] says about the offset, but in bits 0–7 are the bits of the whole step. So the shifts that get the
//!   offset's extra bits out of `rest` are the same.
//!
//! If there is no offset, but the code of another literal in the bits behind the entry, the step has taken that one, too. `x`,
//! or the table `offset_x`, says so.
//!
//! Steps that the tables can't resolve are finished by `store.rs`. Their records look like this:
//! - a literal or the end of the block, with a long code: like an entry of the table, but with up to 15 bits used. There is no
//!   other literal.
//! - a match: with `x`, a normal entry, `rest` is 0, and `x` has the offset and no extra bits. Without, `entry` has
//!   `SPECIAL | LONG`, the literal in bits 16–23, the bytes of output (including the literal) - 3 in bits 24–31, and in bits
//!   0–5 the bits that the whole step uses, while 9–12 are 0. `rest` has the number of literals (0 or 1) in bit 8, the
//!   offset - 1 in bits 16–31, and 0 in bits 0–7.
//! - no valid code: [`UNKNOWN`]` | 1`
use super::single::Output;
use super::store::PARTS;
use super::tables::*;
use crate::common::*;

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod avx2;
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
mod groups;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod neon;
#[cfg(any(
    test,
    not(any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
    ))
))]
mod plain;
#[cfg(test)]
mod simple;
#[cfg(test)]
mod tests;

/// What the versions with SIMD instructions work on. If the output is smaller than this, they need a copy of it in such a buffer.
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
pub(super) use groups::Window;
/// The plain code can work on any output.
#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
pub(super) type Window = [u8; 0];

/// The parts of records of steps that follow each other: all slices have the same length.
#[derive(Clone, Copy)]
pub(super) struct Records<'a>(pub(super) [&'a [u32]; PARTS]);

impl<'a> Records<'a> {
    #[inline(always)]
    fn len(self) -> usize {
        self.0[0].len()
    }
    /// All but the first n records
    #[inline(always)]
    fn skip(self, n: usize) -> Records<'a> {
        Records(self.0.map(|part| part.get(n..).unwrap_or_default()))
    }
}

/// Why the replay has stopped
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum End {
    /// All records are done.
    Done,
    /// The next one is the end of the block.
    Block,
    /// The next one is invalid, or it is one of the last few that there is room for.
    Other,
}

/// Writes the output of the records. Returns how many of them are done, and why it has stopped. Something behind the end of the
/// output can change, too. For the versions with SIMD instructions, the buffer has at least the size of [`Window`].
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
pub(super) fn replay(cpu: crate::cpu::Avx2, t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    avx2::replay(cpu, t, records, out)
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
pub(super) fn replay(cpu: crate::cpu::Neon, t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    neon::replay(cpu, t, records, out)
}
#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
pub(super) fn replay(_: super::lanes_plain::AnyCpu, t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    plain::replay(t, records, out)
}
