//! Huffman codes: how long each codeword is, and then the codewords
use super::simd::used;
use super::table::{Table, entry};
use super::tokens::ENTRIES;
use crate::common::*;
use core::hint::select_unpredictable as select;

/// More than the symbols that a code can have, and a power of two, so that indices can't be too large.
const ROOM: usize = 512;

zeroable! {
    /// A Huffman code
    pub(crate) struct Code {
        /// How many symbols have a codeword
        used: usize,
        /// These symbols, in order, plus 2^16 times the number of their run. The codewords of a run are equally long.
        symbols: [u32; ROOM],
        /// For each run, from number 1 on: how many symbols there are up to its end, plus 2^32 times the sum of their counts
        ends: [u64; ROOM],
        /// For each run, its class. Later the codewords.
        codes: [u16; ROOM],
        /// For each run, the length of its codewords, and the number of the first one of those among all that are as long,
        /// minus the number of the symbol
        lens: [u8; ROOM],
        places: [u16; ROOM],
        /// The lengths of all codewords, 0 for unused symbols
        all_lens: [u8; ROOM],
        /// How many codewords there are of each length
        pub(crate) sizes: [u16; 16],
        /// The sum of the counts
        pub(crate) total: u32,
    }
}

/// Numbers are put into classes: by the largest power of two in them, and by what they have beyond that, in so many
/// steps.
const STEPS: usize = 1 << STEP_BITS;
const STEP_BITS: u32 = 4;
const CLASSES: usize = 16 * STEPS;

impl Code {
    /// Makes a code with codewords of at most `limit` bits that is nearly always within 0.05% of the shortest one, but
    /// takes a fraction of the time, because it needs no tree and sorts nothing. Returns the size of all codewords
    /// together.
    ///
    /// A codeword of n bits takes 2^-n of the code space, and the best share for a symbol would be its share of the
    /// counts. So each gets the largest power of two that isn't larger than its count. What is left of the space then
    /// goes to the symbols that profit most from one bit less, for the space that this takes: those with the largest
    /// count per space, which is a number between 1 and 2.
    ///
    /// If `smooth` isn't 0, the header gets shorter, which matters more than the last bits of the codewords: neighbours
    /// whose counts differ so little that it may well be chance get codewords of the same length. Up to 3 unused symbols
    /// between used ones get a codeword, too, but only where `holes` has a bit for the last 5 bits of the symbol.
    #[inline(never)]
    pub(crate) fn make(&mut self, counts: &[[u32; 32]], limit: u32, holes: u32, smooth: u32) -> u64 {
        // A bit for each symbol that gets a codeword
        let mut symbols = [0u32; ROOM / 32];
        let mut around = 0u64;
        for (symbols, counts) in symbols.iter_mut().zip(counts) {
            *symbols = used(counts);
        }
        if smooth != 0 {
            for i in 0..counts.len() {
                // The 32 symbols are in the middle. Used ones are made 3 symbols wider, and then narrower again.
                let now = symbols[i % (ROOM / 32)];
                around = around >> 32 | (now as u64) << 3 | (symbols[(i + 1) % (ROOM / 32)] as u64) << 35;
                let wide = around | around << 1;
                let wide = wide | wide << 2;
                let narrow = wide & wide >> 1;
                symbols[i % (ROOM / 32)] = now | ((narrow & narrow >> 2) >> 3) as u32 & holes;
            }
        }
        let mut runs = self.find_runs(counts, &symbols, smooth);
        if self.used < 2 {
            // Some decoders reject a code with fewer symbols, so the first ones that aren't used get a codeword, too.
            let other = if self.used == 0 { 1 } else { (self.symbols[0] as u16).max(1) };
            (self.symbols[0], self.symbols[1]) = (1 << 16, 1 << 16 | other as u32);
            self.ends[1] = (self.total as u64) << 32 | 2;
            (self.used, runs) = (2, 1);
        }
        let (longest, shorter) = self.share_out(runs, limit);
        self.assign_lengths(counts, runs, longest, shorter)
    }

