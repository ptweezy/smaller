//! The cheapest way through a part of the input
use super::lanes::{Lanes, Loops};
use super::*;
use crate::deflate::counts::{extra_size, log, static_size};
use crate::deflate::middle::{Costs, Known, LONGEST, NEVER};
use crate::deflate::table::Table;
use crate::deflate::tokens::{LENGTHS, OFFSETS};

/// More positions than a region has, and the most matches that it can have: all that are longer than every nearer one, for each
/// position
pub(super) const SIZE: usize = REGION + 1;
pub(super) const FOUND: usize = 4 * SIZE;
const LIST: usize = SIZE / 2;

/// All lengths up to `SHORT` are tried, and up to `LONG` if a match has more. Of even longer ones, only the last ones with the
/// same symbol are.
const SHORT: usize = MIN_MATCH + 15;
const LONG: usize = SHORT + 16;
/// The symbol of an offset for lengths that no match has
const NONE: u8 = 31;
/// The last lengths of the symbols for more than [`LONG`]
const ENDS: [u16; 12] = [42, 50, 58, 66, 82, 98, 114, 130, 162, 194, 226, 257];

/// Costs are in 1/128 bits, but always multiples of 1/8 bit. In rows of 16, there is room for the place below that.
const BIT: u32 = 128;
/// The costs in rows are relative to one that is lower than all of them. When they get too high, this one is changed, so that the
/// last cost becomes `KEEP`. No position near by costs so much less: 300 bits.
const HIGH: u32 = 60_000;
const KEEP: u32 = 300 * BIT;

