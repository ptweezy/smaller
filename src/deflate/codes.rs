//! Huffman codes: how long each codeword is, and then the codewords
use super::simd::{VECTORS, used};
use super::table::Table;
use super::tokens::ENTRIES;
use crate::common::*;
use core::hint::{black_box, select_unpredictable};
use core::ops::Range;

/// More than the symbols that a code can have, and a power of two, so that indices can't be too large. The lists have
/// some more room, because up to 16 of their entries are written at once.
const ROOM: usize = 512;
type List<T> = [T; ROOM + 32];

/// Neighbours whose codewords have the same length: the first symbol, the one after the last, and the length
pub(crate) type Part = [u16; 4];

zeroable! {
    /// A Huffman code
    pub(crate) struct Code {
        /// The symbols that get a codeword, how often each of them comes, and how often all of those before it do
        symbols: List<u16>,
        counts: List<u32>,
        sums: List<u32>,
        /// 255 for each symbol that doesn't follow the one before it in the list, otherwise 0
        gaps: List<u8>,
        /// The class of each symbol, the same or 255 after a gap, and the highest class that counts near it may have
        low: List<u8>,
        next: List<u8>,
        high: List<u8>,
        /// The same two limits for each symbol and the 7 after it together: the highest `next` and the lowest `high`
        most: List<u8>,
        limit: List<u8>,
        /// How many symbols are near each other from this one on, up to 8
        near: List<u8>,
        /// Neighbours that are handled together, from number 1 on
        runs: [Run; ROOM],
        run_count: usize,
        /// What comes out, also from number 1 on
        parts: [Part; ROOM],
        part_count: usize,
        /// The sum of the counts
        pub(crate) total: u32,
    }
}

/// The first symbol of a run, how many there are, their class, the run before it in the same list, how many of its
/// symbols get one bit less than the others, where it starts in the lists, and the two halves of the sum of its counts
type Run = [u16; 8];

/// Shares are put into classes: 16 steps for each power of two.
const STEPS: usize = 16;
/// What [`log`] returns for 1
const ONE: u16 = 127 * STEPS as u16;

/// 16 times the binary logarithm of `a * x + b`, with straight lines between the powers of two, rounded down. That number
/// has to be less than 2^24. If it is 0, the result is less than [`ONE`], or the same.
#[inline(always)]
fn log(x: u32, a: u32, b: u32) -> u16 {
    if VECTORS { log_float(x, a, b) } else { log_int(x, a, b) }
}
/// The highest bits of a float are just that. This is for CPUs that have vectors of them.
#[inline(always)]
fn log_float(x: u32, a: u32, b: u32) -> u16 {
    ((x as i32 as f32 * a as i32 as f32 + b as i32 as f32).to_bits() >> 19) as u16
}
#[inline(always)]
fn log_int(x: u32, a: u32, b: u32) -> u16 {
    let x = (a * x + b).max(1);
    let zeros = x.leading_zeros();
    ONE + (16 * (31 - zeros) + (x << zeros >> 27) - 16) as u16
}

/// Adds the unused symbols between used ones, if there are no more than 3 in a row. The other two numbers are the symbols
/// before and after these 64.
#[inline(always)]
fn fill_holes(before: u64, used: u64, after: u64) -> u64 {
    // Everything is made 3 symbols wider and then narrower again.
    let around = (before >> 61) as u128 | (used as u128) << 3 | (after as u128) << 67;
    let wide = around | around << 1;
    let wide = wide | wide << 2;
    let narrow = wide & wide >> 1;
    ((narrow & narrow >> 2) >> 3) as u64
}

