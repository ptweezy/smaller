//! The middle levels for CPUs that have no SIMD instructions, or for which there is no version of its own
//!
//! This finds the cheapest way to write the data with the matches that it knows, like [`middle`](super::middle), but with
//! ordinary instructions, and with hardly any branches that depend on the data: nobody can predict where matches are, and a
//! branch that goes the wrong way costs as much as several positions. The input goes through these loops, in parts of 4 KB that
//! end earlier if there's a long match:
//!
//! 1. [`look_up`](Work::look_up) asks each hash table where the bytes at 64 positions were last, and compares 8 of them. The
//!    answer from the last table counts whose bytes are the right ones, because later ones know more of them.
//! 2. [`list`](Work::list) writes down what these matches cost.
//! 3. [`find`](Work::find) goes backwards, and finds the cheapest way from each position to the end. It begins with a literal,
//!    or with the position's own match, or with the last match of those behind it, if that fits the byte here, too. So matches
//!    get longer at their start, which is why one candidate for each position is enough. Each step has to wait for the one
//!    before it, so this goes through two parts at once.
//! 4. [`walk`] follows the cheapest way, and lists its matches.
use super::NoSpace;
use super::batches::{self, Batch, Found, MATCHES, Space, Window, equal};
use super::block::{HISTORY, Stream};
use super::fast_plain::cut;
use super::tables::*;
use crate::common::*;
use crate::mem::zeroed;
#[cfg(test)]
use crate::mem::{Junk, spoil};
use alloc::boxed::Box;
use core::hint::select_unpredictable as pick;
use core::mem::replace;
use core::num::NonZero;

/// Places in a window have 16 bits.
const PLACES: usize = 1 << 16;
const BATCH: usize = 1 << 14;
/// A part has so many positions at most. So it never costs more than 16 bits can hold.
const LIST: usize = 1 << 12;
/// A match with so many bytes is taken, whatever it costs, and a part ends in front of it. So many positions get into the
/// tables at once: if a part ends between them, then all of them are in its long match.
const ENOUGH: usize = 64;
const ROUNDS: usize = 4;
/// More bits than anything can cost that is possible
const NEVER: u32 = 0xffff;

/// How much work goes into the search
pub(crate) struct Effort {
    /// Whether only every second position gets looked up. All get into the tables.
    half: bool,
    /// How many bytes the look-ups are for
    rounds: &'static [u8],
    /// Where literals are cheap, as in texts, short matches are rarely worth it. So look-ups are for so many bytes more there.
    more: u8,
    /// Each table has so many entries, as a power of 2, and at most 16.
    bits: usize,
}

/// If a literal costs so many 16ths of a bit or less on average, that's cheap.
const CHEAP: u32 = 100;

/// Level 3 and those after it
pub(crate) static LEVELS: [Effort; 6] = [
    Effort { half: true, rounds: &[3], more: 2, bits: 15 },
    Effort { half: false, rounds: &[3], more: 2, bits: 15 },
    Effort { half: false, rounds: &[3, 5], more: 1, bits: 15 },
    Effort { half: false, rounds: &[3, 4, 6], more: 1, bits: 15 },
    Effort { half: false, rounds: &[3, 4, 5, 7], more: 0, bits: 15 },
    Effort { half: false, rounds: &[3, 4, 5, 7], more: 0, bits: 16 },
];

zeroable! {
    pub(crate) struct MiddlePlain {
        work: Work,
        parts: [Part; 2],
        space: Space,
    }
}

/// A way from a position to the end: what it costs in bits << 32 | where the match at its start comes from in the window, less
/// 1 << 16 | how many bytes that has, or 1 for a literal. So the smaller number is the better way, and one byte more in front
/// is an addition.
type Way = u64;
/// The bits for the cost
const COST: Way = !0 << 32;
/// No match. It costs so much that it stays the worst way, whatever is added to it in a part.
const NONE: Way = 0xff_ffff << 32;

