//! The match finder of the fast levels on ARM. It is made for CPUs that can do 8 to 10 things per cycle, but lose 15 to 20
//! cycles whenever they guess a branch wrong. So hardly any branch depends on the data, apart from the ends of loops:
//! instead, each pass does the same to all places of the input, many of them at once. WebAssembly with SIMD has it, too.
//!
//! The input is cut into batches of 16 KB, and there are five passes over each of them:
//!
//! 1. [`find`](neon::find): the last position with the same 4 bytes, from a hash table, for one of each 1, 2 or 3
//!    positions. Most hits in a row belong to the same match, so only those with a new offset go into a list.
//! 2. [`compare`](neon::compare): where the match around each hit starts and ends, as far as 32 bytes show that.
//! 3. [`choose`](neon::choose): which ones are worth it, from the first hit to the last one. This is a dynamic program that only
//!    remembers a few ways, for 32 parts of the list at once. Where there are only a few different bytes, literals have short
//!    codes, so matches have to be longer there.
//! 4. [`trace`](neon::trace): the best way, from its end to its start.
//! 5. [`collect`](neon::collect): the matches on that way, and where the longer ones really end.
use super::NoSpace;
use super::batches::{self, Batch, Found, POSITION_BITS, ROOM, ROUND, Space, Table, Window};
use super::block::Stream;
use crate::common::*;
use crate::cpu::{Neon, hidden};
use core::mem::offset_of;

mod neon;
#[cfg(test)]
mod plain;
#[cfg(test)]
mod tests;
#[cfg(target_arch = "wasm32")]
mod wasm;

/// The first pass looks at 8 slots of 1, 2 or 3 positions at once, so this is a multiple of 48.
const BATCH: usize = (1 << 14) / 48 * 48;
/// It goes less than 24 bytes beyond the end of the input.
const _: () = assert!(24 <= ROUND);
/// The place of a hit is the first one of its slot. The bytes that get compared begin so many before it, and there are 32 of
/// them. The 16th one is in the match wherever in the slot the 4 bytes are that were looked up. The first one only makes this
/// simpler: it doesn't count.
const BACK: usize = 12;

/// The table has 2 to the power of so many entries. Above their positions are some more bits of the hash.
const HASH_BITS: u32 = 14;
/// Multiplier for the hash of 4 bytes
const FACTOR: u32 = 0x9e37_79b1;

/// The list gets cut into so many parts of the same size.
const LANES: usize = 32;
/// Each part has so many hits, or a multiple of that.
const ROWS: usize = 8;
/// There are never more hits in a batch.
const HITS: usize = 1 << 14;
const _: () = assert!((BATCH + 8).next_multiple_of(ROWS * LANES) <= HITS);

/// Each part of the first pass is so many rounds behind the one before. So what one of them stores is in the cache when the next one
/// loads it: no CPU has to put it together from several stores that aren't done yet.
const DELAY: usize = 4;
/// What there is in the slots of rounds that don't exist, and the entry of the table that they empty
const NONE: u32 = 0x8080_8080;
#[cfg(test)]
const SPARE: usize = (NONE >> (32 - HASH_BITS)) as usize;
/// 8 slots on their way through that pass
#[derive(Clone, Copy)]
struct Slots {
    /// The upper halves of their hashes
    hash: [u64; 2],
    /// Their new entries in the table, and those that were there before
    new: [[u32; 4]; 2],
    old: [[u32; 4]; 2],
}

/// All lists of the passes, one behind the other
struct Lists {
    all: [[u8; 2]; REACH.start + HITS + ROWS * LANES],
}
/// One of them. It has room for a power of two of numbers.
#[derive(Clone, Copy)]
struct List {
    start: usize,
    room: usize,
}

