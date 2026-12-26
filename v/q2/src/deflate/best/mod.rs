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
use super::tables::*;
use crate::common::*;
use crate::mem::zeroed;
use alloc::boxed::Box;
use lens::Lens;
use trees::Trees;
use way::Way;

/// So many bytes are looked at together, or fewer if there are too many matches. More of them make the output smaller, by 0.02%
/// from 2^18 to 2^19 and from there to 2^20, but the memory is about 32 times as large.
const REGION: usize = (1 << 20) - 1;
/// More pieces than a region ever has: in each of three passes, one more for every 512 bytes, if none of them are joined
const PIECES: usize = 1 << 13;
/// How often it looks for the cheapest way. With 22 passes, the output is 0.006% smaller.
const PASSES: usize = 8;

/// A piece of the input, or several of them that have become a block: where it ends in the region, the number of its counts, how
/// many bits it takes, and how many fewer if it is joined with the one before it.
type Block = [u32; 4];

zeroable! {
    #[repr(C)]
    pub(crate) struct Best {
        /// The blocks are at 1 to `count`. In front of them is an empty one, and behind them another one that ends where the last
        /// one does.
        count: usize,
        /// How many passes are still to come, and how long pieces are at least
        left: usize,
        cut: usize,
        blocks: [Block; PIECES],
        /// The codes of a block are made for these counts. They aren't always its own.
        model: Counts,
        lens: Lens,
        trees: Trees,
        way: Way,
        counts: [Counts; PIECES],
    }
}

impl Best {
    pub(crate) fn new() -> Option<Box<Best>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, stream: &mut Stream) -> Result<(), NoSpace> {
        let mut to = stream.segment.from;
        if to == 0 {
            self.trees.roots.fill(0);
            self.trees.position = WINDOW_SIZE as u32;
        }
        loop {
            let (from, input) = (to, stream.segment.input);
            to = prof!(search, self.search(input, from));
            prof!(lists, self.way.spread(to - from));
            self.start(to - from);
            for left in (0..if stream.segment.known { 0 } else { PASSES }).rev() {
                no_unrolling();
                self.left = left;
                self.pass(stream, from)?;
            }
            if to == input.len() {
                return Ok(());
            }
        }
    }

    /// It begins with a single block, in which some lengths are cheaper than others. Then there are fewer lengths with short
    /// codewords, and matches can nearly always be cut so that they have one of them. In English text, this saves 0.3%.
    fn start(&mut self, len: usize) {
        self.count = 1;
        self.cut = (len / 32 + 64).min(512);
        self.blocks[1] = [len as u32, 1, 0, 0];
        self.blocks[2][0] = len as u32;
        for (symbol, count) in self.counts[1][..SYMBOLS].iter_mut().enumerate() {
            no_unrolling();
            *count = if symbol <= EOB { 512 } else { 1024 + 256 * (symbol % 2 == 0) as u32 };
        }
    }

    /// Finds the cheapest way with new prices, and cuts it into blocks again. The last pass also writes them.
    #[inline(never)]
    fn pass(&mut self, stream: &mut Stream, from: usize) -> Result<(), NoSpace> {
        let bytes = stream.segment.input.get(from..).unwrap_or_default();
        self.way.start(self.blocks[self.count % PIECES][0] as usize);
        for block in (1..=self.count).rev() {
            no_unrolling();
            prof!(price, self.improve(stream, bytes, block));
            prof!(find, self.find(bytes, block));
        }
        let (mut at, mut block, mut piece) = (0, 1, 1);
        while block <= self.count {
            no_unrolling();
            let count;
            (at, count) = prof!(walk, self.walk(bytes, at, block % 2, piece));
            // It may have been cut.
            block += self.way.ends(at, block) as usize;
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
        self.blocks[piece % PIECES][0] = at as u32;
        self.count = piece - 1;
        prof!(join, self.join(stream));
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
