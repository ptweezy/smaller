//! Huffman codes: how long each codeword is, and then the codewords
use super::simd::{VECTORS, used};
use crate::common::*;
use core::hint::select_unpredictable;

/// More than the symbols that a code can have, and a power of two, so that indices can't be too large
const ROOM: usize = 512;

/// Neighbours whose codewords have the same length: the first symbol, the one after the last, and the length
pub(crate) type Part = [u32; 4];

zeroable! {
    /// A Huffman code
    pub(crate) struct Code {
        /// What comes out, from number 1 on
        parts: [Part; ROOM],
        part_count: usize,
    }
}

/// The first symbol of a run, the one after the last, the sum of its counts, its class, the run before it in the same list, and
/// how many of its symbols get one bit less than the others
type Run = [u32; 8];
/// What is only needed while a code is made: neighbours that are handled together, from number 1 on
pub(crate) type Runs = [Run; ROOM];

/// Shares are put into classes: 16 steps for each power of two.
const STEPS: usize = 16;
/// What [`log`] returns for 1
const ONE: u32 = 127 * STEPS as u32;

/// 16 times the binary logarithm of a number below 2^24, with straight lines between the powers of two, rounded down. For 0, the
/// result is less than [`ONE`], or the same.
#[inline(always)]
fn log(x: u32) -> u32 {
    if VECTORS { log_float(x) } else { log_int(x) }
}
/// The highest bits of a float are just that. This is for CPUs that have them.
#[inline(always)]
fn log_float(x: u32) -> u32 {
    (x as i32 as f32).to_bits() >> 19
}
#[inline(always)]
fn log_int(x: u32) -> u32 {
    let x = x.max(1);
    let zeros = x.leading_zeros();
    ONE + 16 * (31 - zeros) + (x << zeros >> 27) - 16
}

/// Adds the unused symbols between used ones, if there are no more than 3 in a row. The other two are the 32 symbols before and
/// after these.
#[inline(always)]
fn fill_holes(before: u32, used: u32, after: u32) -> u32 {
    // Everything is made 3 symbols wider and then narrower again.
    let around = (before >> 29) as u64 | (used as u64) << 3 | (after as u64) << 35;
    let wide = around | around << 1;
    let wide = wide | wide << 2;
    let narrow = wide & wide >> 1;
    ((narrow & narrow >> 2) >> 3) as u32
}

