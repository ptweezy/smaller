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

/// Records of steps that follow each other. All slices have the same length.
#[derive(Clone, Copy)]
pub(super) struct Records<'a> {
    pub(super) entry: &'a [u32],
    pub(super) rest: &'a [u32],
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    pub(super) x: &'a [u32],
}

impl<'a> Records<'a> {
    /// The records from number `from` up to the one in front of number `to`
    #[inline(always)]
    fn part(self, from: usize, to: usize) -> Records<'a> {
        Records {
            entry: &self.entry[from..to],
            rest: &self.rest[from..to],
            #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
            x: &self.x[from..to],
        }
    }
}

/// What [`offset_x`] says about the offset of record i, or about another literal
#[inline(always)]
fn x_of(t: &Large, records: Records, i: usize) -> u32 {
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    let (_, x) = (t, records.x[i]);
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    let x = {
        let both = t.offset_x[records.rest[i] as u8 as usize];
        (if records.entry[i] & NO_OFFSET != 0 { both >> 32 } else { both }) as u32
    };
    x
}

/// Why the replay has stopped
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum End {
    /// All records are done.
    Done,
    /// The next one is the end of the block.
    Block,
    /// The next one is invalid.
    Invalid,
    /// There isn't enough room for the next one to be sure. (It may still fit.)
    Full,
}

/// Writes the output of the records. Returns how many of them are done, and why it has stopped. Something behind the end of the
/// output can change, too.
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

/// Writes the output of record i, whatever it is, to `out[*at..]`.
#[inline(never)]
fn one(t: &Large, records: Records, i: usize, out: &mut [u8], at: &mut usize) -> End {
    let (e, rest, x) = (records.entry[i], records.rest[i], x_of(t, records, i));
    if e & END_OF_BLOCK == END_OF_BLOCK {
        return if e & LONG != 0 { End::Invalid } else { End::Block };
    }
    let (mut num, mut len, mut offset) = ((e >> 6 & 3) as usize, (e >> 24) as usize, offset(x, rest) as usize);
    let mut text = (e >> 16).to_le_bytes();
    if e & NO_OFFSET != 0 {
        text[num] = (x >> 16) as u8;
        (num, len) = (num + (x >> 24 & 1) as usize, 0);
    } else if e & LONG != 0 {
        num = (rest >> 8 & 1) as usize;
        (len, offset) = (len + MIN_MATCH - num, (rest >> 16) as usize + 1);
    } else if num == 3 {
        (num, len) = (0, len + MIN_MATCH);
    }
    let to = *at + num;
    if len != 0 && offset > to {
        return End::Invalid;
    }
    let Some(room) = out.get_mut(..to + len) else { return End::Full };
    room[*at..to].copy_from_slice(&text[..num]);
    let mut done = 0;
    while done < len {
        // What is there of the match repeats itself, so each step can copy twice as much as the one before.
        let n = (offset + done).min(len - done);
        room.copy_within(to - offset..to - offset + n, to + done);
        done += n;
    }
    *at = to + len;
    End::Done
}

/// The offset that x and the input `rest` stand for
#[inline(always)]
fn offset(x: u32, rest: u32) -> u32 {
    // The left shift is by 32 - the bits in front of the offset's end, and the right one by 32 - the extra bits, which may be 0.
    let (left, right) = if HAS_X { (x.wrapping_neg(), !(x >> 8)) } else { (x, (x >> 8).wrapping_sub(1)) };
    (rest << (left & 31) >> 1 >> (right & 31)) + (x >> 16)
}