/// Whether the CPU has registers with 64 bits
const WIDE: bool = cfg!(any(target_pointer_width = "64", target_family = "wasm"));

zeroable! {
    /// What goes through the loops at once
    struct Part {
        /// The best way from each position to the end, behind which nothing costs anything. At first, it's what the match costs
        /// that was found there, without what comes behind it.
        ways: [Way; LIST + 256],
        from: usize,
        to: usize,
        /// Where the long match ends that starts there, if there is one
        end: usize,
        offset: usize,
    }
}

zeroable! {
    #[repr(C)]
    struct Work {
        /// The ways that are only a literal, or a match of each length from the place 0, without the price of the offset. Lengths
        /// that no match has cost [`NEVER`].
        literal: [Way; 256],
        length: [Way; 256],
        /// What a match of each length changes by if it begins one byte earlier
        longer: [Way; 256],
        /// How many bytes more the look-ups are for
        more: u8,
        /// Where the last look-ups ended in the stream
        next: usize,
        /// What offsets cost, for each 16 of them. They are negative numbers with 16 bits, so only the second half is in use.
        offset: [u8; 1 << 12],
        /// The offset of the last match with more bytes than the 8 that every position compares, and where it ends
        same: [usize; 2],
        /// What a table had for the latest positions: minus the distances, with 16 bits
        old: [u16; ENOUGH],
        /// The best one of these so far, and in which bits the 8 bytes there differ
        back: [u16; ENOUGH],
        differs: [u64; ENOUGH],
        /// Where the same bytes were last, for each hash value: positions in the stream, modulo 64 KB. One table after the other
        tables: [u16; ROUNDS << 16],
    }
}

#[cfg(test)]
impl MiddlePlain {
    /// Puts junk into all that an earlier stream may have changed.
    pub(crate) fn spoil(&mut self, junk: &mut Junk) {
        let MiddlePlain { work, parts, space } = self;
        spoil(work, junk);
        spoil(parts, junk);
        space.spoil(junk);
        // While one lane of `find` waits for the other one, it goes through old ways. No real one costs so much that the sum of two
        // were too large.
        parts.iter_mut().flat_map(|part| &mut part.ways).for_each(|way| *way &= !0 >> 2);
    }
}

impl MiddlePlain {
    pub(crate) fn new() -> Option<Box<MiddlePlain>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, effort: &Effort, stream: &mut Stream) -> Result<(), NoSpace> {
        let MiddlePlain { work, parts, space } = self;
        if stream.segment.from == 0 {
            work.tables[..effort.rounds.len() << effort.bits].fill(0);
            stream.forget();
            work.next = 0;
        }
        (stream.learns, stream.price) = (true, 500); // The time for a block matters less here.
        batches::compress(false, stream, space, &mut |b, found, stream| {
            let (mut at, end) = (b.from, b.limit.min(b.from + BATCH));
            if stream.segment.known {
                return end; // What the decoder has already gets into the tables with the first look-ups.
            }
            // Tables of numbers have cheap literals like texts, but many matches of 3 bytes. Once these have been found, literals
            // aren't cheap any more. So where the data begins or changes, the look-ups are for all matches.
            let sure = (work.next != 0) & !stream.changed;
            let more = effort.more * (sure & (work.set(stream) <= CHEAP)) as u8;
            if replace(&mut work.more, more) != more {
                work.next = b.base + b.from - HISTORY.min(b.from); // The tables have to know it by the new hashes.
            }
            while at < end {
                let [first, second] = &mut *parts;
                let from = work.look_up(effort, b, at, end, 1, first);
                work.look_up(effort, b, from, end, 0, second);
                work.find(effort.half, b.window, parts);
                for part in &*parts {
                    no_unrolling();
                    at = walk(part, found, at);
                }
            }
            // Matches can go on behind the end of the input, where there are zeros.
            cut(found, b.limit as u32);
            at.min(b.limit)
        })
    }
}

