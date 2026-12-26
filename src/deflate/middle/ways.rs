//! The cheapest way through a block, when all matches of each position are known.
//!
//! The block is cut into 16 parts. All of them go from their ends to their beginnings side by side, so a row, that is the same
//! position in each part, takes a few SIMD instructions for each length. What comes behind a part isn't known, so each one begins
//! some rows behind its end: ways that end at different places soon meet.
use super::find::List;
use super::path::{TILE, Tile, turn};
use super::rows::Symbols;
use super::simd::*;
use super::*;

const WAYS: usize = LANES / 2;
type Numbers = [u16; WAYS];
/// So many rows behind its end, a part begins.
const BEHIND: usize = 3 * TILE;
/// Costs of so many rows behind a tile stay in reach.
const NEAR: usize = 35;
/// The most rows that there can be, and those behind them that long matches can reach
const MOST: usize = rows::REGION / WAYS + BEHIND + TILE;

/// Costs are in 1/128 bits, and always multiples of 1/8 bit: in the lowest 4 bits, there is room for a length.
const BIT: u32 = 128;
/// The least cost in reach after each tile. It can fall by that much until the next one.
const KEEP: u16 = 80 * BIT as u16;
/// No cost is lower than this one, so that too high prices always make too high costs.
const LEAST: u32 = 32;
/// Costs begin here, so that there is room for lower ones. In 32 bits, that's enough for all that are in front of a part's end.
const FIRST: u16 = 1 << 15;
const START: u32 = 1 << 20;
/// A price that is too high for everything
pub(crate) const NEVER: u8 = 255;

/// Of long matches, these lengths are tried, too: the last ones with the same symbol.
pub(crate) const LENGTHS: [usize; 4] = [22, 26, 30, 34];
/// What stands for all bytes that the match has
pub(crate) const LONGEST: u8 = 255;

zeroable! {
    pub(crate) struct Ways {
        /// The costs of a tile and of the rows behind it, compared to a number for each part that is in `moved`
        near: [Numbers; TILE + NEAR + 1],
        moved: [u32; WAYS],
        /// The costs of all rows
        far: [[u32; WAYS]; MOST + MAX_MATCH + 1],
        /// The lists of a tile for each part: symbols, and the prices of literals and of long matches' lengths
        symbols: List<u8>,
        others: List<u8>,
        /// The same for each row
        tiles: [Tile; TILE / 2],
        singles: Tile,
        /// Long matches that begin to be possible: what they cost without their length, or 0, what their offset costs, and their length
        new: [[Numbers; TILE]; 3],
        /// The same for those that are possible
        long: [Numbers; 3],
        /// The best steps
        steps: [Numbers; TILE],
        codes: List<u8>,
    }
}

/// What everything costs
pub(crate) struct Costs {
    /// Literals in 1/8 bits
    pub(crate) literals: [u8; 256],
    /// For each symbol of an offset and for the lengths of long matches, in quarters of a bit
    pub(crate) offsets: [u8; 32],
    pub(crate) lengths: [u8; 512],
    /// Short lengths, and those that are tried for long matches
    pub(crate) short: Numbers,
    pub(crate) some: [u16; 4],
    /// What a byte costs on average
    pub(crate) average: u32,
}