impl Code {
    /// Makes a code with codewords of at most `limit` bits, and returns the size of all of them together. The symbols are
    /// those of the given groups of 64, and in the last group only those that have a bit in `last`. There have to be 8
    /// more counts.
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
    /// If `smooth` isn't 0, the header gets shorter, which matters more than the last bits of the codewords: neighbours
    /// whose counts differ so little that it may well be chance get codewords of the same length. Up to 3 unused symbols
    /// between used ones get a codeword, too.
    #[inline(never)]
    pub(crate) fn make(&mut self, counts: &[u32], groups: Range<usize>, last: u64, limit: u32, smooth: u32) -> u64 {
        let first = 64 * groups.start + last.trailing_zeros() as usize;
        let used = self.collect(counts, groups, last, smooth != 0);
        if used < 2 {
            return self.make_few(first as u16);
        }
        // All shares together must not get larger than 1. The least one is what a codeword of `limit` bits takes.
        let (mut shift, mut least) = (0u32, if smooth == 0 { 0 } else { used as u32 });
        while (self.total.wrapping_sub(1) >> shift) + 1 + least > 1 << limit {
            (shift, least) = (shift + 1, used as u32);
        }

        if smooth == 0 {
            self.near[..used].fill(1);
        } else {
            self.find_near(used, shift, smooth);
        }

        // All runs, the last one of each list, and the space that each step takes. There is a list for each step, and in front
        // of them one for runs that get more than their share anyway, such as unused symbols.
        let (mut latest, mut needs) = ([0; 2 * STEPS], [0; STEPS]);
        let (mut run, mut at, mut all) = (0, 0, 0);
        while at < used {
            let start = at % ROOM;
            let mut n = self.near[start] as usize;
            let mut factor = RECIPROCALS[n % 8];
            if unlikely(n == 8) {
                (n, factor) = self.long_run(start);
            }
            at += n;
            let sum = self.sums[at % ROOM] - self.sums[start];
            // 16 times the mean
            let mean = (sum as u64 * factor >> ((RECIPROCAL_BITS - 4 + shift) & 63)) as u32;
            let class = log(mean, 1, 0).saturating_sub(ONE + 4 * STEPS as u16);
            let step = class as usize % STEPS;
            needs[step] += (n as u32) << (class >> 4);
            all += (n as u32) << (class >> 4);
            let list = step + (mean >= 16) as usize;
            run += 1;
            let halves = [sum as u16, (sum >> 16) as u16];
            self.runs[run % ROOM] =
                [self.symbols[start], n as u16, class, latest[list], 0, start as u16, halves[0], halves[1]];
            latest[list] = run as u16;
        }
        self.run_count = run;

        // The space gets rounded up to a power of two. What is left is less than what one bit less for all would take.
        let longest = 32 - (all - 1).leading_zeros();
        let (mut left, mut step) = ((1 << longest) - all, STEPS - 1);
        while needs[step % STEPS] <= left {
            left -= needs[step % STEPS];
            step -= 1;
        }
        // The rest goes to one run after the other, as far as it fits. In the first list, that's not all of them, so those with
        // the largest shares come first: they may not fit into what the others leave. The list is gone through once for each
        // size, where a share is 2^size, and -1 stands for any. With smoothing, the order stays as it is. Otherwise, fewer
        // neighbours have the same length, and blocks of 1000 bytes get 0.004% larger.
        let mut list = step + 1;
        let mut size = if smooth == 0 { 31 - left.leading_zeros() as i32 } else { -1 };
        while left != 0 {
            let mut run = latest[list % (2 * STEPS)] as usize;
            while run != 0 && left != 0 {
                let [_, n, class, before, shorter, ..] = &mut self.runs[run % ROOM];
                run = *before as usize;
                if (*class as i32 / 16 | size >> 31) != size {
                    continue;
                }
                let some = (*n - *shorter).min((left >> (*class >> 4)) as u16);
                left -= (some as u32) << (*class >> 4);
                *shorter += some;
                if *shorter == *n {
                    (*class, *shorter) = (*class + STEPS as u16, 0);
                }
            }
            size -= 1;
            if size < 0 {
                size = -1;
                if list == 0 {
                    // From now on, one bit less takes twice the space, also for the steps above.
                    self.shorten(step as u16);
                    (step, list) = (STEPS - 1, STEPS + 1);
                }
                list -= 1;
            }
        }
        debug_assert!(longest <= limit);
        self.put_parts(longest as u16, step as u16)
    }

