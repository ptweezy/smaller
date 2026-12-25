//! The middle levels: one candidate for each position, and the cheapest path through them.
//!
//! The input goes through the stages below in chunks. Each stage does the same few steps for all positions of a chunk, so
//! that there are hardly any branches that the CPU can't predict, and most of it is SIMD.
//!
//! 1. [`find`]: hash tables remember where the same 3 bytes were last, the same 5, and so on. Each position keeps the longest
//!    of its matches, of which only the first 8 bytes are known, and the 8 bytes in front of it.
//! 2. [`long`]: the matches of neighbouring positions are often parts of one long match. Its ends get compared byte by byte.
//! 3. [`price`]: what each literal and each offset costs is known from what came before.
//! 4. [`path`] goes backwards through many segments of the chunk side by side, and finds the cheapest way from each position
//!    to the end of its segment. A match that also fits the bytes in front of it is handed on to them, which is why one
//!    candidate for each position is enough. Then it follows the cheapest way and lists its matches.
//!
//! All of this needs AVX2 or NEON. Other CPUs use `chains`.
// Without SIMD, that is all there is.
#![cfg_attr(
    not(any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
    )),
    allow(dead_code, unreachable_code, unused_imports)
)]
#[macro_use]
mod simd;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
pub(crate) mod chains;
mod find;
mod long;
pub(crate) mod many;
mod path;
mod price;
#[cfg(test)]
mod tests;

use super::NoSpace;
use super::block::{BLOCK_MAX, Lengths, Matches, Segment, Stream};
use super::tables::*;
use crate::common::*;
use crate::mem::zeroed;
use alloc::boxed::Box;
use find::{Found, Table};
use long::Longs;
use path::Path;
use price::{Priced, Prices};
pub(crate) use simd::Cpu;

/// Paths are computed for so many segments at the same time, independently of each other.
const LANES: usize = 32;
/// So many bytes are in a segment.
const ROWS: usize = 256;
const CHUNK: usize = LANES * ROWS;
/// The encoder gets the matches of so many bytes at a time. Then there are new prices.
const PART: usize = 2 * CHUNK;
/// If the last match goes on for so many bytes, they aren't searched.
const REPEAT: usize = 1024;
/// The input is copied to a window that starts again after this many bytes, so that a position fits in 16 bits.
const WINDOW: usize = 1 << 16;
/// So many of the bytes that follow a chunk are in the window, too: enough to compare the longest match.
const AHEAD: usize = MAX_MATCH + 14;
const LIST: usize = (PART + MAX_MATCH) / MIN_MATCH + 1 + Matches::SLACK;

/// The shortest match of 5 bytes and more that isn't tried with every length, but only as long as it can be
const LONG: usize = 16;
/// With all matches, the path also looks at so many bytes behind each segment.
const MORE: usize = 32;

/// Behind the window's end, there is room for the rest of the last segment, and for the piece that begins there.
type Window = [u8; find::FRONT + WINDOW + ROWS + 2 * find::PIECE + 32];
/// Something about the same position in each segment
type Row = [u8; LANES];

/// A look-up for every position: it finds the last one with so many equal bytes, which are 3 to 7 or [`LONG_STRING`], in a table
/// with so many entries for large inputs, as a power of 2. There is none for 0 bytes, and none after it.
type Round = (u8, u8);
type Rounds = [Round; 4];

/// If a literal costs so many 16ths of a bit or less on average, that's cheap.
const CHEAP: u32 = 104;

/// How much work goes into the search: the look-ups where literals are expensive, those where they are cheap, and those where they
/// are cheap in data that isn't known yet. The tables stay the same. In texts, literals are cheap, and short matches are rarely
/// worth it, so look-ups are for longer strings there.
pub(crate) type Effort = [Rounds; 3];