impl Work {
    /// Uses the prices of the latest symbols from now on. Returns how many 16ths of a bit a literal takes on average.
    #[inline(never)]
    fn set(&mut self, stream: &mut Stream) -> u32 {
        let (lens, _, literals) = stream.lengths();
        // Symbols that weren't used get typical prices. If they were expensive, they would never be used again.
        let bits = |len: u8, typical| if len == 0 { typical } else { len as u32 };
        let mut longer = NEVER;
        for i in (0..256).rev() {
            no_unrolling();
            self.literal[i] = (bits(lens.litlen[i], 7) as Way) << 32 | 1;
            let (slot, extra) = length_slot(i.max(3) - 3);
            let price = if i < 3 { NEVER } else { bits(lens.litlen[EOB + 1 + slot], 7) + extra };
            self.length[i] = ((price as Way) << 32 | i as Way) - (1 << 16);
            self.longer[i] = ((longer.wrapping_sub(price) as Way) << 32).wrapping_sub((1 << 16) - 1);
            longer = price;
        }
        self.longer[0] = 0; // No match stays none.
        for symbol in 6..30 {
            no_unrolling();
            // Each one goes on until the next one starts.
            let start = ((2 + symbol % 2) << offset_extra(symbol)) / 16;
            self.offset[..(1 << 12) - start].fill((bits(lens.offset[symbol], 5) + offset_extra(symbol)) as u8);
        }
        literals
    }

    /// Finds matches for all or half of the positions of a part, which goes from `from` to `end` at most, or gets `half` of that. All
    /// of them get into the tables, and what was in a match before, too. Returns where the next part starts.
    #[inline(never)]
    fn look_up(&mut self, effort: &Effort, b: &Batch, from: usize, end: usize, half: usize, part: &mut Part) -> usize {
        let mut to = from + LIST.min(end.saturating_sub(from) + half >> half);
        let mut at = from - ((b.base + from).wrapping_sub(self.next) as u16 as usize).min(from);
        self.same = [0; 2];
        (part.from, part.to, part.end) = (from, to, to);
        while at < to {
            no_unrolling();
            let count = ENOUGH.min(if at < from { from } else { to } - at);
            let mut round = 0;
            loop {
                no_unrolling();
                let last = round + 1 >= effort.rounds.len();
                self.insert(effort, round, b, at, count, at >= from && !last);
                if last {
                    break;
                }
                round += 1;
            }
            if at >= from {
                to = self.list(effort, b, at, count, part);
            }
            at += count;
        }
        self.next = b.base + to;
        part.end
    }

    /// How many of the 8 bytes at a position don't count for the table of a round, in bits
    #[inline(always)]
    fn unused(&self, effort: &Effort, round: usize) -> u32 {
        64 - 8 * effort.rounds.get(round).map_or(0, |bytes| bytes + self.more).min(7) as u32
    }

    /// The last match that a position has in the tables so far: minus its distance, and in which bits its first 8 bytes differ. The
    /// newest table is for more bytes than those before it. If all of them are the same, that's the longer match.
    #[inline(always)]
    fn compare(&self, b: &Batch, at: usize, i: usize, mask: u64) -> (u16, u64) {
        let i = i % ENOUGH;
        let old = self.old[i];
        let new = load64(b.window, (at + i) % PLACES) ^ load64(b.window, (at + i + old as usize) % PLACES);
        let longer = new & mask == 0;
        (pick(longer, old, self.back[i]), pick(longer, new, self.differs[i]))
    }