simd! {
    /// Finds the best steps of a tile, and gets the costs ready for the next one.
    #[inline(never)]
    fn one_tile(cpu, w: &mut Ways, costs: &Costs, any_long: bool) {
        let Ways { near, tiles, singles, new, long, steps, .. } = w;
        for tile in tiles.iter_mut() {
            for row in tile.iter_mut() {
                for part in 0..LANES / S::N {
                    let prices = cpu.look_up_32(&costs.offsets, cpu.row(row, part));
                    cpu.set_row(row, part, prices);
                }
            }
        }
        for part in 0..LANES / S::N {
            let [mut long_cost, mut long_offset, mut long_len] = [0, 1, 2].map(|i| cpu.row_16(&long[i], part));
            for i in (0..TILE).rev() {
                no_unrolling();
                let near: &mut [Numbers; NEAR + 1] = near[i..].first_chunk_mut().unwrap();
                let tile = &tiles[i / 2];
                // Where there is no match, a price is so high that the sum is as well. Then a literal is always the better step.
                let literal = cpu.shifted_16(cpu.wide(&singles[i], 0, part), 1);
                let (mut best, mut step) = (cpu.plus_16(literal, cpu.row_16(&near[1], part)), cpu.all_16(1));
                let mut better = |cost: S::V, len: S::V| {
                    let least = cpu.min_16(best, cost);
                    step = cpu.choose(cpu.equal_16(least, best), step, len);
                    best = least;
                };
                let mut least = cpu.all(255);
                for len in 0..16 {
                    let cost = cpu.plus_16(cpu.wide(&tile[len], i % 2, part), cpu.all_16(costs.short[len]));
                    least = cpu.min_16(least, cpu.plus_16(cost, cpu.row_16(&near[MIN_MATCH + len], part)));
                }
                // The lowest bits say which length it was.
                better(least, cpu.add_16(cpu.and(least, cpu.all_16(15)), cpu.all_16(MIN_MATCH as u16)));
                if any_long {
                    let next = [0, 1, 2].map(|k| cpu.row_16(&new[k][i], part));
                    let same = cpu.equal_16(next[0], cpu.all(0));
                    long_cost = cpu.choose(same, long_cost, next[0]);
                    long_offset = cpu.choose(same, long_offset, next[1]);
                    long_len = cpu.choose(same, cpu.add_16(long_len, cpu.all_16(1)), next[2]);
                    let price = cpu.wide(&singles[i], 1, part);
                    let never = cpu.equal_16(price, cpu.all_16(-32i16 as u16));
                    better(cpu.or(cpu.plus_16(long_cost, price), never), cpu.all_16(LONGEST as u16));
                    let offset = cpu.or(long_offset, never);
                    for (len, price) in LENGTHS.into_iter().zip(costs.some) {
                        // If the match isn't long enough, it's never this one.
                        let enough = cpu.all_16(len as u16);
                        let short = cpu.equal_16(cpu.min_16(long_len, enough), long_len);
                        let short = cpu.without(short, cpu.equal_16(long_len, enough));
                        let cost = cpu.plus_16(cpu.or(offset, short), cpu.all_16(price));
                        better(cpu.plus_16(cost, cpu.row_16(&near[len], part)), enough);
                    }
                }
                cpu.set_row_16(&mut steps[i], part, step);
                cpu.set_row_16(&mut near[0], part, cpu.and(best, cpu.all_16(!15)));
            }
            for (i, x) in [long_cost, long_offset, long_len].into_iter().enumerate() {
                cpu.set_row_16(&mut long[i], part, x);
            }
        }
    }
}

simd! {
    /// Moves the costs that stay in reach behind the next tile, and makes them lower.
    #[inline(never)]
    fn move_on(cpu, w: &mut Ways) {
        let mut by = [0; WAYS];
        for part in 0..LANES / S::N {
            let mut least = cpu.all(255);
            for row in &w.near[..NEAR] {
                least = cpu.min_16(least, cpu.row_16(row, part));
            }
            let less = cpu.minus_16(least, cpu.all_16(KEEP));
            cpu.set_row_16(&mut by, part, less);
            for i in (0..NEAR).rev() {
                no_unrolling();
                let row = cpu.minus_16(cpu.row_16(&w.near[i], part), less);
                cpu.set_row_16(&mut w.near[i + TILE], part, row);
            }
            let cost = cpu.minus_16(cpu.row_16(&w.long[0], part), less);
            cpu.set_row_16(&mut w.long[0], part, cost);
        }
        for (moved, by) in w.moved.iter_mut().zip(by) {
            *moved += by as u32;
        }
    }
}

/// What is known about the bytes of a region: the symbols for short lengths, the longest match of each position if it's a long one,
/// and one bit for each position where another long match begins to be possible, from its last one on
pub(crate) struct Known<'a> {
    pub(crate) bytes: &'a [u8],
    pub(crate) short: &'a [Symbols],
    pub(crate) long: &'a [u32],
    pub(crate) new: &'a [u64],
}