    /// Makes a list of all symbols that are used, or that are between such ones if `holes` is set. Returns how many.
    #[inline(always)]
    fn collect(&mut self, counts: &[u32], groups: Range<usize>, last: u64, holes: bool) -> usize {
        let mut all = [0; 8];
        let (mut n, mut end) = (0, usize::MAX);
        // The compiler knows that there are never more than 6 groups, and would write down the first loop as often.
        let counts = black_box(counts);
        for group in groups.clone() {
            all[(group + 1) % 8] = used(counts[64 * group..].first_chunk().unwrap());
        }
        all[groups.end % 8] &= last;
        for group in groups.clone() {
            let mut rest = all[(group + 1) % 8];
            if holes {
                rest = fill_holes(all[group % 8], rest, all[(group + 2) % 8]);
                if group + 1 == groups.end {
                    rest &= last;
                }
            }
            while rest != 0 {
                let start = rest.trailing_zeros();
                let len = (!(rest >> start)).trailing_zeros() as usize;
                // This removes the lowest bits that are set without a gap.
                rest &= rest.wrapping_add(1 << start);
                let first = 64 * group + start as usize;
                for i in (0..len).step_by(8) {
                    no_unrolling();
                    let at = (n + i) % ROOM;
                    let from: &[u32; 8] = counts[first + i..].first_chunk().unwrap();
                    *self.counts[at..].first_chunk_mut().unwrap() = *from;
                    *self.gaps[at..].first_chunk_mut().unwrap() = [0; 8];
                    let to: &mut [u16; 8] = self.symbols[at..].first_chunk_mut().unwrap();
                    for k in 0..8 {
                        to[k] = (first + i + k) as u16;
                    }
                }
                self.gaps[n % ROOM] = if first == end { 0 } else { 255 };
                end = first + len;
                n += len;
            }
        }
        self.gaps[n % ROOM] = 255;
        // What is after the end doesn't matter.
        let mut sum = 0u32;
        let counts = self.counts[..n % ROOM + 3].as_chunks::<4>().0;
        for (to, counts) in self.sums[1..].as_chunks_mut::<4>().0.iter_mut().zip(counts) {
            no_unrolling();
            for i in 0..4 {
                sum = sum.wrapping_add(counts[i]);
                to[i] = sum;
            }
        }
        self.total = self.sums[n % ROOM];
        n
    }

    /// Some decoders reject a code with fewer than two symbols, so the first ones that aren't used get a codeword, too.
    #[cold]
    #[inline(never)]
    fn make_few(&mut self, first: u16) -> u64 {
        let used = if self.total == 0 { first } else { self.symbols[0] };
        let second = used.max(first + 1);
        self.set(&[[first, first + 1, 1, 0], [second, second + 1, 1, 0]]);
        self.total as u64
    }

