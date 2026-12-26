//! The fast levels for CPUs that have no SIMD instructions, or for which there is no version of its own: a match finder with
//! ordinary instructions, and with few branches that depend on the data.
//!
//! It goes through the text in units of 4 positions. All of them are looked up in a table and get inserted there. Then the one
//! with the most equal bytes makes a match, if there are at least 4 of them, and the next unit starts behind it, or else
//! behind the 4 positions. All of that is arithmetic: a unit always writes a match into the list, and the next one goes behind
//! it or takes its place. Nobody can predict where matches are, and a branch that goes the wrong way costs as much as half a
//! unit. Only matches that are longer than what a unit compares need one.
//!
//! But then each unit has to wait for the one before it, about 40 cycles, in which the CPU could do much more. There are two
//! ways to use that:
//!
//! - The fastest level works at two places at once: at the start of what is left, and some hundred bytes ahead. When the first
//!   lane arrives where the second one started, the matches of the second one move behind its own. In return, the second one
//!   can't find matches with the bytes in between, which makes the output 2% larger.
//! - The next level has one lane, and looks into a second table, too, which is for more bytes.
//!
//! The tables have positions in the stream, modulo 64 KB. Nothing checks whether they are too old, or whether they come from
//! the other lane, further ahead: only the distance modulo 32 KB counts. So an entry leads to some text in front of the
//! position, and what is there decides whether it's a match.
use super::NoSpace;
use super::batches::{self, Batch, Found, MATCHES, Space, equal};
use super::block::Stream;
use crate::common::*;
use crate::mem::zeroed;
use alloc::boxed::Box;
use core::hint::select_unpredictable;

#[cfg(test)]
mod tests;

zeroable! {
    /// Memory for the match finder
    pub(crate) struct FastPlain {
        tables: [Table; 2],
        space: Space,
    }
}

/// Where some bytes were last, for each hash
type Table = [u16; 1 << HASH_BITS];
const HASH_BITS: u32 = 14;
/// Places in a window have 16 bits.
const PLACES: usize = 1 << 16;
/// About so many bytes are done at once.
const BATCH: usize = 16 << 10;
/// So many bytes are between two lanes when the second one starts, and so many matches between their lists.
const AHEAD: usize = 512;
const GAP: usize = AHEAD / 4 + 1;
/// The first bytes of a stream are for one lane only: in front of a second one, there isn't enough to find yet. One lane goes so
/// far at once.
const ALONE: usize = 2048;

/// The first table is for 4 bytes, and the second one for 6. A hash is the highest bits of the bytes times one of these.
const FACTORS: [u64; 2] = [0x4f1b_bcd9 << 32, 0x9e37_79b9_7f4b << 16];
#[inline(always)]
fn hash(bytes: u64, factor: u64) -> usize {
    (bytes.wrapping_mul(factor) >> (64 - HASH_BITS)) as usize
}

const X86: bool = cfg!(any(target_arch = "x86_64", target_arch = "x86"));

/// How many of the highest bytes are 0
#[inline(always)]
fn zeros(x: u32) -> u32 {
    // On x86, the instruction for the highest bit is slow on some CPUs, and the one for the lowest isn't.
    let bits = if X86 { x.swap_bytes().trailing_zeros() } else { x.leading_zeros() };
    bits / 8
}

/// If so many bytes behind a unit are in its match, then that can go on.
const ALL: usize = 8;

/// A match: the bytes that differ, the first one on top, so that the smallest number has the most equal bytes, and minus the
/// distance
type Best = (u64, usize);
#[inline(always)]
fn better(a: Best, b: Best) -> Best {
    let better = b.0 < a.0;
    (select_unpredictable(better, b.0, a.0), select_unpredictable(better, b.1, a.1))
}

/// Looks up the 4 positions from `p` on in a table, and returns the best match, or the one from before if that's as good.
#[inline(always)]
fn look_up(table: &mut Table, factor: u64, b: &Batch, p: usize, before: Best) -> Best {
    let (text, at) = (b.window, p.wrapping_sub(b.base) % PLACES);
    let here: &[u8; 16] = text[at..].first_chunk().unwrap();
    // Two of the bytes in front are often inside of a match, and weren't looked up. It's worth it to insert them now.
    for i in [3, 1] {
        table[hash(load64(text, at.wrapping_sub(i) % PLACES), factor)] = (p as u16).wrapping_sub(i as u16);
    }
    let mut one = |i: usize| {
        let (bytes, now) = (load64(here, i), p.wrapping_add(i));
        let old = core::mem::replace(&mut table[hash(bytes, factor)], now as u16) as usize;
        // Minus the distance, which is between 1 and 32 KB
        let back = old.wrapping_sub(now) | !(WINDOW_SIZE - 1);
        ((load64(text, at.wrapping_add(back) % PLACES + i) ^ bytes).swap_bytes(), back)
    };
    let (first, second, third, fourth) = (one(0), one(1), one(2), one(3));
    better(before, better(better(first, second), better(third, fourth)))
}