/// Level 4 and those after it. Each one makes the output smaller, and takes longer.
pub(crate) static LEVELS: [Effort; 5] = [
    [rounds([(3, 15)]), rounds([(5, 15)]), rounds([(5, 15), (3, 14)])],
    [rounds([(3, 14), (5, 14)]), rounds([(4, 14), (6, 14)]), rounds([(4, 14), (6, 14), (3, 14)])],
    [rounds([(3, 15), (5, 15)]), rounds([(4, 15), (6, 15)]), rounds([(4, 15), (6, 15), (3, 14)])],
    [rounds([(3, 15), (5, 15), (7, 15)]); 3],
    [[(3, 16), (5, 16), (7, 16), (find::LONG_STRING, 16)]; 3],
];

const fn rounds<const N: usize>(some: [Round; N]) -> Rounds {
    let (mut all, mut i) = ([(0, 0); 4], 0);
    while i < N {
        all[i] = some[i];
        i += 1;
    }
    all
}

zeroable! {
    pub(crate) struct Middle {
        found: Found,
        /// Each round has its own one.
        tables: [Table; 4],
        longs: Longs,
        priced: Priced,
        path: Path,
        lists: Lists,
        prices: Prices,
        /// The offset of the last match if that went as far as it could, or 0
        goes_on: usize,
    }
}

zeroable! {
    /// The matches of a part of the input
    struct Lists {
        start: [u32; LIST],
        end: [u32; LIST],
        offset: [u32; LIST],
        count: usize,
    }
}

impl Lists {
    /// The offset of the last match if it ends here, or 0
    fn offset_at(&self, end: usize) -> usize {
        let last = self.count.wrapping_sub(1);
        if self.count > 0 && self.end[last] as usize == end { self.offset[last] as usize } else { 0 }
    }

    /// The last match, which ends at `start`, goes on to `end`. If it was in another part, this makes a new one.
    fn go_on(&mut self, start: usize, end: usize, offset: usize) {
        if self.count == 0 {
            (self.start[0], self.offset[0], self.count) = (start as u32, offset as u32, 1);
        }
        self.end[self.count - 1] = end as u32;
    }

    /// Adds one match.
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    #[inline(always)]
    fn push(&mut self, start: usize, end: usize, offset: usize) {
        let n = self.count.min(LIST - 1);
        (self.start[n], self.end[n], self.offset[n]) = (start as u32, end as u32, offset as u32);
        self.count = n + 1;
    }

    /// Adds matches: where they begin and end in a chunk that begins at `at`, and their offsets - 1. What belongs together
    /// becomes one.
    #[inline(always)]
    fn add<'a>(&mut self, matches: impl Iterator<Item = (&'a u16, (&'a u16, &'a u16))>, at: u32) {
        let mut n = self.count;
        let (mut last_end, mut last_offset) = match n.checked_sub(1) {
            Some(last) => (self.end[last], self.offset[last]),
            None => (0, 0),
        };
        for (&start, (&end, &offset)) in matches {
            let [start, end] = [start, end].map(|x| at.wrapping_add(x as u32));
            let offset = offset as u32 + 1;
            // That's rare: mostly, the path hands a match on as one.
            if start == last_end && offset == last_offset {
                n = n.saturating_sub(1);
            } else if n < LIST {
                self.start[n] = start;
            }
            if n >= LIST {
                break;
            }
            (self.end[n], self.offset[n]) = (end, offset);
            (last_end, last_offset) = (end, offset);
            n += 1;
        }
        self.count = n;
    }

    /// The last matches may go on behind the end of the input, or even begin there.
    #[inline(always)]
    fn cut(&mut self, end: u32) {
        for i in (0..self.count.min(LIST)).rev() {
            no_unrolling();
            self.end[i] = self.end[i].min(end);
            if self.start[i] + MIN_MATCH as u32 <= self.end[i] {
                break;
            }
            self.count = i;
        }
    }

    fn matches(&self, base: usize) -> Matches<'_> {
        Matches { base, count: self.count, start: &self.start, end: &self.end, offset: &self.offset }
    }
}