impl Code {
    /// Makes a code with codewords of at most `limit` bits, and returns the size of all of them together. There is a count for each
    /// symbol from `first` on, and their number is a multiple of 32.
    ///
    /// It isn't quite the shortest code, but takes a fraction of the time, because it needs no tree and sorts nothing.
    /// For 32 files of all kinds, all codewords together are 0.03% longer than with the shortest codes, whether the blocks
    /// have 1 KB or 64. For one block in four, it's more than 0.05%, and for one in ten more than 0.1%. If only a few
    /// symbols matter, bad luck can cost far more: a sixth for the counts 1088, 2175, 512, 256, 1 and 256.
    ///
    /// A codeword of n bits takes 2^-n of the code space, and the best share for a symbol would be its share of the
    /// counts. So each gets the largest power of two that isn't larger than its count. What is left of the space then
    /// goes to the symbols that profit most from one bit less, for the space that this takes: those with the largest
    /// count per space, which is a number between 1 and 2.
    ///
    /// If it's `smooth`, the header gets shorter, which matters more than the last bits of the codewords: neighbours whose
    /// counts differ so little that it may well be chance get codewords of the same length. Up to 3 unused symbols between
    /// used ones get a codeword, too.
    #[inline(never)]
    pub(crate) fn make(&mut self, found: &mut Runs, counts: &[u32], [first, limit]: [u32; 2], smooth: bool) -> u64 {
        let (used, runs, total) = Self::find_runs(found, counts, smooth);
        // All shares together must not get larger than 1. The least one is what a codeword of `limit` bits takes.
        let (mut shift, mut least) = (0u32, if smooth { used } else { 0 });
        while (total.saturating_sub(1) >> shift) + 1 + least > 1 << limit {
            (shift, least) = (shift + 1, used);
        }

        // The last run of each list, and the space that each step takes. There is a list for each step, and in front of them one
        // for runs that get more than their share anyway, such as unused symbols.
        let (mut latest, mut needs, mut all, mut sum_before) = ([0; 2 * STEPS], [0; STEPS], 0, 0);
        for (i, [start, end, sum, class, before, shorter, ..]) in found[1..][..runs % ROOM].iter_mut().enumerate() {
            no_unrolling();
            let n = *end - *start;
            // It was the sum of all counts up to here.
            (sum_before, *sum) = (*sum, *sum - sum_before);
            // 16 times the mean
            let mean = (16 * *sum >> shift) / n;
            *class = log(mean).saturating_sub(ONE + 4 * STEPS as u32);
            let step = *class as usize % STEPS;
            let space = n << (*class >> 4);
            needs[step] += space;
            all += space;
            let list = &mut latest[step + (mean >= 16) as usize];
            (*before, *shorter) = (*list as u32, 0);
            *list = i as u16 + 1;
        }

        // The space gets rounded up to a power of two. What is left is less than what one bit less for all would take.
        let longest = 32 - (all - 1).leading_zeros();
        let (mut left, mut step) = ((1 << longest) - all, STEPS - 1);
        while needs[step % STEPS] <= left {
            left -= needs[step % STEPS];
            step -= 1;
        }
        // The rest goes to one run after the other, as far as it fits.
        let mut list = step + 1;
        while left != 0 {
            let mut next = latest[list % (2 * STEPS)] as u32;
            while next != 0 && left != 0 {
                let [start, end, _, class, before, shorter, ..] = &mut found[next as usize % ROOM];
                next = *before;
                let share = *class >> 4 & 31;
                let some = (*end - *start - *shorter).min(left >> share);
                left -= some << share;
                *shorter += some;
                if *shorter == *end - *start {
                    (*class, *shorter) = (*class + STEPS as u32, 0);
                }
            }
            if list == 0 {
                // From now on, one bit less takes twice the space, also for the steps above.
                for [_, _, _, class, ..] in &mut found[1..][..runs % ROOM] {
                    no_unrolling();
                    *class += if *class as usize % STEPS > step { STEPS as u32 } else { 0 };
                }
                (step, list) = (STEPS - 1, STEPS + 1);
            }
            list -= 1;
        }
        debug_assert!(longest <= limit);
        self.put_parts(&found[1..][..runs % ROOM], counts, first, longest, step as u32)
    }