/// Writes the best match of the 4 positions from `p` on into the list, as number `n`. Returns where the next unit starts, the
/// number of its match, and how many bytes behind the 4 are in this one.
#[inline(always)]
fn take(b: &Batch, found: &mut Found, p: usize, n: usize, (differs, back): Best) -> (usize, usize, usize) {
    let (text, at) = (b.window, p.wrapping_sub(b.base) % PLACES);
    let here: &[u8; 16] = text[at..].first_chunk().unwrap();
    // In the first 32 KB of a stream, it could be in front of the input.
    let old = at.wrapping_add(back);
    let take = (differs >> 32) as u32 | (old >> 16) as u32 == 0;
    // The 4 bytes that are the same end behind the unit, or with its last byte. In front of them there can be more.
    let inside = zeros(load32(text, old % PLACES) ^ load32(here, 0));
    let behind = (load64(text, old % PLACES + 4) ^ load64(here, 4)).trailing_zeros() / 8;
    let (end, i) = ((p - b.base) as u32 + 4, n % MATCHES);
    found.start[i] = end.wrapping_sub(inside);
    found.end[i] = end.wrapping_add(behind);
    found.offset[i] = (back as u32).wrapping_neg();
    let behind = select_unpredictable(take, behind, 0) as usize;
    (p + 4 + behind, n + take as usize, behind)
}

/// Goes on with the match in front of number `n`, which is longer than what a unit compares. Returns where it ends.
#[inline(never)]
fn go_on(b: &Batch, found: &mut Found, p: usize, n: usize) -> usize {
    let (at, last) = (p - b.base, (n - 1) % MATCHES);
    let len = equal(b.window, b.limit - b.base, at, found.offset[last] as usize);
    found.end[last] += len as u32;
    p + len
}

/// Drops what the last matches have behind the position `end` of the batch.
#[inline(never)]
pub(super) fn cut(found: &mut Found, end: u32) {
    // What stands in front of the first one ends at 0.
    while found.end[found.count % MATCHES] > end {
        if found.start[found.count % MATCHES] + MIN_MATCH as u32 <= end {
            found.end[found.count % MATCHES] = end;
        } else {
            found.count -= 1;
        }
    }
}

struct Lane {
    /// Where its next unit starts, and where it ends
    p: usize,
    to: usize,
    /// The number of its next match
    n: usize,
    /// How many bytes behind its last unit are in the match of that
    behind: usize,
}

/// Goes from `p` to `to`, or in two lanes until the first one is where the second one started. Returns where it ends.
#[inline(never)]
fn go(tables: &mut [Table], b: &Batch, found: &mut Found, p: usize, to: usize, two: bool) -> usize {
    let (start, first) = (p + AHEAD, found.count + 1 + GAP);
    let mut lane = Lane { p, to: if two { start } else { to }, n: found.count + 1, behind: 0 };
    let mut other = Lane { p: start, to: usize::MAX, n: first, behind: 0 };
    let (mut table, mut best) = (0, (!0, 0));
    loop {
        // Whether the last match of a lane goes on is only looked at behind the next unit of the other one. If the CPU has
        // guessed that wrong, it doesn't have to do that unit again.
        if unlikely(lane.behind == ALL) {
            lane.p = go_on(b, found, lane.p, lane.n);
        }
        if lane.p >= lane.to {
            break;
        }
        best = look_up(&mut tables[table], FACTORS[table], b, lane.p, best);
        if table + 1 < tables.len() {
            table += 1;
            lane.behind = 0;
            continue;
        }
        (lane.p, lane.n, lane.behind) = take(b, found, lane.p, lane.n, best);
        (table, best) = (0, (!0, 0));
        if two {
            core::mem::swap(&mut lane, &mut other);
        }
    }
    found.count = lane.n - 1;
    // If the first one went past the second one, then nothing of what that one did is of use.
    if two && lane.p < other.p {
        if other.behind == ALL {
            other.p = go_on(b, found, other.p, other.n);
        }
        cut(found, (start - b.base) as u32);
        for i in first..other.n {
            no_unrolling();
            found.count += 1;
            for list in [&mut found.start, &mut found.end, &mut found.offset] {
                list[found.count % MATCHES] = list[i % MATCHES];
            }
        }
        return other.p;
    }
    lane.p
}

impl FastPlain {
    pub(crate) fn new() -> Option<Box<FastPlain>> {
        zeroed()
    }

    /// Compresses the segment in two lanes, or with both tables.
    #[inline(never)]
    pub(crate) fn compress(&mut self, fastest: bool, stream: &mut Stream) -> Result<(), NoSpace> {
        let FastPlain { tables, space } = self;
        let tables = &mut tables[..2 - fastest as usize];
        if stream.segment.from == 0 {
            tables.as_flattened_mut().fill(0);
        }
        batches::compress(false, stream, space, &mut |b, found, _| {
            // Here, all places are positions in the stream, counted from a multiple of 64 KB.
            let base = b.base % PLACES;
            let (from, limit) = (base + b.from, base + b.limit);
            let b = &Batch { window: b.window, base, from, limit, table: false };
            let (mut p, to) = (from, limit.min(from + BATCH));
            while p < to {
                let two = fastest && p - base >= ALONE && p + AHEAD < limit;
                p = go(tables, b, found, p, to.min(p + ALONE), two);
            }
            // The last units can get behind the end of the input, where there are zeros.
            cut(found, (limit - base) as u32);
            p.min(limit) - base
        })
    }
}
