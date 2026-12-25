//! The match finder of the fast levels for CPUs with AVX2. Other match finders go from match to match, and what they do next
//! depends on what they have just found. CPUs can't guess that, and lose more time with wrong guesses than with the work
//! itself. So hardly any branch depends on the data here, apart from the ends of loops: instead, each pass does one small
//! step for a whole batch of the input, up to 32 places at once, and hands a list to the next one.
//!
//! 1. [`find`](plain::find) looks for one of each 1, 2 or 3 positions in a hash table that has the last position with each
//!    hash value. What it finds goes into a list, the hits. In long matches, one hit follows the other, all with the same
//!    offset, so only those count that have another offset than the one before. After a batch with long matches, it looks up
//!    fewer positions, and bytes that are further apart.
//! 2. [`compare`](plain::compare) finds out how many of the 7 bytes in front of each hit and of the 24 from there on are the
//!    same.
//! 3. [`choose`](plain::choose) decides what is worth it, from the first hit to the last one. This is a dynamic program that
//!    remembers only a few ways, for 32 parts of the list at once. Where there are only a few different bytes, literals have
//!    short codes, so matches have to be longer there. Then [`trace`](plain::trace) follows the best way back from its end to
//!    its start.
//! 4. [`collect`](plain::collect) finds out where those that were chosen really end, and adds them to the list for the
//!    encoder. Where two overlap, the first one wins.
use super::NoSpace;
use super::batches::{self, Batch, Found, MATCHES, Space};
use super::block::{Segment, Stream};
use crate::common::*;
use crate::cpu::Avx2;
use crate::mem::zeroed;
use alloc::boxed::Box;

mod avx2;
#[cfg(test)]
mod plain;
#[cfg(test)]
mod tests;

/// The first pass works on 16 slots of 1, 2 or 3 positions at once, so this is a multiple of 96.
const BATCH: usize = (1 << 14) / 96 * 96;
/// It goes less than this far beyond the end of the input.
const ROUND: usize = 48;
/// All bytes of a slot that its match has for sure are its last position and those behind that. The bytes that get compared
/// begin 8 in front of it, and there are 32 of them. The first one only makes this simpler: it doesn't count.
const BACK: usize = 8;

/// The table has 2 to the power of so many entries.
const TABLE_BITS: u32 = 14;
/// For each hash value the last position, plus the first bits of the 4 bytes there above the lowest [`POSITION_BITS`]
type Table = [u32; 1 << TABLE_BITS];
const POSITION_BITS: u32 = 22;
/// Which 4 bytes from each position on get looked up
const NEXT: u32 = 0x0302_0100;
/// If the last batch had long matches, one of 3 positions gets looked up, whatever the level, and with these bytes. That finds
/// longer matches, and fewer of the short ones, which aren't worth much there.
const LONG: (usize, u32) = (3, 0x0403_0100);
/// Matches are long if they have more bytes than this on average. If they were in the last batch, a bit less is enough, so that
/// it doesn't change all the time.
fn average(long: bool) -> usize {
    28 - 8 * long as usize
}
/// Multiplier for the hash of 4 bytes
const FACTOR: u32 = 0x9e37_79b1;
/// The first pass works in parts of so many slots.
const SLOTS: usize = 1 << 8;
/// The list of hits gets cut into so many parts of the same size.
const LANES: usize = 32;
/// Each part has so many hits, or a multiple of that.
const ROWS: usize = 8;
/// There are never more hits in a batch.
const HITS: usize = 1 << 14;
const _: () = assert!(BATCH < HITS);
/// Room for so many hits, and a bit more, so that a number with 14 bits is always the first one of 16. It's more than that
/// because CPUs take what is a multiple of 4 KB apart for the same place at first, and wait for what they write there.
type List<T> = [T; HITS + 512];
/// One number for each lane
type Row = [u8; LANES];

/// This minus the lowest 3 bits of a hit's `far` is what its match costs, in eighths of a literal. That's always enough for
/// 2 literals, so all matches that are worth it have 3 bytes or more.
const COST: u8 = 29;
/// If there are only a few different bytes, literals have short codes, and a match costs as much as more of them: with `n`
/// different ones, this minus `n`.
const FEW: i32 = 55;
/// What a match costs in this batch, from a sample of its bytes. If it is short, that would say too little.
#[inline(always)]
fn cost(b: &Batch) -> u8 {
    let to = b.limit.min(b.from + BATCH);
    let mut seen = if to - b.from < BATCH { !0u64 } else { 0 };
    let mut i = b.from;
    loop {
        no_unrolling();
        // Letters, digits and what is between them only have different numbers in the lowest 6 bits.
        seen |= 1 << (b.window[i as u16 as usize] & 63);
        i += BATCH / 128;
        if i >= to {
            return (FEW - seen.count_ones() as i32).max(COST as i32) as u8;
        }
    }
}
/// Those 3 bits, for each number of leading zeros of an offset
const NEARER: [u8; 16] = [0, 0, 1, 2, 3, 5, 5, 5, 5, 5, 7, 7, 7, 7, 7, 7];

