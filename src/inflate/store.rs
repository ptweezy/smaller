//! The records that the lanes leave: where they are, completing those that the tables can't resolve, and finding out how
//! much of the input they stand for.
use super::lanes::{LANES, State};
use super::replay::Records;
use super::scan::{count_same, open_ones};
use super::tables::*;
use crate::common::*;
use core::array::from_fn;
use core::hint::black_box;
use core::ops::Range;

/// The most steps in a batch
pub(super) const BATCH: usize = 64;
/// The most records per lane and round. A store on ARM can reach the third part from the first one, and it isn't a
/// multiple of 4 KB, so that the lanes don't compete for the same places in the cache.
pub(super) const STRIDE: usize = 2040;
/// The entries, the rests, and x
pub(super) const PARTS: usize = 2 + HAS_X as usize;
/// The fast versions of the replay take so many records at once.
pub(super) const GROUP: usize = 32;

zeroable! {
    /// All records of a round: for every lane, [`STRIDE`] numbers for each of the parts
    #[repr(C, align(64))]
    pub(super) struct Store {
        pub(super) lanes: [[u32; PARTS * STRIDE]; LANES],
    }
}

/// The entry, the rest and x of a step. (See `replay.rs`.)
type Record = [u32; 3];

/// The record of a step without an offset that the tables can't resolve. `rest` is such that there isn't another literal.
fn plain_record(entry: u32, rest: u32, bits: u32) -> Record {
    [entry | bits, rest, if HAS_X { offset_x(DUMMY_OFFSET as u32, bits, 0) } else { 0 }]
}

/// The record of a match with up to one literal in front of it, `text`. `len` is the length - 3.
fn match_record(literals: u32, text: u32, len: u32, offset: u32, bits: u32) -> Record {
    if HAS_X {
        let kind = if literals == 0 { SPECIAL | len << 24 } else { literals << 6 | (len + MIN_MATCH as u32) << 24 };
        return [kind | text << 16, 0, offset_x(offset, bits, 0)];
    }
    [SPECIAL | LONG | text << 16 | (literals + len) << 24 | bits, literals << 8 | (offset - 1) << 16, 0]
}

/// The record of the step that starts at the lowest bit of `b`, whatever it is
#[cold]
#[inline(never)]
fn finish(t: &Tables, b: u64) -> Record {
    let Ok(s) = t.step(b) else { return plain_record(UNKNOWN, 0, 1) };
    let (bits, literals) = (s.bits, s.num_literals as u32);
    let text = u16::from_le_bytes(s.literals) as u32 & ((1 << (8 * literals)) - 1);
    if s.end {
        plain_record(END_OF_BLOCK, 0, bits)
    } else if s.len == 0 {
        // No short code starts like a long one, so with this rest, there isn't another literal in the record.
        plain_record(literals << 6 | NO_OFFSET | text << 16 | bits << 9, b as u32, bits)
    } else {
        match_record(literals, text, (s.len - MIN_MATCH) as u32, s.offset as u32, bits)
    }
}

/// The bits that such a step has used
fn finished_bits(record: Record) -> u32 {
    if HAS_X { record[2] & 0xff } else { record[0] & 63 }
}

/// The usual form of a record whose entry is [`OPEN`]
fn usual(t: &Tables, [e, rest, x]: Record) -> Record {
    if e & NO_OFFSET != 0 {
        return [t.long_literal(e, rest), rest, x];
    }
    // The missing extra bits of the length come first behind the entry.
    let (missing, known) = (e >> 16 & 7, e >> 19 & 7);
    let behind = if HAS_X { rest >> LITLEN_BITS } else { rest };
    let more = behind % (1 << missing) << known;
    let len = (e & 0xff << 24) + (more << 24) | SPECIAL;
    [len | step_bits(t, [e, rest, x]), if HAS_X { rest } else { rest >> missing }, x]
}

/// The input bits that a step used, or 0 if the tables can't resolve it
#[inline(always)]
#[allow(clippy::unnecessary_cast)] // The table doesn't have the same type everywhere.
fn step_bits(t: &Tables, [e, rest, x]: Record) -> u32 {
    if HAS_X { x & 0xff } else { t.step_bits[(e & ROW) as usize | rest as u8 as usize] as u32 }
}

/// The input from bit `pos` on
pub(super) fn peek(data: &[u8], pos: u32) -> u64 {
    load64(data, (pos >> 3) as usize) >> (pos & 7)
}