    /// Lists the symbols that have a bit, and cuts them into runs of neighbours that get equally long codewords. Returns
    /// the number of runs.
    #[inline(never)]
    fn find_runs(&mut self, counts: &[[u32; 32]], symbols: &[u32], smooth: u32) -> usize {
        let (mut n, mut runs, mut all) = (0, 0, 0u64);
        // The largest count of the run, how large one may be without being too far from the smallest one, and the symbol
        // that would be next
        let (mut most, mut high, mut next) = (0, 0, !0);
        for (k, (counts, &symbols)) in counts.iter().zip(symbols).enumerate() {
            let mut symbols = symbols;
            while symbols != 0 {
                let i = symbols.trailing_zeros() % 32;
                symbols &= symbols - 1;
                let count = counts[i as usize];
                let i = 32 * k as u32 + i;
                // For something that happens m times on average, sqrt(m) more or less is normal. This is about as far as
                // two counts of the same thing can be apart then.
                let near = count.wrapping_add(count.wrapping_add(24).wrapping_mul(smooth) >> 6);
                let (both, lower) = (most.max(count), high.min(near));
                let ends = (both > lower) | (i != next);
                most = select(ends, count, both);
                high = select(ends, near, lower);
                runs += ends as usize;
                next = i + 1;
                all = all.wrapping_add(1 + ((count as u64) << 32));
                self.symbols[n % ROOM] = (runs as u32) << 16 | i;
                n += 1;
                self.ends[runs % ROOM] = all;
            }
        }
        (self.used, self.total) = (n, (all >> 32) as u32);
        runs
    }

    /// The number of symbols in a run, and the sum of their counts
    #[inline(always)]
    fn run(&self, i: usize) -> (u32, u32) {
        let all = self.ends[i % ROOM].wrapping_sub(self.ends[(i - 1) % ROOM]);
        (all as u32, (all >> 32) as u32)
    }

    /// Puts all runs into classes, and shares out the code space among those. Returns the length of the longest codeword,
    /// which class 0 would get, and for each class by how many bits its codewords get shorter: this number times 512, plus
    /// how many of them get one bit shorter than that.
    #[inline(always)]
    fn share_out(&mut self, runs: usize, limit: u32) -> (u32, [u16; CLASSES]) {
        // Counts are divided by 2^shift, but get 1 at least, so that all together they need no more than the limit.
        let mut shift = 0;
        while (self.total >> shift) + self.used as u32 > 1 << limit {
            shift += 1;
        }
        let (scale, up) = (1.0 / (1 << shift) as f32, if shift == 0 { 0.0 } else { 0.5 });
        // How many symbols each class has, and for each step a bit for the powers of two that occur
        let (mut sizes, mut powers, mut space) = ([0u16; CLASSES], [0u32; STEPS], 0);
        for i in 1..runs + 1 {
            let (size, sum) = self.run(i);
            // The exponent of a float is the log2 that we need, and the highest bits of its mantissa are the rest.
            let mean = sum as i32 as f32 / size as i32 as f32 * scale + up;
            let float = (if mean > 1.0 { mean } else { 1.0 }).to_bits();
            let class = ((float >> (23 - STEP_BITS)) - (127 << STEP_BITS)) as usize % CLASSES;
            self.codes[i % ROOM] = class as u16;
            sizes[class] += size as u16;
            powers[class % STEPS] |= 1 << (class >> STEP_BITS);
            space += size << (class >> STEP_BITS);
        }

        // The space gets rounded up to a power of two. If there is something left when every class has had a turn, there
        // is another one for those that got what they wanted: the others need more than there is.
        let longest = 32 - (space - 1).leading_zeros();
        debug_assert!(longest <= limit);
        let (mut left, mut round) = ((1 << longest) - space, 0);
        let mut shorter = [0u16; CLASSES];
        while left != 0 {
            // The powers of two that fit in there
            let fit = |left: u32| !(!0 << (32 - (left >> round).leading_zeros()));
            let mut fits = fit(left);
            for step in (0..STEPS).rev() {
                let mut served = 0;
                while powers[step] & fits != 0 {
                    let power = 31 - (powers[step] & fits).leading_zeros();
                    powers[step] ^= 1 << power;
                    let class = ((power as usize) << STEP_BITS | step) % CLASSES;
                    let size = sizes[class] as u32;
                    let some = size.min(left >> (power + round));
                    left -= some << (power + round);
                    fits = fit(left);
                    shorter[class] += if some == size { 512 } else { some as u16 };
                    served |= ((some == size) as u32) << power;
                }
                powers[step] = served;
            }
            round += 1;
        }
        (longest, shorter)
    }