/// The hits of a batch: the first place of the hit's slot. All places in the lists are less by [`BACK`] than those in the window.
const HERE: List = List { start: LONG.start + CHOSEN, room: HITS };
/// The same, less by the offset
const THERE: List = List { start: HERE.start + HITS, room: HITS };
/// What the second pass finds out, in two bytes, where the bytes that got compared have the numbers from 0 to 31:
///
/// - how many bytes in front of number 16 are in the match, up to 15, plus 16 times the distance from the hit before, in
///   slots, or [`FAR`] if that is more
/// - the last one in the match, times 8, plus how much less than [`Batch::cost`] it costs because it is near
///
/// So the second byte is what the match is worth, in eighths of a literal, if nothing else covers any of the bytes.
///
/// This is the last list, and behind it is room for the hits that fill the lanes.
const REACH: List = List { start: THERE.start + HITS, room: HITS };

/// The same for the hits that were chosen
const CHOSEN_HERE: List = List { start: 0, room: CHOSEN };
const CHOSEN_THERE: List = List { start: CHOSEN, room: CHOSEN };
const CHOSEN_REACH: List = List { start: 2 * CHOSEN, room: CHOSEN };
/// The last place in the match, as in the window
const END: List = List { start: 3 * CHOSEN, room: CHOSEN };
/// The numbers of those that go on behind the bytes that were compared
const LONG: List = List { start: 4 * CHOSEN, room: CHOSEN };
/// Each one has at least 3 bytes that those before it in its lane don't have. In tables of numbers, it can also be 2, but not twice in a
/// row. So this is more than enough.
const CHOSEN: usize = 1 << 13;
const _: () = assert!((BATCH + LANES * 32) * 2 / 5 + LANES + 16 < CHOSEN);

impl Lists {
    /// `N` numbers from a place in a list. The place is less than the room, so taking only the bits below that changes nothing, and
    /// nothing has to be checked.
    #[inline(always)]
    fn part<const N: usize>(&self, list: List, at: usize) -> &[[u8; 2]; N] {
        debug_assert!(at < list.room);
        self.all[list.start..][at & (list.room - 1)..].first_chunk().unwrap()
    }
    #[inline(always)]
    fn part_mut<const N: usize>(&mut self, list: List, at: usize) -> &mut [[u8; 2]; N] {
        debug_assert!(at < list.room);
        self.all[list.start..][at & (list.room - 1)..].first_chunk_mut().unwrap()
    }
    /// The same for the group of 8 with a number
    #[inline(always)]
    fn eight(&self, list: List, group: usize) -> &[[u8; 2]; 8] {
        debug_assert!(group < list.room / 8);
        &self.all[list.start..].as_chunks().0[group & (list.room / 8 - 1)]
    }
    #[inline(always)]
    fn eight_mut(&mut self, list: List, group: usize) -> &mut [[u8; 2]; 8] {
        debug_assert!(group < list.room / 8);
        &mut self.all[list.start..].as_chunks_mut().0[group & (list.room / 8 - 1)]
    }
    /// The three lists of all hits
    #[inline(always)]
    fn hits(&mut self) -> [&mut [[u8; 2]; HITS]; 3] {
        let [here, there, reach] = self.all[HERE.start..].as_chunks_mut().0 else { unreachable!() };
        [here, there, reach]
    }
    /// One number from a list
    #[inline(always)]
    fn get(&self, list: List, at: usize) -> usize {
        u16::from_le_bytes(self.part::<1>(list, at)[0]) as usize
    }
}
/// This stands for all distances from so many slots on.
const FAR: usize = 15;
/// How much less than [`Batch::cost`] a match costs for each leading zero in the upper byte of its offset, in sixteenths. What is less
/// than one of the units of the cost gets lost.
const CHEAPER: u8 = 13;

/// What the third pass finds out. The first row is for the first hit of each lane, and so on.
#[repr(C)]
struct Rows {
    /// Until then, that's where the pass puts the two bytes of each hit.
    both: [Row; HITS / LANES],
    /// The result of the fourth pass: a bit for each hit of 8 rows
    taken: [[u8; LANES]; HITS / LANES / 8],
}

