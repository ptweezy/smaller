//! The smallest output: only the size matters here.
//!
//! For each position, [`trees`] find the nearest match of every length. This is done once. Then [`way`] finds the cheapest
//! way through a part of the input if every symbol has a certain price, and it does so again and again, because the prices
//! are those of the symbols on the way before that. Blocks are made of small pieces, by joining neighbours as long as that
//! makes the output smaller, and each block has prices of its own.
mod lanes;
mod lens;
#[cfg(test)]
mod tests;
mod trees;
mod way;

use super::NoSpace;
use super::block::{Matches, Stream};
use super::counts::{Counts, add_all, sums};
use super::middle::{self, Cpu, Rows, Spread, Ways};
use super::tables::*;
use crate::common::*;
use crate::mem::zeroed;
use alloc::boxed::Box;
use lens::Lens;
use trees::Trees;
pub(crate) use trees::{encode, same};
use way::Way;

/// So many bytes are looked at together, or fewer if there are too many matches. More of them make the output smaller, by 0.02%
/// from 2^18 to 2^19 and from there to 2^20, but the memory is about 32 times as large.
const REGION: usize = (1 << 20) - 1;
/// The tables for look-ups take too long to clear for fewer bytes than this, and trees find more.
const FEW: usize = 1 << 15;
/// More pieces than a region ever has: in each of three passes, one more for every 512 bytes, if none of them are joined
const PIECES: usize = 1 << 13;

/// How much time a level takes
pub(crate) struct Effort {
    /// So many bytes are looked at together, or fewer if there are too many matches.
    region: usize,
    /// How often it looks for the cheapest way, and how many passes are still to come when blocks are cut into pieces of so many bytes
    passes: usize,
    cuts: core::ops::Range<usize>,
    piece: usize,
    /// How often it looks for better codes in each of the last two passes
    tries: usize,
}
/// The last two levels
pub(crate) static LEVELS: [Effort; 2] = [
    Effort { region: middle::REGION, passes: 3, cuts: 1..3, piece: 4096, tries: 0 },
    // With 22 passes, the output is 0.006% smaller.
    Effort { region: REGION, passes: 8, cuts: 3..6, piece: 512, tries: 16 },
];

/// A piece of the input, or several of them that have become a block: where it ends in the region, the number of its counts, how
/// many bits it takes, and how many fewer if it is joined with the one before it.
type Block = [u32; 4];

zeroable! {
    #[repr(C)]
    pub(crate) struct Best {
        /// The blocks are at 1 to `count`. In front of them is an empty one, and behind them another one that ends where the last
        /// one does.
        count: usize,
        /// How many passes are still to come, how long pieces are at least, and how often it looks for better codes
        left: usize,
        cut: usize,
        tries: usize,
        /// Whether matches come from look-ups, and how many bytes of the stream are missing in front of the input
        looks_up: usize,
        base: usize,
        blocks: [Block; PIECES],
        /// The codes of a block are made for these counts. They aren't always its own.
        model: Counts,
        lens: Lens,
        trees: Trees,
        rows: Rows,
        ways: Ways,
        way: Way,
        counts: [Counts; PIECES],
    }
}

/// For the lab: 1 = exact short matches, 2 = exact long ones, 4 = the exact path finder, 8 = that one without rows for 19 to 34 bytes
pub(super) const EXACT: u32 = match option_env!("EXACT") {
    Some(x) => x.as_bytes()[0] as u32 - b'a' as u32,
    None => 0,
};
/// 1 = the exact path finder also with look-ups
const PATH: u32 = match option_env!("PATHS") {
    Some(x) => x.as_bytes()[0] as u32 - b'a' as u32,
    None => 0,
};
const PASSES: usize = match option_env!("PASSES") {
    Some(x) => x.as_bytes()[0] as usize - b'0' as usize,
    None => 0,
};

const CUTS: core::ops::Range<usize> = match option_env!("CUTS") {
    Some(x) => match x.as_bytes()[0] {
        b'b' => 1..2,
        b'c' => 2..3,
        _ => 1..3,
    },
    None => 1..3,
};
/// So many shorter lengths are tried if a match has more than 34 bytes, without waiting for each other. 0 = all, one after the other
pub(super) const STEPS: usize = match option_env!("STEPS") {
    Some(x) => x.as_bytes()[0] as usize - b'a' as usize,
    None => 0,
};

