//! What literals and matches cost, in bits
//!
//! The path wants to know how much better than the average each way is. So a step of n bytes is worth n times the average
//! cost of a byte, less its own cost. Most of that is known in advance: only what a literal and an offset cost depends on
//! the position.
use super::find::*;
use super::simd::*;
use super::*;

/// Stands for 0 where numbers can be negative
pub(super) const NOTHING: u8 = 16;

zeroable! {
    pub(super) struct Prices {
        /// The price of each literal, which is less than 16
        literal: [u8; 256],
        /// The loss of a literal without its price, compared to the best step
        no_literal: u8,
        /// The loss of each length from 3 to [`LONG`], which stands for all that are longer, without its offset
        pub(super) length: [u8; LONG + 1],
        /// What one byte more in front of a match is worth, for each length - 1 with it, plus [`NOTHING`]. The first one is for
        /// those that are too large for this list.
        pub(super) more: [u8; 16],
        /// The price of each offset symbol with its extra bits
        pub(super) offset: [u8; 32],
        /// The gain of the best step
        pub(super) best: u8,
        /// What a byte costs on average, but not more than 4 bits: then gains can't get too large for their type.
        pub(super) average: u8,
        /// How much more it is
        pub(super) above: u8,
        /// What a literal costs on average, in 16ths of a bit
        pub(super) literals: u32,
    }
}

impl Prices {
    /// What everything has cost lately
    #[inline(never)]
    pub(super) fn update(&mut self, stream: &Stream, real: bool) {
        let (lens, average, literals) = stream.lengths();
        self.set(&lens, average.min(100) as i32, real);
        self.literals = literals;
    }

    /// Before anything is known: typical lengths of codewords. Those of literals depend on how many different bytes there are.
    /// How often each one comes would be misleading, because matches take away what is common.
    #[inline(never)]
    pub(super) fn guess(&mut self, stream: &mut Stream) {
        let used = stream.sample();
        self.update(stream, false);
        // That's what they take without matches. With them, it becomes a bit more.
        self.literals += 12;
        // The logarithm, rounded, but at least 1
        let literal = (used * used | 2).ilog2().div_ceil(2) as u8;
        let mut lens = Lengths { litlen: [0; NUM_LITLEN], offset: [0; NUM_OFFSET] };
        lens.litlen[..EOB].fill(literal);
        self.set(&lens, 4, false);
    }

    #[inline(never)]
    pub(super) fn set(&mut self, lens: &Lengths, average: i32, real: bool) {
        // Symbols that weren't used get typical prices, and lengths that were rare, too. If they were expensive, they would never be
        // used again. `real` prices are for the same bytes once more, so there each of them would really be expensive.
        let bits = |len: u8, typical| {
            if len > 0 {
                len as i32
            } else if real {
                13
            } else {
                typical
            }
        };
        // From 11 bytes on, two lengths share a symbol and need one more bit.
        let price = |len: usize| {
            let (slot, extra) = if len > 10 { (len / 2 + len % 2 + 2, 1) } else { (len - MIN_MATCH, 0) };
            bits(lens.litlen[EOB + 1 + slot % 16], 7).min(if real { 15 } else { 7 }) + extra
        };
        let each = average.min(4);
        // Nothing is better than the longest one, unless a byte costs next to nothing. Then this is good enough.
        let best = (LONG as i32 * each - price(LONG)).max(each);
        let loss = |gain: i32| (best - gain).max(0) as u8;
        for len in (MIN_MATCH..=LONG).rev() {
            no_unrolling();
            self.length[len] = loss(len as i32 * each - price(len));
            // The next one is known already.
            self.more[len % 16] = (self.length[len] + NOTHING).saturating_sub(self.length[(len + 1).min(LONG)]);
        }
        // That's for all that are longer.
        self.more[0] = NOTHING + each as u8;
        for (to, &len) in self.literal.iter_mut().zip(&lens.litlen) {
            no_unrolling();
            // Gains must not fall too fast for their type.
            *to = bits(len, 7).min(each + 10) as u8;
        }
        for (i, (to, &len)) in self.offset.iter_mut().zip(&lens.offset).enumerate() {
            no_unrolling();
            *to = (bits(len, 5) + offset_extra(i) as i32) as u8;
        }
        (self.no_literal, self.best, self.average) = (loss(each), best as u8, each as u8);
        self.above = (average - each).min(4) as u8;
    }

    /// The price of an offset, which is given minus 1
    #[inline(always)]
    pub(super) fn offset(&self, offset: u16) -> u8 {
        self.offset[offset_symbol(offset as u32 % WINDOW_SIZE as u32) % 32]
    }
}

/// What there is to know about a match in a byte: the price of its offset in the lowest 5 bits, and its length in the others.
/// This is what matches of so many bytes have at least, as a number with a sign.
pub(super) const fn with_len(len: u8) -> u8 {
    ((len - 2) << 5).wrapping_sub(128)
}
/// The bits for the price
pub(super) const PRICE: u8 = 31;
const _: () = assert!(15 + 13 <= PRICE);

zeroable! {
    /// What there is at each position of a chunk, one segment after the other
    pub(super) struct Priced {
        /// The loss of the literal, compared to the best step
        pub(super) literal: List<u8>,
        /// The match: see [`with_len`]
        pub(super) matches: List<u8>,
    }
}

simd! {
    /// The loss of each literal of a chunk, compared to the best step
    pub(super) fn literals(cpu, to: &mut List<u8>, found: &Found, prices: &Prices, chunk: &Chunk) {
        let end = chunk.end();
        let bytes = &found.window[FRONT + chunk.position % WINDOW..][..end];
        cpu.look_up(&prices.literal, bytes, prices.no_literal, &mut to[..end]);
        // What is behind the end is neither good nor bad.
        to[chunk.size..end + MORE].fill(prices.best);
    }
}

simd! {
    /// What the match at each position costs
    pub(super) fn matches(cpu, priced: &mut Priced, found: &Found, prices: &Prices, chunk: &Chunk) {
        let end = chunk.end();
        let (two, sign) = (cpu.all(2), cpu.all(128));
        for at in (0..end).step_by(S::N) {
            let len = cpu.times_32(cpu.minus(cpu.load(&found.len, at), two));
            let price = cpu.look_up_32(&prices.offset, cpu.symbols(cpu.load_16(&found.offset, at)));
            cpu.store(&mut priced.matches, at, cpu.add(cpu.or(price, len), sign));
        }
    }
}