    /// Finds out how many symbols are near each other from each one on, up to 8.
    ///
    /// If something is counted m times, it could just as well have been sqrt(m) more or less. This is about as far as two
    /// counts of the same thing can be apart then.
    #[inline(never)]
    fn find_near(&mut self, used: usize, shift: u32, smooth: u32) {
        // The highest class near a symbol is that of `a` eighths of its count plus `b` eighths.
        let (a, b) = (8 + smooth / 8, 3 * smooth);
        // Bits that don't matter are dropped, so that the numbers don't get too large.
        let dropped = shift.saturating_sub(4);
        // What `log` returns for class 0
        let lowest = ONE + (STEPS as u32 * (shift - dropped)) as u16;
        let groups = used / 16 + 1; // one more than the used ones, for the end of the last run
        let Code { counts, gaps, low, next, high, most, limit, near, .. } = self;

        let from = counts.as_chunks::<16>().0.iter().zip(gaps.as_chunks::<16>().0).take(groups);
        let to = low.as_chunks_mut::<16>().0.iter_mut().zip(next.as_chunks_mut::<16>().0);
        for ((counts, gaps), ((low, next), high)) in from.zip(to.zip(high.as_chunks_mut::<16>().0)) {
            no_unrolling();
            let (mut classes, mut limits) = ([0; 16], [0; 16]);
            for i in 0..16 {
                let count = counts[i] >> (dropped & 31);
                (classes[i], limits[i]) = (log(count, 1, 0), log(count, a, b));
            }
            for i in 0..16 {
                low[i] = classes[i].saturating_sub(lowest) as u8;
                high[i] = limits[i].saturating_sub(lowest + 3 * STEPS as u16) as u8;
            }
            for i in 0..16 {
                next[i] = low[i] | gaps[i];
            }
        }

        let to = most.as_chunks_mut::<16>().0.iter_mut().zip(limit.as_chunks_mut::<16>().0);
        let lists = low.as_chunks::<16>().0.iter().zip(to.zip(near.as_chunks_mut::<16>().0));
        for (group, (low, ((most, limit), near))) in lists.enumerate().take(groups) {
            no_unrolling();
            let at = 16 * group % ROOM;
            let (Some(next), Some(high)) = (next[at..].first_chunk::<24>(), high[at..].first_chunk::<24>()) else {
                return;
            };
            let (mut a, mut b, mut n) = (*low, *high.first_chunk::<16>().unwrap(), [1; 16]);
            for k in 1..8 {
                let next: &[u8; 16] = next[k..].first_chunk().unwrap();
                let high: &[u8; 16] = high[k..].first_chunk().unwrap();
                for i in 0..16 {
                    (a[i], b[i]) = (a[i].max(next[i]), b[i].min(high[i]));
                    n[i] += (a[i] <= b[i]) as u8;
                }
            }
            (*most, *limit, *near) = (a, b, n);
        }
    }

    /// Counts how many symbols are near each other from this one on, where the first 8 are. Returns that and its
    /// reciprocal.
    #[inline(never)]
    fn long_run(&self, start: usize) -> (usize, u64) {
        let (mut most, mut limit, mut n) = (self.most[start % ROOM], self.limit[start % ROOM], 8);
        loop {
            // 8 at a time
            let at = (start + n) % ROOM;
            let both = (most.max(self.next[at]).max(self.most[at]), limit.min(self.limit[at]));
            if both.0 > both.1 {
                break;
            }
            (most, limit) = both;
            n += 8;
        }
        loop {
            let at = (start + n) % ROOM;
            (most, limit) = (most.max(self.next[at]), limit.min(self.high[at]));
            if most > limit {
                return (n, reciprocal(n as u64));
            }
            n += 1;
        }
    }

    /// Doubles the share of all runs in the steps above this one.
    #[cold]
    #[inline(never)]
    fn shorten(&mut self, step: u16) {
        for [_, _, class, ..] in &mut self.runs[1..][..self.run_count % ROOM] {
            no_unrolling();
            if *class % STEPS as u16 > step {
                *class += STEPS as u16;
            }
        }
    }

