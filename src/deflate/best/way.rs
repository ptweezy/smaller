//! The cheapest way through a part of the input
use super::lanes::{Lanes, Loops};
use super::*;
use crate::deflate::counts::{extra_size, log, static_size};
use crate::deflate::table::Table;
use crate::deflate::tokens::{LENGTHS, OFFSETS};

/// More positions than a region has, and the most matches that it can have: all that are longer than every nearer one, for each
/// position
pub(super) const SIZE: usize = REGION + 1;
pub(super) const FOUND: usize = 4 * SIZE;
const LIST: usize = SIZE / 2;

/// All lengths up to this one are tried. Of longer ones, only the last ones with the same symbol are.
pub(super) const SHORT: usize = MIN_MATCH + 15;
/// The symbol of an offset for lengths that no match has
pub(super) const NONE: u8 = 31;

/// Costs are in 1/16 bits.
const BIT: u32 = 16;
/// So many positions in a row have costs that fit into 16 bits, if something is taken away that is so much below the least one near
/// them. A long match can make them a bit smaller than that one.
const PART: usize = 128;
const BELOW: u32 = 1 << 12;
/// Behind the end, everything costs so much more.
const TOO_MUCH: u32 = 1 << 15;

zeroable! {
    #[repr(C)]
    pub(super) struct Way {
        /// The price of each symbol with its extra bits, and of each length without its offset
        symbols: [u32; 512],
        lens: [u32; 512],
        /// The matches of the last piece
        pub(super) start: [u32; LIST],
        pub(super) end: [u32; LIST],
        pub(super) offset: [u32; LIST],
        /// Where the matches of each position begin in the list of all
        pub(super) first: [u32; SIZE],
        pub(super) found: [u32; FOUND],
        /// For each position, the symbol of the offset of the nearest match with each short length, and the longest match, if that
        /// has more bytes
        pub(super) short: [[u8; 16]; SIZE],
        pub(super) long: [u32; SIZE],
        /// The cost of the cheapest way from there to the end. Near the border of two blocks, each of them has its own.
        costs: [[u32; SIZE]; 2],
        /// The first step of this way, which is as long as the match, 1 for a literal, or 0 where the next block begins
        steps: [[u16; SIZE]; 2],
    }
}

/// The number of the symbol of a length among those of all lengths
#[inline(never)]
fn slot(len: usize) -> usize {
    length_slot(len - MIN_MATCH).0
}

impl Way {
    /// Sets the prices for a block with these counts. If it takes no more bits than `least` with the static codes, it gets their
    /// prices. Otherwise, they are those that symbols with the counts of the model would have if codewords could have any length.
    pub(super) fn set_prices(&mut self, table: &Table, counts: &Counts, model: &Counts, least: u64) {
        let (all, fixed) = (sums(model), extra_size(counts) + static_size(counts) <= least);
        for symbol in 0..SYMBOLS {
            no_unrolling();
            // Unused symbols count as a half. If no offset is used at all, this would be anything.
            let bits = log(2 * all[(symbol >= OFFSETS) as usize]).wrapping_sub(log((2 * model[symbol]).max(1)));
            let extra = if symbol < LENGTHS { 0 } else { EXTRA[symbol - LENGTHS] as u32 };
            let bits = bits.min(15 * 256) / (256 / BIT) + extra * BIT;
            // The lowest bits of an entry say how long the codeword is, together with the extra bits.
            self.symbols[symbol] = if fixed { table[symbol] as u32 % 64 * BIT } else { bits };
        }
        for len in MIN_MATCH..=MAX_MATCH {
            no_unrolling();
            self.lens[len] = self.symbols[LENGTHS + slot(len) % 32];
        }
    }

    /// Fills `short` and `long` for so many positions from the lists of their matches.
    #[inline(never)]
    pub(super) fn spread(&mut self, len: usize) {
        for at in 0..len {
            let [mut i, first] = [at + 1, at].map(|at| self.first[at % SIZE] as usize);
            // The nearest one of those that are long enough comes last.
            let (mut short, mut long) = (u128::from_ne_bytes([NONE; 16]), 0);
            while i > first {
                no_unrolling();
                i -= 1;
                let found = self.found[i % FOUND];
                let len = found >> 20;
                if len as usize > SHORT {
                    long = found.max(long);
                }
                let places = !0 >> (8 * (SHORT as u32).saturating_sub(len));
                let symbols = u128::from_ne_bytes([(found >> 15) as u8 % 32; 16]);
                short = short & !places | symbols & places;
            }
            (self.short[at % SIZE], self.long[at % SIZE]) = (short.to_le_bytes(), long);
        }
    }

    /// Everything starts at the end of the region.
    pub(super) fn start(&mut self, end: usize) {
        for row in 0..2 {
            (self.costs[row][end % SIZE], self.steps[row][end % SIZE]) = (0, 0);
        }
    }

    /// Whether the next block begins there
    pub(super) fn ends(&self, at: usize, row: usize) -> bool {
        self.steps[row % 2][at % SIZE] == 0
    }