impl Best {
    pub(crate) fn new() -> Option<Box<Best>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, cpu: Option<Cpu>, effort: &Effort, stream: &mut Stream) -> Result<(), NoSpace> {
        let (mut to, input) = (stream.segment.from, stream.segment.input);
        let effort = &Effort { passes: if PASSES > 0 && effort.passes < 8 { PASSES } else { effort.passes }, cuts: if effort.passes < 8 { CUTS } else { effort.cuts.clone() }, ..*effort };
        let cpu = cpu.filter(|_| EXACT & 4 == 0);
        let cpu = cpu.filter(|_| if to == 0 { !stream.segment.last || input.len() > FEW } else { self.looks_up != 0 });
        self.base = stream.segment.base;
        if to == 0 {
            self.looks_up = cpu.is_some() as usize;
            if cpu.is_some() {
                self.rows.start();
            }
            if cpu.is_none() || EXACT != 0 {
                self.trees.roots.fill(0);
                self.trees.position = WINDOW_SIZE as u32;
            }
        }
        loop {
            let from = to;
            if let Some(cpu) = cpu {
                to = input.len().min(from + effort.region);
                let Way { short, long, .. } = &mut self.way;
                prof!(search, self.rows.find(cpu, input, [from, to], self.base, Spread { short, long }));
                if EXACT != 0 {
                    let (n, short, long) = (to - from, short.to_vec(), long.to_vec());
                    let end = self.search(input, from, effort.region);
                    assert_eq!(end, to);
                    self.way.spread(n);
                    let Way { short: s, long: l, .. } = &mut self.way;
                    if EXACT & 1 == 0 {
                        s[..n].copy_from_slice(&short[..n]);
                    }
                    if EXACT & 2 == 0 {
                        l[..n].copy_from_slice(&long[..n]);
                    }
                    s[n..n + 512].copy_from_slice(&short[n..n + 512]);
                    l[n..n + 512].copy_from_slice(&long[n..n + 512]);
                    self.rows.new.fill(0);
                    for i in 0..n {
                        let len = (l[i] as usize >> 20).min(n - i);
                        l[i] = if len > 18 { (len as u32) << 20 | l[i] % (1 << 20) } else { 0 };
                    }
                    #[cfg(all(feature = "prof", feature = "std"))]
                    if EXACT & 16 != 0 {
                        extern crate std;
                        let class = |len: usize| [19, 27, 35, 65, 129, 257, 258, 999].iter().position(|&end| len < end).unwrap();
                        let mut shorter = [[0; 8]; 8];
                        let (mut farther, mut nearer, mut same, mut shown) = ([0; 8], [0; 8], [0; 8], 0);
                        for i in 0..n {
                            let ((a, d), (b, e)) = ((long[i] >> 20, long[i] % (1 << 15)), (l[i] >> 20, l[i] % (1 << 15)));
                            let c = class(b as usize);
                            if a < b {
                                shorter[c][class(a as usize)] += 1;
                                if shown < 12 && (i == 0 || long[i - 1] >> 20 >= l[i - 1] >> 20) {
                                    shown += 1;
                                    std::println!("AT {} found {a} from {} but there is {b} from {}", from + i, d + 1, e + 1);
                                }
                            } else if b > 0 {
                                *(if d > e { &mut farther[c] } else if d < e { &mut nearer[c] } else { &mut same[c] }) += 1;
                            }
                        }
                        std::println!("REGION {from}: same {same:?} farther {farther:?} nearer {nearer:?}\n   shorter (rows: exact length 0-18, -26, -34, -64, -128, -256, 257, 258; columns: the one found): {shorter:?}");
                    }
                    for i in 0..n {
                        let (now, next) = (l[i], if i + 1 < n { l[i + 1] } else { 0 });
                        let goes_on = next != 0 && now % (1 << 20) == next % (1 << 20) && now >> 20 == (next >> 20) + 1;
                        if now != 0 {
                            let symbol = (now >> 15) as u8 % 32;
                            s[i] = s[i].map(|other| other.min(symbol));
                            self.rows.new[i / 64] |= (!goes_on as u64) << (i % 64);
                        }
                    }
                }
                if PATH == 1 {
                    let Way { long, more, .. } = &mut self.way;
                    for (more, long) in more[..to - from].iter_mut().zip(&*long) {
                        if *long != 0 {
                            let (len, symbol) = (*long as usize >> 20, (*long >> 15) as u8 % 32);
                            *more = [31; 16];
                            more[..(len - 18).min(16)].fill(symbol);
                        }
                    }
                }
            } else {
                to = prof!(search, self.search(input, from, effort.region));
                prof!(lists, self.way.spread(to - from));
            }
            self.start(to - from, from > 0 && effort.tries == 0);
            for left in (0..if stream.segment.known { 0 } else { effort.passes }).rev() {
                no_unrolling();
                self.left = left;
                self.cut = if effort.cuts.contains(&left) { ((to - from) / 32 + 64).min(effort.piece) } else { !0 };
                self.tries = if left < 2 { effort.tries } else { 0 };
                self.pass(cpu, stream, from)?;
            }
            if to == input.len() {
                return Ok(());
            }
        }
    }

    /// It begins with a single block, in which some lengths are cheaper than others. Then there are fewer lengths with short
    /// codewords, and matches can nearly always be cut so that they have one of them. In English text, this saves 0.3%. If there are
    /// only a few passes, the prices are those of the last block if that wasn't too short.
    fn start(&mut self, len: usize, goes_on: bool) {
        let [start, [end, piece, ..]] = [self.count.wrapping_sub(1), self.count].map(|i| self.blocks[i % PIECES]);
        let old = if goes_on && end.wrapping_sub(start[0]) > 1000 {
            Some(self.counts[piece as usize % PIECES])
        } else {
            None
        };
        self.count = 1;
        self.blocks[1] = [len as u32, 1, 0, 0];
        self.blocks[2][0] = len as u32;
        for (symbol, count) in self.counts[1][..SYMBOLS].iter_mut().enumerate() {
            no_unrolling();
            *count = if symbol <= EOB { 512 } else { 1024 + 256 * (symbol % 2 == 0) as u32 };
            if let Some(old) = &old {
                *count = 8 * old[symbol] + 1;
            }
        }
    }

    /// Finds the cheapest way with new prices, and cuts it into blocks again. The last pass also writes them.
    #[inline(never)]
    fn pass(&mut self, cpu: Option<Cpu>, stream: &mut Stream, from: usize) -> Result<(), NoSpace> {
        let bytes = stream.segment.input.get(from..).unwrap_or_default();
        self.way.start(self.blocks[self.count % PIECES][0] as usize);
        for block in (1..=self.count).rev() {
            no_unrolling();
            prof!(price, self.improve(stream, bytes, block));
            if let Some(cpu) = cpu.filter(|_| PATH == 0) {
                prof!(find, self.find_many(cpu, bytes, block));
            } else {
                prof!(find, self.find(bytes, block));
            }
        }
        let len = self.blocks[self.count % PIECES][0] as usize;
        let (mut at, mut row, mut piece) = (0, 1, 1);
        loop {
            no_unrolling();
            let (to, count) = prof!(walk, self.walk(stream.segment.input, from, at, row, piece));
            // It may have been cut.
            row ^= self.way.ends(to, row) as usize;
            // A match can go on behind a whole block.
            if to > at || len == 0 {
                at = to;
                let counts = &self.counts[piece % PIECES];
                self.blocks[piece % PIECES] = [at as u32, piece as u32, stream.size(counts, counts) as u32, 0];
                if self.left == 0 {
                    prof!(price, self.improve(stream, bytes, piece));
                    let Best { counts, model, way: Way { start, end, offset, .. }, .. } = self;
                    let matches = Matches { base: from, count, start, end, offset };
                    stream.block(from + at, &matches, &counts[piece % PIECES], model)?;
                }
                piece += 1;
            }
            if at >= len {
                break;
            }
        }
        self.blocks[piece % PIECES][0] = at as u32;
        self.count = piece - 1;
        if self.left > 0 {
            prof!(join, self.join(stream));
        }
        Ok(())
    }

    /// Joins neighbours as long as this makes the output smaller, those first that gain the most.
    fn join(&mut self, stream: &mut Stream) {
        // For these, it isn't known yet how much smaller the output gets if they are joined with the one before.
        let (mut first, mut last) = (2, self.count);
        loop {
            for i in first..=last {
                no_unrolling();
                let [before, now] = [i - 1, i].map(|i| self.blocks[i % PIECES]);
                let mut counts = self.counts[now[1] as usize % PIECES];
                add_all(&mut counts, &self.counts[before[1] as usize % PIECES]);
                let size = stream.size(&counts, &counts) as u32;
                self.blocks[i % PIECES][3] = (before[2] + now[2]).wrapping_sub(size);
            }
            let (mut best, mut most) = (0, 0);
            for i in 2..=self.count {
                no_unrolling();
                let gain = self.blocks[i % PIECES][3] as i32;
                if gain > most {
                    (best, most) = (i, gain);
                }
            }
            if best == 0 {
                return;
            }
            let [end, piece, size, gain] = self.blocks[best % PIECES];
            let more = self.counts[piece as usize % PIECES];
            let to = &mut self.blocks[(best - 1) % PIECES];
            add_all(&mut self.counts[to[1] as usize % PIECES], &more);
            (to[0], to[2]) = (end, to[2] + size - gain);
            for i in best..=self.count {
                no_unrolling();
                self.blocks[i % PIECES] = self.blocks[(i + 1) % PIECES];
            }
            self.count -= 1;
            (first, last) = (best - 1, best.min(self.count));
        }
    }
}