    /// Gives each run the length of its class. Returns the size of all codewords together.
    #[inline(always)]
    fn assign_lengths(&mut self, counts: &[[u32; 32]], runs: usize, longest: u32, mut shorter: [u16; CLASSES]) -> u64 {
        let (mut start, mut parts, mut bits) = (0, 0, 0);
        self.sizes = [0; 16];
        for i in 1..runs + 1 {
            let (size, sum) = self.run(i);
            let class = self.codes[i % ROOM] as usize % CLASSES;
            let len = longest - (class >> STEP_BITS) as u32 - shorter[class] as u32 / 512;
            bits += sum as u64 * len as u64;
            let some = (shorter[class] as u32 % 512).min(size);
            shorter[class] -= some as u16;
            if some != 0 {
                for symbol in &self.symbols[start as usize % ROOM..][..some as usize] {
                    bits -= counts.as_flattened()[*symbol as u16 as usize] as u64;
                }
                if some != size {
                    // The other symbols of the run get into one of their own.
                    for symbol in &mut self.symbols[(start + some) as usize % ROOM..self.used] {
                        *symbol += 1 << 16;
                    }
                }
            }
            for (size, len) in [(some, len.wrapping_sub(1)), (size - some, len)] {
                if size != 0 {
                    parts += 1;
                    let same = &mut self.sizes[len as usize % 16];
                    (self.lens[parts % ROOM], self.places[parts % ROOM]) = (len as u8, same.wrapping_sub(start as u16));
                    *same += size as u16;
                    start += size;
                }
            }
        }
        self.all_lens = [0; ROOM];
        for &symbol in &self.symbols[..self.used] {
            self.all_lens[symbol as usize % ROOM] = self.lens[(symbol >> 16) as usize % ROOM];
        }
        bits
    }

    /// Takes a code whose lengths are known. Those of unused symbols are 0.
    #[inline(never)]
    pub(crate) fn set_lengths(&mut self, lens: &[u8]) {
        let (mut n, mut run, mut last) = (0, 0, 0);
        self.sizes = [0; 16];
        for (i, &len) in lens.iter().enumerate() {
            let same = &mut self.sizes[len as usize % 16];
            if len != last {
                run += 1;
                last = len;
                (self.lens[run % ROOM], self.places[run % ROOM]) = (len, same.wrapping_sub(n as u16));
            }
            if len != 0 {
                self.symbols[n % ROOM] = (run << 16 | i) as u32;
                *same += 1;
                n += 1;
            }
        }
        self.used = n;
    }

    /// The lengths of all codewords, 0 for unused symbols
    pub(crate) fn lengths(&self) -> &[u8; ROOM] {
        &self.all_lens
    }
    pub(crate) fn last_symbol(&self) -> usize {
        self.symbols[(self.used - 1) % ROOM] as u16 as usize
    }
    pub(crate) fn used(&self) -> usize {
        self.used
    }