/// A chunk of the input
#[derive(Clone, Copy)]
struct Chunk {
    /// Where it is in the input
    from: usize,
    /// Where it is in the stream. A chunk never goes on behind the window's end.
    position: usize,
    size: usize,
}

impl Chunk {
    /// The next one if so many bytes are left, which is at least one
    fn new(from: usize, position: usize, left: usize) -> Chunk {
        Chunk { from, position, size: left.min(CHUNK).min(WINDOW - position % WINDOW) }
    }

    /// Where the last segment ends that is used
    #[inline(always)]
    fn end(&self) -> usize {
        self.size.next_multiple_of(ROWS)
    }
}

impl Middle {
    pub(crate) fn new() -> Option<Box<Middle>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, cpu: Cpu, effort: &Effort, stream: &mut Stream) -> Result<(), NoSpace> {
        let Segment { input, mut from, last, known, .. } = stream.segment;
        if from == 0 {
            self.found.start(&mut self.tables, &effort[2], if last { input.len() } else { usize::MAX });
            self.prices.guess(stream);
            stream.forget();
            self.goes_on = 0;
        }
        if known {
            self.goes_on = 0;
        }
        (stream.learns, stream.price) = (true, 500); // The time for a block matters less here.
        self.lists.count = 0;
        // Tables of numbers have cheap literals like texts, but many matches of 3 bytes. Once these have been found, literals
        // aren't cheap any more. So where the data begins or changes, the look-ups are for both kinds.
        let mut unsure = from == 0;
        // There's nothing in front of the first bytes of a stream to compare. So they aren't part of any chunk.
        let mut next = from.max(find::FRONT).min(input.len());
        // How far the matches go, which can be behind the last chunk's end. What is known needs none. Positions in front of
        // `useful` don't have to get into the tables.
        let (mut at, mut useful) = (if known { input.len() } else { next }, 0);
        loop {
            let same = repeated(&input[..input.len().min(from + BLOCK_MAX - CHUNK)], at, self.goes_on);
            if same > 0 {
                self.lists.go_on(at - from, at + same - from, self.goes_on);
                at += same;
                // Whatever comes later finds its matches in the last one of the repeated parts.
                useful = at - self.goes_on;
            }
            if next < input.len() {
                let Middle { found, tables, longs, priced, path, lists, prices, .. } = self;
                let rounds = &effort[if prices.literals > CHEAP { 0 } else { 1 + unsure as usize }];
                let chunk = found.chunk(cpu, tables, rounds, &stream.segment, next, useful);
                next += chunk.size;
                if at < next {
                    let left = input.len() - chunk.from;
                    prof!(ends, long::find(cpu, longs, found, &chunk, left));
                    prof!(price, price::literals(cpu, &mut priced.literal, found, prices, &chunk));
                    prof!(price, price::matches(cpu, priced, found, prices, &chunk));
                    prof!(path, path::find(cpu, path, found, longs, priced, prices));
                    at = prof!(walk, path::walk(cpu, path, found, longs, &chunk, at, from, input.len(), lists));
                    self.goes_on = lists.offset_at(input.len().min(next + MAX_MATCH) - from);
                }
            }
            let done = next == input.len();
            if done && !known || next + CHUNK > from + PART && at < input.len() {
                prof!(encode, stream.add(at, &self.lists.matches(from)))?;
                prof!(prices, self.prices.update(stream, false));
                (from, self.lists.count, unsure) = (at, 0, stream.changed);
            }
            if done {
                return Ok(());
            }
        }
    }
}

/// For how many bytes a match with this offset goes on from `at` to the end of this input, or 0 if they aren't worth it to leave
/// out the search
#[inline(never)]
fn repeated(input: &[u8], at: usize, offset: usize) -> usize {
    if offset == 0 || offset > at || at > input.len() {
        return 0;
    }
    let same = super::batches::equal(input, input.len(), at, offset);
    if same < REPEAT { 0 } else { same }
}
