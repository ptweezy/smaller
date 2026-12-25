//! Turns the records that the lanes leave into output.
//!
//! A lane finds out where symbols are, but not where their output goes, or what was written before. So for every step it
//! only leaves a record:
//! - `entry`: the litlen entry (see `tables.rs`)
//! - `rest`: the next 32 bits of the input after what the entry uses, so from the offset code on
//! - `x` (only on ARM, where it costs nothing): the entry of `offset_x`
//!
//! Steps that the tables can't resolve are finished by the lanes (whose code isn't here yet). Their records look like this:
//! - a literal or the end of the block, with a long code: like an entry of the table, but with up to 15 bits used
//! - a match: on ARM, a normal entry, with `x` = `offset_x(offset, 0, 0)`. Elsewhere, `entry` has `SPECIAL | LONG`, the
//!   literal in bits 16–23, the bytes of output (including the literal) - 3 in bits 24–31, and in bits 0–5 the bits that
//!   the whole step uses, while 9–12 are 0. `rest` has the number of literals (0 or 1) in bit 8, the offset - 1 in bits
//!   16–31, and 0 in bits 0–7.
//! - no valid code: [`UNKNOWN`]` | 1`
//! - nothing at all: [`NO_OFFSET`]. The replay has to skip such records, but there shouldn't be many.
#![allow(dead_code)] // until the lanes are there
use super::tables::*;
use crate::common::*;

/// Records of steps that follow each other. All slices have the same length.
#[derive(Clone, Copy)]
pub(super) struct Records<'a> {
    pub(super) entry: &'a [u32],
    pub(super) rest: &'a [u32],
    #[cfg(target_arch = "aarch64")]
    pub(super) x: &'a [u32],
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

/// Writes the output of the records to `out[*at..]`. Returns how many of them are done, and why it has stopped.
pub(super) fn replay(t: &Tables, records: Records, out: &mut [u8], at: &mut usize) -> (usize, End) {
    for i in 0..records.entry.len() {
        let end = one(t, records, i, out, at);
        if end != End::Done {
            return (i, end);
        }
    }
    (records.entry.len(), End::Done)
}

/// Writes the output of record i.
fn one(t: &Tables, records: Records, i: usize, out: &mut [u8], at: &mut usize) -> End {
    let (e, rest) = (records.entry[i], records.rest[i]);
    let mut literals = (e >> 6 & 3) as usize;
    let mut len = if e & NO_OFFSET != 0 { 0 } else { (e >> 24) as usize };
    if literals == 3 {
        if e & NO_OFFSET != 0 {
            return if e & LONG != 0 { End::Invalid } else { End::Block };
        }
        (literals, len) = (0, len + MIN_MATCH);
    }
    let mut offset = 1;
    if len != 0 {
        if e & LONG != 0 {
            literals = (rest >> 8 & 1) as usize;
            len -= literals;
            offset = (rest >> 16) as usize + 1;
        } else {
            offset = record_offset(t, records, i);
        }
    }
    if offset > *at + literals && len != 0 {
        return End::Invalid;
    }
    let Some(room) = out.get_mut(..*at + literals + len) else { return End::Full };
    room[*at..*at + literals].copy_from_slice(&(e >> 16).to_le_bytes()[..literals]);
    for k in *at + literals..room.len() {
        room[k] = room[k - offset];
    }
    *at = room.len();
    End::Done
}

/// The offset that a record stands for, unless it has `LONG`
fn record_offset(t: &Tables, records: Records, i: usize) -> usize {
    let c = records.rest[i];
    #[cfg(target_arch = "aarch64")]
    let (info, base) = {
        let (_, x) = (t, records.x[i]);
        let extra = (x >> 8 & 0xff) - 224;
        ((x & 0xff, extra), x >> 16)
    };
    #[cfg(not(target_arch = "aarch64"))]
    let (info, base) = {
        let shape = t.offset_shape[(t.offset_sym[c as u8 as usize] & 31) as usize];
        let extra = shape >> 8 & 31;
        ((shape & 31, extra), ((shape >> 30) << extra) + 1)
    };
    let (total, extra) = info;
    (base + (c >> (total - extra) & ((1 << extra) - 1))) as usize
}
