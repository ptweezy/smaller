//! The middle levels for CPUs that have no SIMD instructions, or for which there is no version of its own
//!
//! This finds the cheapest way to write the data with the matches that it knows, like [`middle`](super::middle), but with
//! ordinary instructions, one position after the other, and with hardly any branches that depend on the data. The input goes
//! through three loops, in parts of 4 KB that end earlier if there's a long match:
//!
//! 1. [`look_up`](Work::look_up) asks each hash table where the bytes at a position were last. The answer from the last table
//!    counts whose bytes are the right ones, because later ones know more of them.
//! 2. [`find`](Work::find) goes backwards, and finds the cheapest way from each position to the end. It begins with a literal,
//!    or with the position's own match, or with the last match of those behind it, if that fits the byte here, too. So matches
//!    get longer at their start, which is why one candidate for each position is enough. Each step has to wait for the one
//!    before it, so this goes through two parts at once.
//! 3. [`walk`] follows the cheapest way, and lists its matches.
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

/// Places in a window have 16 bits.
const PLACES: usize = 1 << 16;
const BATCH: usize = 1 << 14;
/// A part has so many positions at most. So it never costs more than 16 bits can hold.
const LIST: usize = 1 << 12;
/// A match with so many bytes is taken, whatever it costs, and a part ends in front of it.
const ENOUGH: usize = 64;
const BITS: u32 = 15;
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
}

/// If a literal costs so many 16ths of a bit or less on average, that's cheap.
const CHEAP: u32 = 100;

/// Level 3 and those after it
pub(crate) static LEVELS: [Effort; 6] = [
    Effort { half: true, rounds: &[3], more: 2 },
    Effort { half: false, rounds: &[3], more: 2 },
    Effort { half: false, rounds: &[3, 5], more: 1 },
    Effort { half: false, rounds: &[3, 5], more: 1 },
    Effort { half: false, rounds: &[3, 5, 7], more: 0 },
    Effort { half: false, rounds: &[3, 5, 6, 7], more: 0 },
];

zeroable! {
    pub(crate) struct MiddlePlain {
        work: Work,
        space: Space,
        /// Where the last look-ups ended in the stream
        next: usize,
    }
}

/// A way from a position to the end: what it costs in bits << 32 | where the match at its start comes from in the window, less
/// 1 << 16 | how many bytes that has, or 1 for a literal. So the smaller number is the better way, and one byte more in front
/// is an addition.
type Way = u64;
/// The bits for the cost. As a way, that's worse than all others.
const COST: Way = !0 << 32;

/// The best way from each position of a part to its end, behind which nothing costs anything. At first, it's what the match
/// costs that was found there, without what comes behind it.
type Ways = [Way; LIST + 256];

zeroable! {
    #[repr(C)]
    struct Work {
        /// The ways that are only a literal, or a match of each length without its offset. Lengths that no match has cost
        /// [`NEVER`].
        literal: [Way; 256],
        length: [Way; 256],
        /// What a match of each length changes by if it begins one byte earlier
        longer: [Way; 256],
        /// How many bytes more the look-ups are for
        more: u8,
        /// What offsets cost, for each 16 of them. They are negative numbers with 16 bits, so only the second half is in use.
        offset: [u8; 1 << 12],
        ways: [Ways; 2],
        /// Where the same bytes were last, for each hash value: positions in the stream, modulo 64 KB
        tables: [[u16; 1 << BITS]; ROUNDS],
    }
}

#[cfg(test)]
impl MiddlePlain {
    /// Puts junk into all that an earlier stream may have changed.
    pub(crate) fn spoil(&mut self, junk: &mut Junk) {
        let MiddlePlain { work, space, next } = self;
        spoil(work, junk);
        spoil(next, junk);
        space.spoil(junk);
        // While one lane of `find` waits for the other one, it goes through old ways. No real one costs so much that the sum of two
        // were too large.
        work.ways.as_flattened_mut().iter_mut().for_each(|way| *way &= !0 >> 2);
    }
}

/// What gets looked up at once
#[derive(Clone, Copy)]
struct Part {
    from: usize,
    to: usize,
    /// Where the long match ends that starts there, if there is one
    end: usize,
    offset: usize,
}