    #[inline(always)]
    fn find<L: Lanes>(&mut self, lanes: L, bytes: &[u8], [from, border, to]: [usize; 3], row: usize) {
        let Way { symbols, lens, short, long, costs, steps, .. } = self;
        let steps = &mut steps[row % 2];
        let [even, odd] = costs;
        let (costs, others) = if row.is_multiple_of(2) { (even, odd) } else { (odd, even) };
        let short_lens = lanes.row(&core::array::from_fn(|i| lens[MIN_MATCH + i] as u16));
        let offsets = lanes.table(&core::array::from_fn(|i| if i < 30 { symbols[OFFSETS + i] as u16 } else { !0 }));
        // Another block goes on from `border` on at the earliest.
        (costs[to % SIZE], steps[to % SIZE]) = (others[to % SIZE], 0);
        others[from..border].fill(!0);
        for i in 1..=SHORT + 1 {
            no_unrolling();
            costs[(to + i) % SIZE] = costs[to % SIZE] + TOO_MUCH;
        }
        let mut end = to;
        while end > from {
            no_unrolling();
            // The costs from here on
            let near: [u32; SHORT + 1] = core::array::from_fn(|i| costs[(end + i) % SIZE]);
            let base = near.iter().fold(!0, |a, &b| a.min(b)).wrapping_sub(BELOW);
            let relative = |cost: u32| cost.wrapping_sub(base) as u16;
            let mut near = lanes.row(&core::array::from_fn(|i| relative(near[MIN_MATCH + i])));
            let start = end.saturating_sub(PART).max(from);
            for at in (start..end).rev() {
                no_unrolling();
                near = lanes.push(near, relative(costs[(at + MIN_MATCH) % SIZE]));
                let least = lanes.least(near, short_lens, &offsets, &short[at % SIZE]);
                let literal = symbols[bytes.get(at).copied().unwrap_or(0) as usize];
                let (mut best, mut step) = (costs[(at + 1) % SIZE] + literal, 1);
                let mut or = |cost: u32, len: u32| (best, step) = if cost < best { (cost, len) } else { (best, step) };
                or(base.wrapping_add(least >> 16), MIN_MATCH as u32 + least % 16);
                or(others[at % SIZE], 0);
                let long = long[at % SIZE];
                if long != 0 {
                    let offset = symbols[OFFSETS + (long >> 15) as usize % 32];
                    let mut len = (long as usize >> 20).min(to - at);
                    while len > SHORT {
                        no_unrolling();
                        or(costs[(at + len) % SIZE] + lens[len % 512] + offset, len as u32);
                        // The longest one with the symbol before, but length 257 is worth no try
                        let bits = (len - MIN_MATCH).ilog2() - 2;
                        len = (len - MIN_MATCH >> bits << bits) + MIN_MATCH - 1;
                    }
                }
                (costs[at % SIZE], steps[at % SIZE]) = (best, step as u16);
            }
            end = start;
        }
    }
}

impl Best {
    /// Where the end of a block could be at the earliest. It moves by at most a quarter of a block at once. This makes the output
    /// 0.02% smaller, and 0.1% with 4 KB.
    fn low(&self, block: usize) -> usize {
        let [a, b, c] = [block.wrapping_sub(1), block, block + 1].map(|i| self.blocks[i % PIECES][0] as usize);
        b - (b - a).min(c - b) / 4
    }

    /// Finds the cheapest way through a block if the ones behind it are done.
    pub(super) fn find(&mut self, bytes: &[u8], block: usize) {
        let [from, border] = [block - 1, block].map(|i| self.low(i));
        let to = 2 * self.blocks[block % PIECES][0] as usize - border;
        let (way, places) = (&mut self.way, [from, border, to]);
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if let Some(cpu) = crate::cpu::Avx2::get() {
            simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
            fn find(cpu: crate::cpu::Avx2, way: &mut Way, bytes: &[u8], places: [usize; 3], row: usize) {
                way.find(cpu, bytes, places, row);
            } }
            return find(cpu, cpu, way, bytes, places, block);
        }
        #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
        return way.find(crate::cpu::Neon::get(), bytes, places, block);
        #[allow(unreachable_code)]
        way.find(Loops, bytes, places, block);
    }

    /// Goes on along the way from a position up to where the next block begins, or until a piece is long enough. Counts the symbols
    /// and, in the last pass, lists the matches. Returns where that is, and how many matches there are.
    pub(super) fn walk(&mut self, bytes: &[u8], from: usize, row: usize, piece: usize) -> (usize, usize) {
        // The first passes would cut it at the wrong places, and the last ones are for better prices.
        let cut = if let 3..6 = self.left { self.cut } else { !0 };
        let (way, counts) = (&mut self.way, &mut self.counts[piece % PIECES]);
        if from == self.blocks[(piece - 1) % PIECES][0] as usize {
            counts.fill(0);
            counts[EOB] = 1;
        }
        let steps = &way.steps[row % 2];
        let (mut at, mut matches) = (from, 0);
        loop {
            let len = steps[at % SIZE] as usize;
            let Some(&byte) = bytes.get(at).filter(|_| len != 0 && at - from < cut) else { return (at, matches) };
            if len == 1 {
                counts[byte as usize] += 1;
            } else {
                let mut found = way.long[at % SIZE];
                if len <= SHORT {
                    // The nearest one that is long enough
                    let mut i = way.first[at % SIZE] as usize;
                    while (way.found[i % FOUND] as usize >> 20) < len {
                        no_unrolling();
                        i += 1;
                    }
                    found = way.found[i % FOUND];
                }
                counts[LENGTHS + slot(len) % 32] += 1;
                counts[OFFSETS + (found >> 15) as usize % 32] += 1;
                way.start[matches % LIST] = at as u32;
                way.end[matches % LIST] = (at + len) as u32;
                way.offset[matches % LIST] = found % WINDOW_SIZE as u32 + 1;
                matches += 1;
            }
            at += len;
        }
    }
}