    /// Finds the neighbours that get codewords of the same length. Returns how many symbols get one, how many runs there are, and
    /// the sum of all counts.
    ///
    /// If something is counted m times, it could just as well have been sqrt(m) more or less. This is about as far as two counts
    /// of the same thing can be apart then.
    #[inline(always)]
    fn find_runs(found: &mut Runs, counts: &[u32], smooth: bool) -> (u32, usize, u32) {
        let groups = counts.as_chunks::<32>().0;
        // Those before the first group and after the last one are empty.
        let mut masks = [0; 16];
        for (mask, group) in masks[1..].iter_mut().zip(groups) {
            *mask = used(group);
        }
        // Some decoders reject a code with fewer than two symbols, so a neighbour gets a codeword, too, or the first two symbols.
        // Only codes for offsets need that.
        let only = masks[1];
        if groups.len() == 1 && only & only.wrapping_sub(1) == 0 {
            masks[1] = only | if only < 2 { 3 } else { only >> 1 };
        }
        // Numbers in the place of `smooth`, so that the compiler doesn't write down the loop for each value of it
        let (holes, more) = if smooth { (!0, 24) } else { (0, -1i64 << 30) };
        // The number of symbols is in the upper half of that of the runs, because there are few registers.
        let (mut runs, mut total) = (0, 0);
        // The latest run: where it starts and ends, and its least and its largest count
        let (mut start, mut end, mut low, mut high) = (0, 1 << 30, 0, 0);
        for (i, group) in groups.iter().enumerate() {
            let [before, now, after] = [i, i + 1, i + 2].map(|i| masks[i % 16]);
            let mut rest = now | fill_holes(before, now, after) & holes;
            while rest != 0 {
                let k = rest.trailing_zeros();
                rest &= rest - 1;
                let (symbol, count) = (32 * i as u32 + k, group[k as usize % 32]);
                // Counts belong together if 4 times the largest one is at most 5 times the least one plus 24.
                (low, high) = (low.min(count), high.max(count));
                let gap = ((symbol ^ end) as i64) << 32;
                let new = gap + 4 * high as i64 > 5 * low as i64 + more;
                low = select_unpredictable(new, count, low);
                high = select_unpredictable(new, count, high);
                start = select_unpredictable(new, symbol, start);
                end = symbol + 1;
                runs += new as usize + (1 << 16);
                let run = &mut found[runs % ROOM];
                total += count;
                (run[0], run[1], run[2]) = (start, end, total);
            }
        }
        ((runs >> 16) as u32, runs % (1 << 16), total)
    }

    /// Turns the runs into parts, now that everything is known. Returns the size of all codewords together.
    #[inline(always)]
    fn put_parts(&mut self, runs: &[Run], counts: &[u32], first: u32, longest: u32, step: u32) -> u64 {
        let (mut part, mut bits) = (0, 0);
        let [mut start, mut end, mut before] = [0; 3];
        for &[mut from, last, sum, class, _, shorter, ..] in runs {
            let mut len = longest - class / 16 - (class % 16 > step) as u32;
            bits += sum * len;
            let mut to = last;
            if unlikely(shorter != 0) {
                (to, len) = (from + shorter, len - 1);
                for count in counts.get(from as usize..to as usize).unwrap_or(&[]) {
                    no_unrolling();
                    bits -= count;
                }
            }
            loop {
                // Neighbours of the same length become one part.
                let same = (from == end) & (len == before);
                part += !same as usize;
                start = select_unpredictable(same, start, from);
                let part = &mut self.parts[part % ROOM];
                (part[0], part[1], part[2]) = (first + start, first + to, len);
                (end, before) = (to, len);
                if likely(end == last) {
                    break;
                }
                (from, to, len) = (end, last, len + 1);
            }
        }
        self.part_count = part;
        bits as u64
    }

    /// Takes a code whose lengths are known.
    #[cfg(test)]
    pub(crate) fn set(&mut self, parts: &[Part]) {
        self.parts[1..][..parts.len()].copy_from_slice(parts);
        self.part_count = parts.len();
    }

    /// The lengths of all codewords. All other symbols are unused.
    pub(crate) fn parts(&self) -> &[Part] {
        &self.parts[1..][..self.part_count % ROOM]
    }