/// So many entries of the list of places come before the first one, so that there always is one before.
const AHEAD: usize = 16;
/// `compare` does its work in parts of so many hits.
const PART: usize = 1 << 8;
zeroable! {
    pub(crate) struct FastAvx2 {
        table: Table,
        /// Positions in the table go on from one input to the next one. This is where the last one has ended.
        used: u64,
        lists: Lists,
        space: Space,
    }
}
zeroable! {
    /// What the passes hand to each other. All places are in the window. Vectors that begin at a multiple of their size in here
    /// are never spread over two lines of the cache. `collect` uses `start`, `both` and `offset` for the start, end and offset
    /// of what was chosen.
    #[repr(C, align(64))]
    struct Lists {
        /// For each slot of a part: what gets into the table, and above that the hash. Of each 8 slots, 0, 1, 4 and 5 come first.
        slots: [[[[u64; 2]; 2]; 2]; SLOTS / 8],
        /// Minus how far away the same bytes were, as a signed number, or 0 or more or -32768. The first 16 are from the part
        /// before.
        away: [u16; 2 * SLOTS],
        /// The first of the 32 bytes that are compared for each hit, behind the first [`AHEAD`] entries of the list. The one
        /// before them is the same as the first one.
        start: List<u16>,
        /// Where the same bytes were before, and after the second pass, how far away that is
        offset: List<u16>,
        /// Which bytes are the same, for each hit of a part of the list
        equal: [[u32; 4]; PART / 4],
        /// Two numbers with 8 bits for each hit. The first one, `near`, is how many of the 7 bytes before the hit aren't in its
        /// match, plus 8 times the distance from the hit before, or 31 if that is more. The second one, `far`, is 8 times the
        /// bytes from 7 before the hit to the end of its match, plus what matches with small offsets cost less. So 8 times
        /// something is what it is worth in eighths of a literal.
        both: List<u16>,
        /// The next rows of the same list on their way from the first 16 vectors to the last 16. There, they are `near` for all
        /// lanes, `far` for all lanes, and so on.
        rows: [Row; (1 + 4) * 2 * ROWS],
        /// There is a row for each hit of the first lane, the next one after it, and so on: 255 if a match isn't worth it, or
        /// else the way before it: 0 for the best one until then, 1 for the second, 2 for the third
        choice: [Row; HITS / LANES + ROWS],
        /// One bit for each hit of 8 rows: whether it was chosen
        chosen: [Row; HITS / LANES / 8],
        /// The numbers of the chosen matches that may go on behind the bytes that were compared
        open: List<u16>,
        /// For each set of 8 bits: the numbers of those that are set, times 2 and times 2 plus 1. That moves the entries of
        /// a list with 16 bits each to where they belong.
        order: [[u16; 8]; 256],
        /// Whether the matches of the last batch were long
        long: bool,
    }
}

impl FastAvx2 {
    pub(crate) fn new() -> Option<Box<FastAvx2>> {
        let mut finder = zeroed::<FastAvx2>()?;
        for (mut bits, order) in (0u32..).zip(&mut finder.lists.order) {
            let mut n = 0;
            while bits != 0 {
                order[n % 8] = 0x0100 + 0x0202 * bits.trailing_zeros() as u16;
                bits &= bits - 1;
                n += 1;
            }
        }
        Some(finder)
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, cpu: Avx2, step: usize, stream: &mut Stream) -> Result<(), NoSpace> {
        let Segment { input, from, base, last, known, .. } = stream.segment;
        let FastAvx2 { table, used, lists, space } = self;
        let new = (input.len() - from) as u64;
        if from == 0 {
            // What the table has from other streams has to be too far away, and so does an empty entry.
            *used += (WINDOW_SIZE + ROUND) as u64;
            lists.long = false;
            if !last || *used + new > 1 << POSITION_BITS {
                table.fill(0);
                *used = WINDOW_SIZE as u64;
            }
        }
        // What has to be added to a position in the stream
        let shift = used.wrapping_sub((base + from) as u64) as u32;
        *used += new;
        batches::compress(stream, space, BATCH, &mut |b, found| {
            avx2::passes(cpu, step, known, b, shift.wrapping_add(b.base as u32), table, lists, found)
        })
    }
}