    /// Turns the runs into parts, now that everything is known. Returns the size of all codewords together.
    #[inline(always)]
    fn put_parts(&mut self, longest: u16, step: u16) -> u64 {
        let (mut part, mut bits) = (0, 0);
        let [mut first, mut end, mut before] = [0; 3];
        for &[mut symbol, n, class, _, shorter, start, low, high] in &self.runs[1..][..self.run_count % ROOM] {
            let mut len = longest - class / 16 - (class % 16 > step) as u16;
            bits += (low as u32 | (high as u32) << 16) * len as u32;
            let (last, mut now) = (symbol + n, n);
            if unlikely(shorter != 0) {
                bits -= self.sums[(start + shorter) as usize % ROOM] - self.sums[start as usize % ROOM];
                (now, len) = (shorter, len - 1);
            }
            loop {
                // Neighbours of the same length become one part.
                let same = (symbol == end) & (len == before);
                part += !same as usize;
                first = select_unpredictable(same, first, symbol);
                (end, before) = (symbol + now, len);
                let [to @ .., _] = &mut self.parts[part % ROOM];
                *to = [first, end, len];
                if likely(end == last) {
                    break;
                }
                (symbol, len, now) = (end, len + 1, last - end);
            }
        }
        self.part_count = part;
        bits as u64
    }

    /// Takes a code whose lengths are known.
    #[cold]
    #[inline(never)]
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

    /// Writes the entries of all symbols, and some more after them, to the table.
    #[inline(never)]
    pub(crate) fn write_entries(&self, table: &mut Table) {
        // Codewords of the same length are consecutive numbers. This list first has how many there are of the length before
        // each one, and then the first codeword of each length.
        let (mut codes, mut code) = ([0; 17], 0);
        for &[start, end, len, _] in self.parts() {
            no_unrolling();
            codes[len as usize % 16 + 1] += end - start;
        }
        for next in &mut codes {
            no_unrolling();
            code = (code + *next) << 1;
            *next = code;
        }
        for &[start, end, len, _] in self.parts() {
            let next = &mut codes[len as usize % 16];
            let mut code = *next;
            *next += end - start;
            for at in (start as usize..end as usize).step_by(4) {
                no_unrolling();
                // Four consecutive codewords in one number, whose bits get reversed all together, because the first bit
                // to send is the highest one of a codeword.
                let words = (code as u64 * 0x0001_0001_0001_0001 + 0x0003_0002_0001_0000).reverse_bits();
                let to: &mut [u64; 4] = table[at % (ENTRIES / 2)..].first_chunk_mut().unwrap();
                for i in 0..4 {
                    to[i] = words << (16 * i) & !0 << 48 | len as u64;
                }
                code += 4;
            }
        }
    }
}