/// For each lane, all ones if the match is worth it, and the way before it: 0 for the best one until then, -1 for the second, -2
/// for the third
type Row = [[u8; LANES]; 2];

zeroable! { @check Slots { hash: [u64; 2], new: [[u32; 4]; 2], old: [[u32; 4]; 2] } }
zeroable! { @check Lists { all: [[u8; 2]; REACH.start + HITS + ROWS * LANES] } }
zeroable! { @check Rows { both: [Row; HITS / LANES], taken: [[u8; LANES]; HITS / LANES / 8] } }
zeroable! {
    /// What the passes work with, apart from the table
    #[repr(C)]
    struct Work {
        rows: Rows,
        /// The last one is for rounds that don't exist.
        slots: [Slots; 2 * DELAY + 1],
        /// Each list begins at a multiple of 4 KB from the start of this: on ARM, the shortest code has these places.
        _page: [u8; 1328],
        lists: Lists,
    }
}
const _: () = assert!(offset_of!(Work, lists).is_multiple_of(4096));
zeroable! {
    pub(crate) struct FastArm {
        table: Table,
        /// Where in the table the last segment has ended, see [`batches::shift`]
        used: u64,
        work: Work,
        space: Space,
    }
}

impl FastArm {
    /// Looks up one of `step` positions: 1, 2 or 3.
    #[inline(never)]
    pub(crate) fn compress(&mut self, step: usize, stream: &mut Stream) -> Result<(), NoSpace> {
        let known = stream.segment.known;
        let FastArm { table, used, work, space } = self;
        let shift = batches::shift(table, used, &stream.segment);
        batches::compress(step, stream, space, &mut |b, found, _| {
            let to = b.limit.min(b.from + BATCH);
            let step = b.step as usize;
            let count = prof!(find, find(step, b, shift.wrapping_add(b.base as u32), to, table, work));
            count!(rounds, (to - b.from).div_ceil(8 * step));
            count!(hits, count);
            if count != 0 && !known {
                matches(b, to, count, work, found);
            }
            to
        })
    }
}

#[inline(always)]
fn find(step: usize, b: &Batch, base: u32, to: usize, table: &mut Table, work: &mut Work) -> usize {
    neon::find(Neon::get(), step, b, base, to, table, work)
}
/// The passes that make matches of the hits. They have a function of their own because the first pass needs all registers.
#[inline(never)]
fn matches(b: &Batch, to: usize, count: usize, work: &mut Work, found: &mut Found) {
    prof!(compare, compare(b, count, &mut work.lists));
    let n = fill(count, &mut work.lists);
    count!(segments, n);
    prof!(choose, choose(b, n, work));
    prof!(trace, trace(n, work));
    prof!(collect, collect(b, to, n, count, work, found));
}
#[inline(always)]
fn compare(b: &Batch, count: usize, lists: &mut Lists) {
    neon::compare(Neon::get(), b, count, lists)
}
#[inline(always)]
fn choose(b: &Batch, n: usize, work: &mut Work) {
    neon::choose(Neon::get(), b, &work.lists, n, &mut work.rows)
}
#[inline(always)]
fn trace(n: usize, work: &mut Work) {
    neon::trace(Neon::get(), n, &mut work.rows)
}
#[inline(always)]
fn collect(b: &Batch, to: usize, n: usize, count: usize, work: &mut Work, found: &mut Found) {
    neon::collect(Neon::get(), b, to, n, count, work, found)
}

/// Fills the lanes with hits that are never worth it. Returns how many each lane has.
fn fill(count: usize, lists: &mut Lists) -> usize {
    for four in lists.part_mut::<{ ROWS * LANES }>(REACH, count).as_chunks_mut::<4>().0 {
        no_unrolling();
        // If the compiler knew that these are zeros, it would call a function, and all registers would have to be saved for that.
        *four = [(hidden(0u32) as u16).to_le_bytes(); 4];
    }
    count.div_ceil(ROWS * LANES) * ROWS
}