    /// Puts `count` positions into the table of a round, and may compare them with what was there.
    #[inline(never)]
    fn insert(&mut self, effort: &Effort, round: usize, b: &Batch, at: usize, count: usize, compare: bool) {
        let window: &Window = b.window;
        let text: &[u8; ENOUGH + 8] = window[at % PLACES..].first_chunk().unwrap();
        // The highest bytes that count, multiplied with a random number: the others don't fit.
        let unused = self.unused(effort, round);
        let factor = 0x9e37_79b9_7f4a_7c15 << unused >> (16 - effort.bits) % 16;
        // It has at least one entry for each number of 16 bits, although not all of them are in use with fewer bits.
        let table = self.tables.get_mut(round << effort.bits..).and_then(|table| table.first_chunk_mut::<PLACES>());
        let Some(table) = table else { return };
        let most = (1 << effort.bits) - 1;
        for (i, old) in self.old.iter_mut().enumerate().take(count) {
            no_unrolling();
            let position = (b.base + at + i) as u16;
            let hash = (load64(text, i).wrapping_mul(factor) >> 48) as usize & most;
            let entry = &mut table[hash % PLACES];
            // Whether that is too old doesn't matter: it leads to some text in front of the position, and what is there decides
            // whether it's a match.
            *old = replace(entry, position).wrapping_sub(position) | 0x8000;
        }
        if !compare {
            return;
        }
        let mask = if round == 0 { 0 } else { !0 >> unused };
        let mut i = effort.half as usize;
        while i < count {
            (self.back[i % ENOUGH], self.differs[i % ENOUGH]) = self.compare(b, at, i, mask);
            i += 1 + effort.half as usize;
        }
    }

    /// Lists the matches of `count` positions from `at` on. If one has [`ENOUGH`] bytes, then the part ends in front of it. Returns
    /// where that is.
    #[inline(never)]
    fn list(&mut self, effort: &Effort, b: &Batch, at: usize, count: usize, part: &mut Part) -> usize {
        let ways: &mut [Way; ENOUGH] = part.ways[(at - part.from) % LIST..].first_chunk_mut().unwrap();
        let last = effort.rounds.len() - 1;
        let mask = if last == 0 { 0 } else { !0 >> self.unused(effort, last) };
        let mut i = effort.half as usize;
        while i < count {
            let (back, differs) = self.compare(b, at, i, mask);
            let back = back as usize;
            let len = match NonZero::new(differs) {
                Some(differs) => differs.trailing_zeros() as usize / 8,
                None => {
                    let (at, offset) = (at + i, PLACES - back);
                    if self.same[0] != offset || at >= self.same[1] {
                        self.same = [offset, at + equal(b.window, b.limit, at, offset)];
                    }
                    if self.same[1] - at >= ENOUGH {
                        (part.to, part.end, part.offset) = (at, self.same[1], offset);
                        break;
                    }
                    // Then a long match behind the part has at least 3 bytes that aren't in this one.
                    (self.same[1] - at).min(ENOUGH - 2)
                }
            };
            let offset = (self.offset[(back >> 4) % (1 << 12)] as Way) << 32;
            ways[i % ENOUGH] = self.length[len % 256] + offset + (((at + i + back) as u16 as Way) << 16);
            i += 1 + effort.half as usize;
        }
        part.to
    }

    /// Finds the cheapest way from each position of the parts to their ends.
    #[inline(never)]
    fn find(&self, half: bool, window: &Window, parts: &mut [Part; 2]) {
        let from = [0, 1].map(|n| parts[n].from);
        let counts = [0, 1].map(|n| (parts[n].to - from[n]).min(LIST));
        if !WIDE {
            // There are too few registers for two at once.
            for n in 0..2 {
                no_unrolling();
                let mut lane = begin(&mut parts[n]);
                for i in (0..counts[n]).rev() {
                    lane.go_on(self, window, from[n], &mut parts[n].ways, i, !half || i % 2 == 1);
                }
            }
            return;
        }
        let (mut first, mut second) = (Lane { cost: 0, last: NONE }, Lane { cost: 0, last: NONE });
        // The longer part begins, while the other lane goes through memory that nobody uses.
        let mut start = counts[0].max(counts[1]);
        for i in (0..start).rev() {
            if unlikely(i + 1 == start) {
                start = counts[0].min(counts[1]);
                if counts[0] == i + 1 {
                    first = begin(&mut parts[0]);
                }
                if counts[1] == i + 1 {
                    second = begin(&mut parts[1]);
                }
            }
            let own = !half || i % 2 == 1;
            first.go_on(self, window, from[0], &mut parts[0].ways, i, own);
            second.go_on(self, window, from[1], &mut parts[1].ways, i, own);
        }
    }
}