zeroable! {
    #[repr(C)]
    pub(super) struct Way {
        /// The price of each symbol with its extra bits
        pub(super) symbols: [u32; 512],
        /// For each length, its price without the offset, from 2^16 on the longest length with the symbol before, and from 2^25 on the
        /// number of its own symbol
        lens: [u32; 512],
        /// The matches of the last piece
        pub(super) start: [u32; LIST],
        pub(super) end: [u32; LIST],
        pub(super) offset: [u32; LIST],
        /// Where the matches of each position begin in the list of all
        pub(super) first: [u32; SIZE],
        pub(super) found: [u32; FOUND],
        /// For each position, the symbol of the offset of the nearest match with each length up to `SHORT`, and up to `LONG`. The
        /// second row is only there if the longest match has more bytes than the first one. That match follows, or 0.
        pub(super) short: [[u8; 16]; SIZE],
        pub(super) more: [[u8; 16]; SIZE],
        pub(super) long: [u32; SIZE],
        /// The cost of the cheapest way from there to the end. Near the border of two blocks, each of them has its own.
        costs: [[u32; SIZE]; 2],
        /// The first step of this way, which is as long as the match, 1 for a literal, or 0 where the next block begins
        steps: [[u16; SIZE]; 2],
    }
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
            let bits = (bits.min(15 * 256) + 16) / 32 * (BIT / 8) + extra * BIT;
            // The lowest bits of an entry say how long the codeword is, together with the extra bits.
            self.symbols[symbol] = if fixed { table[symbol] as u32 % 64 * BIT } else { bits };
        }
        let (mut last, mut before) = (0, 0);
        for len in MIN_MATCH..=MAX_MATCH {
            no_unrolling();
            let slot = length_slot(len - MIN_MATCH).0 % 32;
            if slot != last {
                (last, before) = (slot, len - 1);
            }
            self.lens[len] = (slot << 25 | before << 16) as u32 | self.symbols[LENGTHS + slot];
        }
    }

    /// Fills the rows for so many positions from the lists of their matches.
    #[inline(never)]
    pub(super) fn spread(&mut self, len: usize) {
        for at in 0..len {
            let [i, first] = [at + 1, at].map(|at| self.first[at % SIZE] as usize);
            // The nearest one of those that are long enough comes last.
            let longest = self.found[i.wrapping_sub(1) % FOUND];
            let row = |skipped: u32| {
                let mut row = u128::from_ne_bytes([NONE; 16]);
                let mut i = i;
                while i > first {
                    no_unrolling();
                    i -= 1;
                    let found = self.found[i % FOUND];
                    let len = (found >> 20).saturating_sub(skipped).min(16);
                    if len > 0 {
                        let (places, symbol) = (!0 >> (128 - 8 * len), (found >> 15) as u8 % 32);
                        row = row & !places | u128::from_ne_bytes([symbol; 16]) & places;
                    }
                }
                row.to_le_bytes()
            };
            self.short[at % SIZE] = row(MIN_MATCH as u32 - 1);
            let is_long = i > first && longest as usize >> 20 > SHORT;
            if is_long {
                self.more[at % SIZE] = row(SHORT as u32);
                if super::EXACT & 8 != 0 {
                    let symbol = (longest >> 15) as u8 % 32;
                    self.more[at % SIZE] = self.more[at % SIZE].map(|other| if other == NONE { NONE } else { symbol });
                }
            }
            self.long[at % SIZE] = if is_long { longest } else { 0 };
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

    /// Finds the cheapest way from each position of a block, from its last one to its first one. Another block goes on from `border`
    /// on at the earliest.
    #[inline(always)]
    fn find<L: Lanes>(&mut self, lanes: L, bytes: &[u8], [from, border, to]: [usize; 3], row: usize) {
        let Way { symbols, lens, short, more, long, costs, steps, .. } = self;
        let steps = &mut steps[row % 2];
        let [even, odd] = costs;
        let (costs, others) = if row.is_multiple_of(2) { (even, odd) } else { (odd, even) };
        // The place is in the lowest bits.
        let row = |len: usize| lanes.row(&core::array::from_fn(|i| lens[len + i] as u16 | i as u16));
        let (first, second) = (row(MIN_MATCH), row(SHORT + 1));
        // The offsets' prices are multiples of 1/4 bit.
        let offsets = |i: usize| if i < 30 { (symbols[OFFSETS + i] + BIT / 8) / (BIT / 4) } else { 255 };
        let offsets = lanes.table(&core::array::from_fn(|i| offsets(i) as u8));
        let ends = ENDS.map(|len| lens[len as usize]);
        let ends = &ends;

        let mut base = others[to % SIZE];
        (costs[to % SIZE], steps[to % SIZE]) = (base, 0);
        // The costs from one position behind the current one on, and then those from three behind it on. Behind the end, everything
        // is too expensive.
        let (mut next, mut near) = ([0, !0, !0], [lanes.row(&[!0; 16]); 2]);
        let mut at = to;
        while at > from {
            no_unrolling();
            at -= 1;
            let place = at % SIZE;
            near = lanes.push(near, next[2] as u16);
            let literal = next[0] + symbols[bytes.get(at).copied().unwrap_or(0) as usize];
            let least = lanes.least(near[0], first, &offsets, &short[place]);
            let mut best = if least < literal { (least, MIN_MATCH as u32 + least % 16) } else { (literal, 1) };
            if at >= border {
                let other = others[place].wrapping_sub(base);
                best = if other < best.0 { (other, 0) } else { best };
            }
            let long = long[place];
            if long != 0 {
                let least = lanes.least(near[1], second, &offsets, &more[place]);
                best = if least < best.0 { (least, SHORT as u32 + 1 + least % 16) } else { best };
                let price = symbols[OFFSETS + (long >> 15) as usize % 32].wrapping_sub(base);
                let mut len = (long as usize >> 20).min(to - at);
                if super::STEPS > 0 && len > LONG {
                    // These don't wait for each other.
                    let entry = lens[len % 512];
                    let cost = |len: usize, entry: u32| {
                        costs[(at + len) % SIZE].wrapping_add(entry % (1 << 16)).wrapping_add(price) << 9 | len as u32
                    };
                    let mut key = (best.0 << 9 | best.1).min(cost(len, entry));
                    let slot = entry as usize >> 25;
                    for (&len, &price) in ENDS[..slot.saturating_sub(16).min(12)].iter().zip(ends).rev().take(super::STEPS) {
                        no_unrolling();
                        key = key.min(cost(len as usize, price));
                    }
                    best = (key >> 9, key % 512);
                    len = 0;
                }
                while len > LONG {
                    no_unrolling();
                    let entry = lens[len % 512];
                    let cost = costs[(at + len) % SIZE].wrapping_add(entry % (1 << 16)).wrapping_add(price);
                    best = if cost < best.0 { (cost, len as u32) } else { best };
                    len = entry as usize >> 16 & 511;
                }
            }
            let cost = best.0 & !15;
            (costs[place], steps[place]) = (base.wrapping_add(cost), best.1 as u16);
            next = [cost, next[0], next[1]];
            // Costs behind the end have to stay too high.
            if cost > HIGH && at + LONG <= to {
                let less = cost - KEEP;
                (base, next) = (base.wrapping_add(less), next.map(|cost| cost.saturating_sub(less)));
                near = near.map(|row| lanes.lower(row, less as u16));
            }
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

    /// The same with look-ups and for 16 places at once
    pub(super) fn find_many(&mut self, cpu: Cpu, bytes: &[u8], block: usize) {
        let [from, [to, _, bits, _]] = [block - 1, block].map(|i| self.blocks[i % PIECES]);
        let (from, to) = (from[0] as usize, to as usize);
        let Way { symbols, lens, short, long, steps, .. } = &mut self.way;
        let quarters = |price: u32| ((price % (1 << 16) + BIT / 8) / (BIT / 4)) as u8;
        let average = bits as u64 * BIT as u64 / (to - from).max(1) as u64;
        let costs = Costs {
            literals: core::array::from_fn(|i| (symbols[i] / (BIT / 8)) as u8),
            offsets: core::array::from_fn(|i| if i < 30 { quarters(symbols[OFFSETS + i]) } else { NEVER }),
            lengths: core::array::from_fn(|i| if i > SHORT { quarters(lens[i]) } else { NEVER }),
            short: core::array::from_fn(|i| lens[MIN_MATCH + i] as u16 | i as u16),
            some: middle::LENGTHS.map(|len| lens[len] as u16),
            average: if bits == 0 { 3 * BIT } else { average.min(15 * BIT as u64) as u32 },
        };
        let known = Known { bytes, short: &*short, long: &*long, new: &self.rows.new };
        let steps = &mut steps[block % 2];
        self.ways.find(cpu, &known, &costs, [from, to], steps);
        // Another block goes on behind this one, wherever its last match ends. The one behind that has the same row. Behind the
        // region, there is nothing more.
        let next = self.blocks[(block + 1) % PIECES][0] as usize;
        steps[to..next.min(to + MAX_MATCH).max(to + 1)].fill(0);
        if block == self.count {
            for (i, step) in steps[to.saturating_sub(SHORT)..to].iter_mut().rev().enumerate() {
                *step = if *step as usize <= i + 1 {
                    *step
                } else if i + 1 < MIN_MATCH {
                    1
                } else {
                    i as u16 + 1
                };
            }
        }
    }

    /// Goes on along the way from a position up to where the next block begins, or until a piece is long enough. Counts the symbols
    /// and, in the last pass, lists the matches. Returns where that is, and how many matches there are.
    pub(super) fn walk(
        &mut self,
        input: &[u8],
        region: usize,
        from: usize,
        row: usize,
        piece: usize,
    ) -> (usize, usize) {
        let bytes = input.get(region..).unwrap_or_default();
        let cut = self.cut;
        let looks_up = self.looks_up != 0;
        let (way, rows, counts) = (&mut self.way, &self.rows, &mut self.counts[piece % PIECES]);
        if from == self.blocks[(piece - 1) % PIECES][0] as usize {
            counts.fill(0);
            counts[EOB] = 1;
        }
        let Way { lens, short, more, long, steps, first, found, start, end, offset, .. } = way;
        let steps = &steps[row % 2];
        let (mut at, mut matches) = (from, 0);
        loop {
            no_unrolling();
            let place = at % SIZE;
            let mut len = steps[place] as usize;
            let Some(&byte) = bytes.get(at).filter(|_| len != 0 && at - from < cut) else { return (at, matches) };
            let long = long[place];
            if len == LONGEST as usize {
                len = long as usize >> 20;
            }
            let mut used = short[place][len.wrapping_sub(MIN_MATCH) % 16] as u32;
            if len > SHORT {
                used = if len > LONG || looks_up { long >> 15 } else { more[place][(len - SHORT - 1) % 16] as u32 };
            }
            let used = used % 32;
            if self.left == 0 && len != 1 {
                let found = if long as usize >> 20 >= len && long >> 15 & 31 == used {
                    Some(long % WINDOW_SIZE as u32)
                } else if looks_up {
                    rows.offset(input, region + at, len, used).or_else(|| {
                        let [from, to] = [at, at + 1].map(|at| first[at % SIZE] as usize);
                        let mut list = found.get(from..to).unwrap_or_default().iter().filter(|_| super::EXACT != 0);
                        list.find(|&&found| found as usize >> 20 >= len && found >> 15 & 31 == used).map(|found| found % WINDOW_SIZE as u32)
                    })
                } else {
                    // The nearest match that is long enough has this symbol.
                    let [from, to] = [at, at + 1].map(|at| first[at % SIZE] as usize);
                    let mut list = found.get(from..to).unwrap_or_default().iter();
                    list.find(|&&found| found as usize >> 20 >= len).map(|found| found % WINDOW_SIZE as u32)
                };
                #[cfg(feature = "prof")]
                crate::internals::ALIVE[46].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                if let Some(found) = found {
                    start[matches % LIST] = at as u32;
                    end[matches % LIST] = (at + len) as u32;
                    offset[matches % LIST] = found + 1;
                    matches += 1;
                } else {
                    // This doesn't happen, but it would still be right.
                    #[cfg(feature = "prof")]
                    crate::internals::ALIVE[47].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                    len = 1;
                }
            }
            // No CPU can guess whether a literal or a match comes next. So both are the same here.
            let is_match = len != 1;
            let symbol = if is_match { LENGTHS + (lens[len % 512] >> 25) as usize % 32 } else { byte as usize };
            counts[symbol] += 1;
            counts[OFFSETS + used as usize] += is_match as u32;
            at += len;
        }
    }
}