    /// The length of each codeword from this symbol on, and 0 for unused symbols
    #[inline(never)]
    #[allow(dead_code)] // for the high levels
    pub(crate) fn lengths(&self, first: usize, lens: &mut [u8]) {
        lens.fill(0);
        for &[start, end, len, _] in self.parts() {
            lens[start as usize - first..end as usize - first].fill(len as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{tables::EXTRA, tokens::LENGTHS};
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
            let used = (symbols[0] as u16 as usize).max(1); // 1 if there is none
            lens[used - 1..=used].fill(1);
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

    /// Makes a code and checks what is true for all of them. Returns its lengths and its size.
    fn make(code: &mut Code, counts: &[u32], limit: u32, smooth: bool) -> ([u8; 288], u64) {
        let (mut lens, mut last) = ([0; 288], [0; 4]);
        // What is left there from other codes doesn't matter.
        let bits = code.make(&mut [[0x5555_5555; 8]; ROOM], counts, [0, limit], smooth);
        for &part in code.parts() {
            let [start, end, len, _] = part;
            // Neighbours of the same length are one part. Only if there is no other length, they can also be two.
            assert!(last[1] < start || last[1] == start && last[2] != len || len == 1, "{last:?} {part:?}");
            lens[start as usize..end as usize].fill(len as u8);
            last = part;
        }
        assert!(space(&lens) == 1 << 15 && lens.iter().all(|&l| l as u32 <= limit), "limit {limit}, {lens:?}");
        assert!(counts.iter().zip(&lens).all(|(&c, &l)| c == 0 || l != 0));
        assert_eq!(cost(counts, &lens), bits);
        (lens, bits)
    }

    /// The lengths and the codewords of a good code, and its size
    fn good(counts: &[u32], limit: u32) -> ([u8; 288], [u64; 288], u64) {
        let mut code = crate::mem::zeroed::<Code>().unwrap();
        let (lens, bits) = make(&mut code, counts, limit, false);
        let (mut words, mut table) = ([0; 288], [0; 2048]);
        super::super::table::write_entries(&mut table, code.parts());
        for i in (0..288).filter(|&i| lens[i] != 0) {
            let extra = if i < LENGTHS { 0 } else { EXTRA[i - LENGTHS] as u64 };
            assert_eq!(table[i] & 63, lens[i] as u64 + extra);
            words[i] = (table[i] & !63) << extra;
        }
        (lens, words, bits)
    }

    /// Both ways to calculate logarithms have the same results.
    #[test]
    fn logarithms() {
        for x in (0..1 << 20).step_by(if cfg!(miri) { 12345 } else { 1 }) {
            assert_eq!(log_float(x).max(ONE), log_int(x));
        }
        assert!(log_int(1) == ONE && log_int(3) == ONE + 24 && log_int(256) == ONE + 8 * 16);
    }

    #[test]
    fn small_codes() {
        let mut lens = [9; 4];
        for (counts, want) in [([0; 4], [1, 1, 0, 0]), ([7, 0, 0, 0], [1, 1, 0, 0]), ([0, 0, 1, 0], [0, 1, 1, 0])] {
            optimal_lengths(&counts, 7, &mut lens);
            assert_eq!(lens, want);
            let mut all = [0; 32];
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

    /// The good code is complete, and on average it's hardly longer than the best one.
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
            // Each block has at least two symbols: the end, and something in front of it.
            (counts[round as usize % 256], counts[256]) = (1, 1);
            let limit = 9 + round % 7;
            let (mut lens, words, good) = good(&counts, limit);
            // The codewords are what the standard asks for: sorted by length, then by symbol, they are consecutive.
            let mut next = 0;
            for len in 1..=15 {
                next <<= 1;
                for i in (0..288).filter(|&i| lens[i] == len) {
                    assert_eq!(words[i], (next as u64).reverse_bits());
                    next += 1;
                }
            }
            // Single ones can be up to 5% longer, but all together are not.
            optimal_lengths(&counts, limit as usize, &mut lens);
            let shortest = cost(&counts, &lens);
            assert!(
                (shortest..=shortest + shortest / 10).contains(&good),
                "round {round}: {good}, not {shortest} bits"
            );
            all += good;
            best += shortest;
        }
        assert!(cfg!(miri) || all as f64 / (best as f64) < 1.002, "{all} instead of {best} bits");
    }

    /// Powers of two take all of the code space, so if others that come only once are to get a codeword, too, something has
    /// to get a longer one. If it's the symbol with the largest count, all codewords together are up to a sixth longer than
    /// with the best code.
    #[test]
    fn full_space() {
        let (mut code, mut lens) = (crate::mem::zeroed::<Code>().unwrap(), [0; 288]);
        for case in (0..4 * 6 * 4).step_by(if cfg!(miri) { 19 } else { 1 }) {
            let (limit, rare) = ([7, 9, 12, 15][case % 4], [0, 1, 2, 5, 18, 100][case / 4 % 6]);
            let (shift, step) = [(0, 1), (0, 2), (1, 4), (4, 1)][case / 24];
            let mut counts = [0; 288];
            (0..limit).for_each(|i| counts[step * i] = 1 << (limit - 1 - i + shift));
            counts[180..][..rare].fill(1);
            for smooth in [false, false, true, true] {
                // Once from the largest count to the smallest one, and once the other way
                counts.reverse();
                let (_, bits) = make(&mut code, &counts, limit as u32, smooth);
                if !smooth && rare < 100 {
                    optimal_lengths(&counts, limit, &mut lens);
                    let best = cost(&counts, &lens);
                    assert!(
                        bits == best || rare != 0 && bits < best + best / 5,
                        "limit {limit}, {rare} rare ones, {shift}, {step}"
                    );
                }
            }
        }
    }

    /// Up to 3 unused symbols between used ones get a codeword, also where two groups of 32 meet.
    #[test]
    fn holes() {
        let mut code = crate::mem::zeroed::<Code>().unwrap();
        let patterns = (0..1u32 << 10).step_by(if cfg!(miri) { 341 } else { 1 });
        for pattern in patterns.filter(|p| p.count_ones() > 1) {
            for at in [27, 68, 278] {
                let used = |i: usize| (at..at + 10).contains(&i) && pattern >> (i - at) & 1 != 0;
                let counts: [u32; 288] = core::array::from_fn(|i| used(i) as u32);
                for smooth in [false, true] {
                    let lens = make(&mut code, &counts, 15, smooth).0;
                    for i in 0..288 {
                        let is_hole = (1..4).any(|a| i >= a && (1..=4 - a).any(|b| used(i - a) && used(i + b)));
                        assert_eq!(lens[i] != 0, used(i) || smooth && is_hole, "{pattern:b} at {at}, symbol {i}");
                    }
                }
            }
        }
    }

    /// Runs of any length end where the first symbol comes that isn't near all others.
    #[test]
    fn long_runs() {
        let (mut code, mut runs) = (crate::mem::zeroed::<Code>().unwrap(), [[0; 8]; ROOM]);
        let mut seed = 1u64;
        for _ in 0..if cfg!(miri) { 2 } else { 1000 } {
            let (mut counts, mut level) = ([0; 288], 100);
            for count in &mut counts {
                seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                level = if seed >> 59 == 0 { 8 << (seed >> 50 & 7) } else { level };
                *count = level + (seed >> 40) as u32 % (level / 4 + 1);
            }
            code.make(&mut runs, &counts, [0, 15], true);
            let (mut at, mut run) = (0, 1);
            while at < 288 {
                let [start, end] = [0, 1].map(|i| runs[run][i] as usize);
                let is_near = |run: &[u32]| 4 * run.iter().max().unwrap() <= 5 * run.iter().min().unwrap() + 24;
                assert!(start == at && is_near(&counts[at..end]), "{start}..{end}");
                assert!(end == 288 || !is_near(&counts[at..=end]), "{start}..{end}");
                (at, run) = (end, run + 1);
            }
        }
    }

    /// Fibonacci numbers as counts make the longest codewords.
    #[test]
    fn limits() {
        let (mut counts, mut lens) = ([1u32; 33], [0; 33]);
        for i in 2..33 {
            counts[i] = counts[i - 1] + counts[i - 2];
        }
        let mut before = 0;
        for limit in (6..=15).rev() {
            let mut all = [0; 288];
            all[..33].copy_from_slice(&counts);
            good(&all, limit as u32);
            optimal_lengths(&counts, limit, &mut lens);
            assert!(space(&lens) == 1 << 15 && lens.iter().all(|&l| l as usize <= limit));
            assert!(cost(&counts, &lens) >= before);
            before = cost(&counts, &lens);
        }
    }
}