/// The better one of two ways. Nobody can predict which one that is, so this must not become a branch, which is what the compiler
/// makes of a choice between two pairs of registers.
#[inline(always)]
fn better(a: Way, b: Way) -> Way {
    if WIDE {
        return pick(a < b, a, b);
    }
    let less = a.wrapping_sub(b);
    b.wrapping_add(less & (less as i64 >> 63) as u64)
}

/// What a lane starts with at the end of a part. Behind that, nothing costs anything.
#[inline(never)]
fn begin(part: &mut Part) -> Lane {
    part.ways[(part.to - part.from).min(LIST)..][..ENOUGH].fill(0);
    // A long match can go on in front of its place, too, for nothing.
    let long = (part.to.wrapping_sub(part.offset).wrapping_sub(1) as u16 as Way) << 16 | ENOUGH as Way;
    Lane { cost: 0, last: if part.end > part.to { long } else { NONE } }
}

/// One of the two parts that [`Work::find`] goes through from their ends
struct Lane {
    /// The cost of the best way from the last position
    cost: Way,
    /// The best way from there that begins with a match
    last: Way,
}

impl Lane {
    /// Goes to the position in front, which has the number `i` in its part. `own` says whether it was looked up.
    #[inline(always)]
    fn go_on(&mut self, work: &Work, window: &Window, from: usize, ways: &mut [Way; LIST + 256], i: usize, own: bool) {
        let i = i % LIST;
        let byte = window[(from + i) % PLACES];
        // The last match, with one byte more
        let there = window[(self.last as u32 >> 16) as usize];
        let longer = self.last.wrapping_add(work.longer[self.last as u8 as usize]);
        self.last = if WIDE {
            pick(there == byte, longer, NONE)
        } else {
            let other = ((there != byte) as u32).wrapping_neg() as Way;
            longer & !(other << 32 | other) | other << 32 & NONE
        };
        if own {
            let own = ways[i];
            self.last = better(self.last, own.wrapping_add(ways[i + own as u8 as usize] & COST));
        }
        // A long match that goes on in front of its place may cost less than nothing, if the next length has a cheaper symbol.
        let way = better(self.last, self.cost.wrapping_add(work.literal[byte as usize]));
        self.cost = way & COST;
        ways[i] = way;
    }
}

/// Lists the matches on the cheapest way from `at` on, and the long one behind it. Returns where the last one ends, or the part.
#[inline(never)]
fn walk(part: &Part, found: &mut Found, mut at: usize) -> usize {
    let mut n = found.count;
    while at < part.to {
        let way = part.ways[(at - part.from) % LIST];
        let end = at + way as u8 as usize;
        let offset = at.wrapping_sub((way as u32 >> 16) as usize + 1) % PLACES;
        let next = (n + 1) % MATCHES;
        // Places in front of the start of the stream look like those at the end of the window.
        let start = at.max(offset);
        (found.start[next], found.end[next], found.offset[next]) = (start as u32, end as u32, offset as u32);
        n += (end >= start + MIN_MATCH) as usize;
        // The cheapest way always has a length: anything else costs too much.
        at = end;
    }
    if part.end > part.to {
        // Only the long match itself can have so many bytes in the part's last match.
        if at != part.to + ENOUGH {
            n += 1;
            (found.start[n % MATCHES], found.offset[n % MATCHES]) = (at as u32, part.offset as u32);
        }
        at = part.end;
        found.end[n % MATCHES] = at as u32;
    }
    found.count = n;
    at
}