const RECIPROCAL_BITS: u32 = 39;
/// The reciprocal of a number of symbols, rounded up. That's exact enough for sums of up to 2^24.
#[inline(always)]
const fn reciprocal(n: u64) -> u64 {
    (1u64 << RECIPROCAL_BITS).div_ceil(n)
}
static RECIPROCALS: [u64; 8] = {
    let (mut all, mut n) = ([0; 8], 1);
    while n < 8 {
        all[n] = reciprocal(n as u64);
        n += 1;
    }
    all
};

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

    /// Makes a code and checks what is true for all of them. Returns its lengths and its size.
    fn make(code: &mut Code, counts: &[u32; 328], limit: u32, smooth: u32) -> ([u8; 288], u64) {
        let (mut lens, mut last) = ([0; 288], [0; 4]);
        let bits = code.make(counts, 0..5, !0 >> 32, limit, smooth);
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
    fn good(counts: &[u32; 288], limit: u32) -> ([u8; 288], [u64; 288], u64) {
        let mut code = crate::mem::zeroed::<Code>().unwrap();
        let mut groups = [0; 328];
        groups[..288].copy_from_slice(counts);
        let (lens, bits) = make(&mut code, &groups, limit, 0);
        let (mut words, mut table) = ([0; 288], [0; 2048]);
        code.write_entries(&mut table);
        for i in (0..288).filter(|&i| lens[i] != 0) {
            assert_eq!(table[i] & 63, lens[i] as u64);
            words[i] = table[i] & !63;
        }
        (lens, words, bits)
    }

    /// Both ways to calculate logarithms have the same results.
    #[test]
    fn logarithms() {
        for x in (0..1 << 20).step_by(if cfg!(miri) { 12345 } else { 1 }) {
            for (a, b) in [(1, 0), (9, 24), (10, 48), (12, 96)] {
                assert_eq!(log_float(x, a, b).max(ONE), log_int(x, a, b));
            }
        }
        assert!(log_int(1, 1, 0) == ONE && log_int(3, 1, 0) == ONE + 24 && log_int(256, 1, 0) == ONE + 8 * 16);
        for n in 1..=288 {
            for x in (0..1 << 24).step_by(98765) {
                let wholes = x / n * n;
                for x in [x, wholes, wholes + n - 1] {
                    assert_eq!(x * reciprocal(n) >> (RECIPROCAL_BITS - 4), 16 * x / n);
                }
            }
        }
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
    /// to get a longer one. Without smoothing, the code is as short as possible all the same, if those aren't many.
    #[test]
    fn full_space() {
        let (mut code, mut lens) = (crate::mem::zeroed::<Code>().unwrap(), [0; 328]);
        for case in (0..4 * 6 * 4).step_by(if cfg!(miri) { 19 } else { 1 }) {
            let (limit, rare) = ([7, 9, 12, 15][case % 4], [0, 1, 2, 5, 18, 100][case / 4 % 6]);
            let (shift, step) = [(0, 1), (0, 2), (1, 4), (4, 1)][case / 24];
            let mut counts = [0; 328];
            (0..limit).for_each(|i| counts[step * i] = 1 << (limit - 1 - i + shift));
            counts[180..][..rare].fill(1);
            for smooth in [0, 0, 8, 8, 16, 16, 32, 32] {
                // Once from the largest count to the smallest one, and once the other way
                counts[..288].reverse();
                let (_, bits) = make(&mut code, &counts, limit as u32, smooth);
                if smooth == 0 && rare < 100 {
                    optimal_lengths(&counts, limit, &mut lens);
                    assert_eq!(bits, cost(&counts, &lens), "limit {limit}, {rare} rare ones, {shift}, {step}");
                }
            }
        }
    }

    /// Up to 3 unused symbols between used ones get a codeword, also where two groups of 64 meet.
    #[test]
    fn holes() {
        for pattern in (0..1u32 << 10).step_by(if cfg!(miri) { 341 } else { 1 }) {
            for at in [59, 100, 123] {
                let used = |i: usize| (at..at + 10).contains(&i) && pattern >> (i - at) & 1 != 0;
                let [before, now, after] =
                    [0, 64, 128].map(|g| (0..64).fold(0, |all, i| all | (used(g + i) as u64) << i));
                let filled = fill_holes(before, now, after);
                for i in 64..128 {
                    let is_hole = (1..4).any(|a| (1..=4 - a).any(|b| used(i - a) && used(i + b)));
                    assert_eq!(filled >> (i - 64) & 1 != 0, used(i) || is_hole, "{pattern:b} at {at}, symbol {i}");
                }
            }
        }
    }

    /// Runs of any length end where the first symbol comes that isn't near all others.
    #[test]
    fn long_runs() {
        let (mut code, mut seed) = (crate::mem::zeroed::<Code>().unwrap(), 1u64);
        for _ in 0..if cfg!(miri) { 2 } else { 1000 } {
            let (mut counts, mut level) = ([0; 328], 100);
            for count in &mut counts[..288] {
                seed = seed.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                level = if seed >> 59 == 0 { 8 << (seed >> 50 & 7) } else { level };
                *count = level + (seed >> 40) as u32 % (level / 4 + 1);
            }
            make(&mut code, &counts, 15, 16);
            for run in &code.runs[1..][..code.run_count] {
                let (n, start) = (run[1] as usize, run[5] as usize);
                let is_near = |n| code.low[start..start + n].iter().max() <= code.high[start..start + n].iter().min();
                assert!(is_near(n) && (start + n == 288 || !is_near(n + 1)), "{n} from {start} on");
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
