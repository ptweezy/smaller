//! Codewords whose lengths take fewer bits in the header
use super::*;
use crate::deflate::tokens::OFFSETS;

/// Costs are in 1/16 bits, and above so many others: whether the length in front of it is another one, and the length itself.
const BIT: u64 = 16;
const COST: u32 = 5;
const NEW: u64 = 16;
/// How often it looks for better codes
const TRIES: usize = 16;

/// Neither literals and lengths nor offsets have the last two symbols that their codes have room for.
const LENS: usize = SYMBOLS - 4;
fn symbol(i: usize) -> usize {
    if i < OFFSETS - 2 { i } else { i + 2 }
}

zeroable! {
    pub(super) struct Lens {
        /// The least that everything up to a symbol takes if it has a certain length, and then the least of those
        pub(super) rows: [[u64; 17]; 512],
    }
}

impl Lens {
    /// Finds the best lengths if a codeword takes `2 * price >> length` for its share of the code space, for literals and lengths
    /// and for offsets. They become counts that lead to them.
    fn find(&mut self, counts: &Counts, prices: [u64; 2], costs: &[u8; 512]) -> Counts {
        for i in 0..LENS {
            no_unrolling();
            let symbol = symbol(i);
            let least = self.rows[i][16] >> COST;
            let count = counts[symbol] as u64;
            let mut best = !0;
            for len in (0..16usize).rev() {
                no_unrolling();
                // Without a codeword, a symbol takes as much as with 64 bits.
                let bits = len.wrapping_sub(1) % 64;
                let takes = count * (bits as u64 + 1) * BIT + (prices[(symbol >= OFFSETS) as usize] >> bits);
                let same = (self.rows[i][len] >> COST) + if len == 0 { 3 } else { 12 };
                // Unused ones cost 8 bits.
                let new = least + ((costs[PRECODE + len] as u64).wrapping_sub(1) % 8 + 1) * BIT;
                let cost = (same << COST).min(new << COST | NEW) + (takes << COST | len as u64);
                self.rows[i + 1][len] = cost;
                best = best.min(cost);
            }
            self.rows[i + 1][16] = best;
        }
        let mut model = [0; SYMBOLS + 8];
        let mut last = self.rows[LENS][16];
        for i in (0..LENS).rev() {
            no_unrolling();
            let symbol = symbol(i);
            // Whatever the prices are, a symbol that is there gets a codeword.
            model[symbol] = (1 << 15 >> (last % 16) & 0x7fff).max((counts[symbol] != 0) as u32);
            last = self.rows[i][if last & NEW != 0 { 16 } else { last as usize % 16 }];
        }
        model
    }
}

impl Best {
    /// Sets the prices for a block. In the last two passes, it looks for better codes first.
    #[inline(never)]
    pub(super) fn improve(&mut self, stream: &mut Stream, bytes: &[u8], block: usize) {
        let [start, [end, piece, ..]] = [block - 1, block].map(|i| self.blocks[i % PIECES]);
        let mut counts = &self.counts[piece as usize % PIECES];
        let own = stream.size(counts, counts);
        let mut alone = [1; SYMBOLS + 8];
        if self.left == 3 {
            // If a block would be smaller with literals only, it starts again from there. Otherwise, where there is nothing but
            // random digits, for example, matches would stay common because literals are dear, and the other way round.
            for &byte in bytes.get(start[0] as usize..end as usize).unwrap_or_default() {
                no_unrolling();
                alone[byte as usize] += 1;
            }
            if stream.size(&alone, &alone) < own {
                counts = &alone;
            }
        }
        self.model = *counts;
        let (tries, mut least) = if self.left < 2 { (TRIES, !0) } else { (0, own) };
        let mut prices = sums(counts).map(|count| count as u64 * 12 * BIT);
        for _ in 0..tries {
            no_unrolling();
            // What the header takes depends on the codes, and they depend on that.
            let model = self.lens.find(counts, prices, stream.lens());
            for (price, used) in prices.iter_mut().zip(sums(&model)) {
                *price = *price * used as u64 >> 15;
            }
            let size = stream.size(counts, &model);
            if size < least {
                (least, self.model) = (size, model);
            }
        }
        self.way.set_prices(&stream.constants.table, counts, &self.model, least);
    }
}