    /// Writes the entries of all used symbols to a table, from `first` on. `extra` has the extra bits of each symbol.
    #[inline(never)]
    pub(crate) fn write_entries(&mut self, table: &mut Table, first: usize, extra: &[u8]) {
        // Codewords of the same length are consecutive numbers.
        let (mut firsts, mut code) = ([0; 16], 0);
        for len in 1..core::hint::black_box(16) {
            code = (code + self.sizes[(len - 1) % 16]) << 1;
            firsts[len % 16] = code;
        }
        for (i, (code, symbol)) in self.codes.iter_mut().zip(&self.symbols[..self.used]).enumerate() {
            let run = (symbol >> 16) as usize % ROOM;
            *code = (self.places[run].wrapping_add(i as u16)).wrapping_add(firsts[self.lens[run] as usize % 16]);
        }
        // The first bit to send is the highest one of a codeword.
        for codes in self.codes[..self.used.next_multiple_of(8)].as_chunks_mut::<8>().0 {
            no_unrolling();
            for code in codes {
                *code = code.reverse_bits();
            }
        }
        for (&code, &symbol) in self.codes[..self.used].iter().zip(&self.symbols) {
            let (run, symbol) = ((symbol >> 16) as usize % ROOM, symbol as u16 as usize);
            if let Some(&extra) = extra.get(symbol) {
                table[(first + symbol) % ENTRIES] = entry((code as u64) << 48, self.lens[run] as u32, extra as u32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shortest possible code with codewords of at most `limit` bits (package-merge). `lens` gets 0 for unused symbols.
    fn optimal_lengths(counts: &[u32], limit: usize, lens: &mut [u8]) {
        // Sorted by count: count << 16 | symbol
        let (mut symbols, mut n) = ([0u64; NUM_LITLEN], 0);
        lens.fill(0);
        for (i, &c) in counts.iter().enumerate() {
            if c != 0 {
                symbols[n] = (c as u64) << 16 | i as u64;
                n += 1;
            }
        }
        if n < 2 {
            let used = symbols[0] as u16 as usize; // 0 if there is none
            lens[used] = 1;
            lens[(used == 0) as usize] = 1;
            return;
        }
        symbols[..n].sort_unstable();

        // The list of each length has the symbols and pairs of things from the list before, sorted by count.
        // All that has to be remembered is which are symbols.
        let mut is_symbol = [[false; 2 * NUM_LITLEN]; MAX_CODELEN];
        let (mut list, mut size) = ([0u64; 2 * NUM_LITLEN], 0);
        for flags in is_symbol[..limit].iter_mut().rev() {
            let mut next = [0u64; 2 * NUM_LITLEN];
            let (mut s, mut p, mut k) = (0, 0, 0);
            while s < n || p + 1 < size {
                let pair = if p + 1 < size { list[p] + list[p + 1] } else { u64::MAX };
                if s < n && symbols[s] >> 16 <= pair {
                    (next[k], flags[k]) = (symbols[s] >> 16, true);
                    s += 1;
                } else {
                    next[k] = pair;
                    p += 2;
                }
                k += 1;
            }
            (list, size) = (next, k);
        }
        // Each time that a symbol is among the chosen things of a list, its codeword gets one bit longer.
        let mut take = 2 * n - 2;
        for flags in &is_symbol[..limit] {
            let chosen = flags[..take].iter().filter(|&&s| s).count();
            for s in &symbols[..chosen] {
                lens[*s as u16 as usize] += 1;
            }
            take = 2 * (take - chosen);
        }
    }

    fn cost(counts: &[u32], lens: &[u8]) -> u64 {
        counts.iter().zip(lens).map(|(&c, &l)| c as u64 * l as u64).sum()
    }
    /// How much of the code space is used, in units of 2^-15
    fn space(lens: &[u8]) -> u32 {
        lens.iter().filter(|&&l| l != 0).map(|&l| 1 << (15 - l)).sum()
    }

    /// The lengths and the codewords of a good code, and its size
    fn good(counts: &[u32; 288], limit: u32) -> ([u8; 288], [u64; 288], u64) {
        let mut code = crate::mem::zeroed::<Code>().unwrap();
        let bits = code.make(counts.as_chunks().0, limit, 0, 0);
        let (mut lens, mut table) = ([0; 288], [0; 2048]);
        lens.copy_from_slice(&code.lengths()[..288]);
        for len in 1..16 {
            assert_eq!(code.sizes[len] as usize, lens.iter().filter(|&&l| l as usize == len).count());
        }
        code.write_entries(&mut table, 7, &[3; 288]);
        let words = core::array::from_fn(|i| {
            assert_eq!(table[7 + i] & 63, if lens[i] == 0 { 0 } else { lens[i] as u64 + 3 });
            (table[7 + i] & !63) << 3
        });
        (lens, words, bits)
    }

    #[test]
    fn small_codes() {
        let mut lens = [9; 4];
        for (counts, want) in [([0; 4], [1, 1, 0, 0]), ([7, 0, 0, 0], [1, 1, 0, 0]), ([0, 0, 1, 0], [1, 0, 1, 0])] {
            optimal_lengths(&counts, 7, &mut lens);
            assert_eq!(lens, want);
            let mut all = [0; 288];
            all[..4].copy_from_slice(&counts);
            assert_eq!(good(&all, 7).0[..4], want);
        }
        optimal_lengths(&[1, 1, 2, 4], 3, &mut lens);
        assert_eq!(lens, [3, 3, 2, 1]);
        optimal_lengths(&[1, 1, 2, 4], 2, &mut lens);
        assert_eq!(lens, [2, 2, 2, 2]);
        let mut all = [0; 288];
        all[..4].copy_from_slice(&[2, 4, 1, 1]);
        let (lens, words, bits) = good(&all, 3);
        assert_eq!((&lens[..4], bits), (&[2, 1, 3, 3][..], 14));
        assert_eq!(words[..4], [0b01 << 62, 0, 0b011 << 61, 0b111 << 61]);
    }

    /// The good code is complete and hardly longer than the best one, whatever the counts are like.
    #[test]
    fn good_codes() {
        let (mut seed, mut all, mut best) = (1u64, 0, 0);
        let mut next = |n: u64| {
            seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
            (seed >> 40) % n
        };
        for round in 0..if cfg!(miri) { 14 } else { 3000 } {
            let mut counts = [0u32; 288];
            let (used, bits) = (next(289) as usize, next(22) + 1);
            let steep = next(4);
            for _ in 0..used {
                let c = &mut counts[next(288) as usize];
                *c = (0..steep).fold(next(1 << bits) + 1, |c, _| next(c + 1) + 1) as u32;
            }
            let limit = 9 + round % 7;
            let (mut lens, words, bits) = good(&counts, limit);
            assert!(space(&lens) == 1 << 15 && lens.iter().all(|&l| l as u32 <= limit), "round {round}");
            assert!(counts.iter().zip(&lens).all(|(&c, &l)| c == 0 || l != 0), "round {round}");
            let good = cost(&counts, &lens);
            assert_eq!(good, bits);
            // The codewords are what the standard asks for: sorted by length, then by symbol, they are consecutive.
            let mut next = 0;
            for len in 1..=15 {
                next <<= 1;
                for i in (0..288).filter(|&i| lens[i] == len) {
                    assert_eq!(words[i], (next as u64).reverse_bits());
                    next += 1;
                }
            }
            optimal_lengths(&counts, limit as usize, &mut lens);
            assert!(good >= cost(&counts, &lens));
            all += good;
            best += cost(&counts, &lens);
        }
        assert!(all as f64 / (best as f64) < 1.002, "{all} instead of {best} bits");
    }

    /// Fibonacci numbers as counts make the longest codewords.
    #[test]
    fn limits() {
        let (mut counts, mut lens) = ([1u32; 40], [0; 40]);
        for i in 2..40 {
            counts[i] = counts[i - 1] + counts[i - 2];
        }
        let mut before = 0;
        for limit in (6..=15).rev() {
            let mut all = [0; 288];
            all[..40].copy_from_slice(&counts);
            let lens_ = good(&all, limit as u32).0;
            assert!(space(&lens_) == 1 << 15 && lens_.iter().all(|&l| l as usize <= limit));
            optimal_lengths(&counts, limit, &mut lens);
            assert!(space(&lens) == 1 << 15 && lens.iter().all(|&l| l as usize <= limit));
            assert!(cost(&counts, &lens) >= before);
            before = cost(&counts, &lens);
        }
    }
}