impl Ways {
    /// Finds the best step from each position of a block. It may lead to one behind the block.
    #[inline(never)]
    pub(crate) fn find(&mut self, cpu: Cpu, known: &Known, costs: &Costs, [from, to]: [usize; 2], steps: &mut [u16]) {
        // So many rows are in a part, and so many in all.
        let size = (to - from).div_ceil(WAYS * TILE) * TILE;
        let rows = size + BEHIND;
        // Nobody knows how it goes on behind the last rows. Bytes that a match already has are worth what they cost on average.
        for (i, row) in self.near[TILE..].iter_mut().enumerate() {
            *row = [FIRST.saturating_sub((i as u32 * costs.average) as u16) & !15; WAYS];
        }
        for (i, row) in self.far[rows..][..=MAX_MATCH].iter_mut().enumerate() {
            *row = [START - i as u32 * costs.average; WAYS];
        }
        self.moved = [START - FIRST as u32; WAYS];
        for tile in (0..rows / TILE).rev() {
            let first = tile * TILE;
            let mut any_long = false;
            for way in 0..WAYS {
                no_unrolling();
                any_long |= self.load(known, costs, from + way * size + first, first, way, first + TILE == rows);
            }
            for (i, tile) in self.tiles.iter_mut().enumerate() {
                no_unrolling();
                turn(cpu, tile, &self.symbols, 32 * i, 16 * TILE, 16);
            }
            turn(cpu, &mut self.singles, &self.others, 0, TILE, WAYS * TILE);
            one_tile(cpu, self, costs, any_long);
            for (row, near) in self.far[first..][..TILE].iter_mut().zip(&self.near) {
                for way in 0..WAYS {
                    row[way] = near[way] as u32 + self.moved[way];
                }
            }
            move_on(cpu, self);
            if any_long {
                self.new[0] = [[0; WAYS]; TILE];
            }
            if first < size {
                for (code, &step) in self.codes.iter_mut().zip(self.steps.as_flattened()) {
                    *code = step as u8;
                }
                turn(cpu, &mut self.singles, &self.codes, 0, WAYS, 0);
                for (way, row) in self.singles.iter().enumerate() {
                    no_unrolling();
                    let at = from + way * size + first;
                    for (to, &step) in steps[at..to.max(at)].iter_mut().zip(&row[..TILE]) {
                        *to = step as u16;
                    }
                }
            }
        }
    }

    /// Gets what a tile needs for one of the parts, which begins there. Returns whether there are long matches.
    #[inline(always)]
    fn load(&mut self, known: &Known, costs: &Costs, at: usize, row: usize, way: usize, is_first: bool) -> bool {
        let to = &mut self.symbols[way * 16 * TILE..][..16 * TILE];
        to.copy_from_slice(known.short[at..][..TILE].as_flattened());
        let long: &[u32; TILE] = known.long[at..].first_chunk().unwrap();
        let (literals, lengths) = self.others.split_at_mut(WAYS * TILE);
        let bytes = known.bytes.get(at..).unwrap_or_default();
        for i in 0..TILE {
            // Behind the end, everything is free.
            literals[way * TILE + i] = bytes.get(i).map_or(0, |&byte| costs.literals[byte as usize]);
            lengths[way * TILE + i] = costs.lengths[(long[i] >> 20) as usize % 512];
        }
        let new = known.new[at / 64] as u128 | (known.new[at / 64 + 1] as u128) << 64;
        // The first row doesn't know the matches that go on there.
        let mut new = (new >> (at % 64)) as u16 | ((is_first && long[TILE - 1] != 0) as u16) << (TILE - 1);
        while new != 0 {
            no_unrolling();
            let i = new.trailing_zeros() as usize % TILE;
            new &= new - 1;
            let (len, symbol) = (long[i] as usize >> 20, (long[i] >> 15) as usize % 32);
            let offset = costs.offsets[symbol] as u32 * (BIT / 4);
            let cost = (self.far[row + i + len][way] + offset).saturating_sub(self.moved[way]);
            // 0 stands for nothing new.
            let now = [cost.clamp(LEAST, 0xffff) as u16 & !15, offset as u16, len as u16];
            for (to, now) in self.new.iter_mut().zip(now) {
                to[i][way] = now;
            }
        }
        long.iter().any(|&long| long != 0)
    }
}