impl MiddlePlain {
    pub(crate) fn new() -> Option<Box<MiddlePlain>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, effort: &Effort, stream: &mut Stream) -> Result<(), NoSpace> {
        let MiddlePlain { work, space, next } = self;
        if stream.segment.from == 0 {
            work.tables.as_flattened_mut().fill(0);
            stream.forget();
            *next = 0;
        }
        (stream.learns, stream.price) = (true, 500); // The time for a block matters less here.
        batches::compress(stream, space, &mut |b, found, stream| {
            let (mut at, end) = (b.from, b.limit.min(b.from + BATCH));
            if stream.segment.known {
                return end; // What the decoder has already gets into the tables with the first look-ups.
            }
            // Tables of numbers have cheap literals like texts, but many matches of 3 bytes. Once these have been found, literals
            // aren't cheap any more. So where the data begins or changes, the look-ups are for all matches.
            let unsure = *next == 0 || stream.changed;
            let literals = work.set(stream);
            let more = if literals > CHEAP || unsure { 0 } else { effort.more };
            if replace(&mut work.more, more) != more {
                *next = b.base + b.from - HISTORY.min(b.from); // The tables have to know it by the new hashes.
            }
            while at < end {
                let (mut from, mut parts) = (at, [Part { from: 0, to: 0, end: 0, offset: 0 }; 2]);
                for n in 0..2 {
                    no_unrolling();
                    // What was in a match gets into the tables, too.
                    let missing = ((b.base + from).wrapping_sub(*next) as u16 as usize).min(from);
                    // The first part is half of what is left.
                    let to = from + LIST.min(end.saturating_sub(from) + 1 - n >> 1 - n);
                    parts[n] = work.look_up(effort, b, from - missing, from, to, n);
                    *next = b.base + parts[n].to;
                    from = parts[n].end;
                }
                work.find(effort.half, b.window, &parts);
                for n in 0..2 {
                    no_unrolling();
                    at = walk(&work.ways[n], found, at, &parts[n]);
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
            self.length[i] = (price as Way) << 32 | i as Way;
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

    /// Puts all positions from `first` to `to` into the tables. From `from` on, it finds the last one with the same bytes for all or
    /// half of the positions, for part `n` of the two. That ends in front of a match with [`ENOUGH`] bytes in the first table. In
    /// the others, matches need all bytes that the table is for: then they are longer than what was there before.
    #[inline(never)]
    fn look_up(&mut self, effort: &Effort, b: &Batch, first: usize, from: usize, to: usize, n: usize) -> Part {
        let window: &Window = b.window;
        let ways = &mut self.ways[n % 2];
        let mut part = Part { from, to, end: to, offset: 0 };
        for (round, (table, bytes)) in self.tables.iter_mut().zip(effort.rounds).enumerate() {
            no_unrolling();
            // The highest bytes that count, multiplied with a random number: the others don't fit.
            let unused = 64 - 8 * (bytes + self.more).min(7) as u32;
            let factor = 0x9e37_79b9_7f4a_7c15 << unused;
            let mask = if round == 0 { 0 } else { !0 >> unused };
            let (mut at, mut next) = (first, from + effort.half as usize);
            // The last match with more bytes than the 8 that are compared here
            let (mut offset, mut end) = (0, 0);
            while at < part.to {
                let own = load64(window, at % PLACES);
                let position = b.base.wrapping_add(at) as u16;
                let entry = &mut table[(own.wrapping_mul(factor) >> (64 - BITS)) as usize];
                let old = replace(entry, position);
                if at >= next {
                    // Whether that is too old doesn't matter: it leads to some text in front of the position, and what is there
                    // decides whether it's a match.
                    let back = old.wrapping_sub(position) | 0x8000;
                    let place = (at as u16).wrapping_add(back);
                    let differs = own ^ load64(window, place as usize);
                    let mut len = differs.trailing_zeros() / 8;
                    if unlikely(differs == 0) {
                        if offset != back.wrapping_neg() as usize || at >= end {
                            offset = back.wrapping_neg() as usize;
                            end = at + equal(window, b.limit, at, offset);
                        }
                        if end - at >= ENOUGH && round == 0 {
                            part = Part { from, to: at, end, offset };
                            break;
                        }
                        // Then a long match behind the part has at least 3 bytes that aren't in this one.
                        len = (end - at).min(ENOUGH - 2) as u32;
                    }
                    let offset = (self.offset[(back >> 4) as usize] as Way) << 32 | (place as Way) << 16;
                    let way = self.length[len as u8 as usize] + offset - (1 << 16);
                    let i = (at - from) % LIST;
                    ways[i] = pick(differs & mask == 0, way, ways[i]);
                    next += 1 + effort.half as usize;
                }
                at += 1;
            }
        }
        part
    }

    /// Finds the cheapest way from each position of the parts to their ends.
    #[inline(never)]
    fn find(&mut self, half: bool, window: &Window, [a, b]: &[Part; 2]) {
        let counts = [a, b].map(|part| (part.to - part.from).min(LIST));
        let (mut first, mut second) = (Lane { cost: 0, last: COST }, Lane { cost: 0, last: COST });
        // The longer part begins, while the other lane goes through memory that nobody uses.
        let mut start = counts[0].max(counts[1]);
        for i in (0..start).rev() {
            if unlikely(i + 1 == start) {
                start = counts[0].min(counts[1]);
                if counts[0] == i + 1 {
                    first = begin(&mut self.ways[0], a);
                }
                if counts[1] == i + 1 {
                    second = begin(&mut self.ways[1], b);
                }
            }
            let own = !half || i % 2 == 1;
            first.go_on(self, window, a.from, 0, i, own);
            second.go_on(self, window, b.from, 1, i, own);
        }
    }
}

/// What a lane starts with at the end of a part
#[inline(never)]
fn begin(ways: &mut Ways, part: &Part) -> Lane {
    ways[(part.to - part.from).min(LIST)..][..ENOUGH].fill(0);
    // A long match can go on in front of its place, too, for nothing.
    let long = (part.to.wrapping_sub(part.offset + 1) as u16 as Way) << 16 | ENOUGH as Way;
    Lane { cost: 0, last: if part.end > part.to { long } else { COST } }
}

/// One of the two parts that [`Work::find`] goes through from their ends
struct Lane {
    /// The cost of the best way from the last position
    cost: Way,
    /// The best way from there that begins with a match
    last: Way,
}

impl Lane {
    /// Goes to the position in front, which has the number `i` in part `n`. `own` says whether it was looked up.
    #[inline(always)]
    fn go_on(&mut self, work: &mut Work, window: &Window, from: usize, n: usize, i: usize, own: bool) {
        let (ways, i) = (&mut work.ways[n], i % LIST);
        let byte = window[(from + i) % PLACES];
        // The last match, with one byte more
        let fits = window[(self.last as u32 >> 16) as usize] == byte;
        let longer = self.last.wrapping_add(work.longer[self.last as u8 as usize]);
        self.last = pick(fits, longer, COST);
        if own {
            let own = ways[i];
            let behind = ways[i + own as u8 as usize] & COST;
            self.last = self.last.min(own + behind);
        }
        let way = self.last.min(self.cost + work.literal[byte as usize]);
        self.cost = way & COST;
        ways[i] = way;
    }
}

/// Lists the matches on the cheapest way from `at` on, and the long one behind it. Returns where the last one ends, or the part.
#[inline(never)]
fn walk(ways: &Ways, found: &mut Found, mut at: usize, part: &Part) -> usize {
    let mut n = found.count;
    while at < part.to {
        let way = ways[(at - part.from) % LIST];
        let len = way as u8 as usize; // It's never 0: that would cost too much.
        let offset = at.wrapping_sub((way as u32 >> 16) as usize + 1) % PLACES;
        // Places in front of the start of the stream look like those at the end of the window.
        let missing = offset.saturating_sub(at);
        let next = (n + 1) % MATCHES;
        (found.start[next], found.end[next], found.offset[next]) =
            ((at + missing) as u32, (at + len) as u32, offset as u32);
        n += (len >= missing + MIN_MATCH) as usize;
        at += len;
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