lanes_fn! {
    /// Helps lane k, which got stuck in the last `n` steps, a multiple of 8: takes the step that the tables can't resolve.
    /// Returns whether that was the end of a block.
    pub(super) fn help(store: &mut Store, t: &Tables, data: &[u8], lanes: &mut State, k: usize, n: u32) -> bool {
        // It has written the same record again and again.
        let last = lanes.step[k] as usize;
        let [e, rest, _] = store.get(k, last - 1);
        let parts = store.lanes[k].as_chunks::<STRIDE>().0;
        let part = |i: usize| &parts[i][last - n as usize..last];
        let num = count_same(part(0), part(1), e, rest);

        let b = peek(data, lanes.pos[k]);
        let record = finish(t, b);
        store.set(k, last - num as usize, record);
        lanes.step[k] -= num - 1;
        lanes.pos[k] += finished_bits(record);
        record[0] & UNKNOWN == END_OF_BLOCK
    }
}

lanes_fn! {
    /// Completes all of these records.
    pub(super) fn complete(store: &mut Store, t: &Tables, lane: u32, steps: Range<u32>) {
        let (mut first, end) = (steps.start as usize, steps.end as usize);
        while first < end {
            // At the end of the store, a group can begin among the records of the one before it, which are complete by now.
            let group = first.min(STRIDE - GROUP);
            let mut open = open_ones(store.lanes[lane as usize][group..].first_chunk().unwrap());
            while open != 0 {
                let i = group + open.trailing_zeros() as usize;
                if i >= end {
                    break; // What is behind the last one isn't a record of this block, and maybe none at all.
                }
                open &= open - 1;
                store.set(lane as usize, i, usual(t, store.get(lane as usize, i)));
            }
            first += GROUP;
        }
    }
}

/// Goes through some records, whose first one starts at bit `pos`, up to one that starts at bit `to` or behind it. Returns its
/// number and where it starts.
pub(super) fn walk(store: &Store, t: &Tables, lane: u32, steps: Range<u32>, mut pos: u32, to: u32) -> (u32, u32) {
    let lane = &store.lanes[lane as usize];
    let mut i = steps.start;
    while i < steps.end && pos < to {
        let record = get(lane, i as usize);
        pos += match step_bits(t, record) {
            0 => finished_bits(record), // or completed
            n => n,
        };
        i += 1;
    }
    (i, pos)
}

lanes_fn! {
    /// Copies the last [`GROUP`] records in front of number `from.1` of lane `from.0` to the place in front of `to`.
    pub(super) fn move_up(store: &mut Store, from: (u32, u32), to: (u32, u32)) {
        let all = store.lanes.as_flattened_mut();
        let [mut from, mut to] = [from, to].map(|(lane, step)| lane as usize * PARTS * STRIDE + step as usize - GROUP);
        // (The compiler would write all rounds down if it knew how many there are.)
        for _ in 0..black_box(PARTS) {
            // `min` doesn't change anything. It is shorter than checks.
            let end = all.len() - GROUP;
            let group: [u32; GROUP] = *all[from.min(end)..].first_chunk().unwrap();
            *all[to.min(end)..].first_chunk_mut().unwrap() = group;
            (from, to) = (from + STRIDE, to + STRIDE);
        }
    }
}

/// Record number `step` of a lane
#[inline(always)]
fn get(lane: &[u32; PARTS * STRIDE], step: usize) -> Record {
    let parts = lane.as_chunks::<STRIDE>().0;
    from_fn(|i| if i < PARTS { parts[i][step] } else { 0 })
}

impl Store {
    #[inline(always)]
    fn get(&self, lane: usize, step: usize) -> Record {
        get(&self.lanes[lane], step)
    }
    fn set(&mut self, lane: usize, step: usize, record: Record) {
        for (part, v) in self.lanes[lane].as_chunks_mut::<STRIDE>().0.iter_mut().zip(record) {
            part[step] = v;
        }
    }

    pub(super) fn records(&self, lane: u32, steps: Range<u32>) -> Records<'_> {
        let end = STRIDE.min(steps.end as usize);
        let start = end.min(steps.start as usize);
        let part = |i: usize| &self.lanes[lane as usize].as_chunks::<STRIDE>().0[i][start..end];
        Records {
            entry: part(0),
            rest: part(1),
            #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
            x: part(2),
        }
    }
}
