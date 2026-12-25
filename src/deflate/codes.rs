//! Huffman codes: codeword lengths for symbol counts, and codewords for lengths
use crate::common::*;

/// The shortest possible code with codewords of at most `limit` bits (package-merge). `lens` gets 0 for unused symbols.
/// There are always at least two codewords, because some decoders reject anything less.
pub(crate) fn optimal_lengths(counts: &[u32], limit: usize, lens: &mut [u8]) {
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

/// The codewords for these lengths, with their bits in the order in which they are sent
pub(crate) fn codewords(lens: &[u8], codes: &mut [u16]) {
    let (mut next, mut count) = ([0u32; MAX_CODELEN + 2], [0u32; MAX_CODELEN + 1]);
    for &l in lens {
        count[l as usize & MAX_CODELEN] += 1;
    }
    count[0] = 0;
    for l in 0..=MAX_CODELEN {
        next[l + 1] = (next[l] + count[l]) << 1;
    }
    for (code, &l) in codes.iter_mut().zip(lens) {
        let l = l as usize & MAX_CODELEN;
        *code = if l == 0 { 0 } else { (next[l] as u16).reverse_bits() >> (16 - l) };
        next[l] += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(counts: &[u32], lens: &[u8]) -> u64 {
        counts.iter().zip(lens).map(|(&c, &l)| c as u64 * l as u64).sum()
    }
    /// How much of the code space is used, in units of 2^-15
    fn space(lens: &[u8]) -> u32 {
        lens.iter().filter(|&&l| l != 0).map(|&l| 1 << (15 - l)).sum()
    }

    #[test]
    fn small_codes() {
        let mut lens = [9; 4];
        for (counts, want) in [([0; 4], [1, 1, 0, 0]), ([7, 0, 0, 0], [1, 1, 0, 0]), ([0, 0, 1, 0], [1, 0, 1, 0])] {
            optimal_lengths(&counts, 7, &mut lens);
            assert_eq!(lens, want);
        }
        optimal_lengths(&[1, 1, 2, 4], 3, &mut lens);
        assert_eq!(lens, [3, 3, 2, 1]);
        optimal_lengths(&[1, 1, 2, 4], 2, &mut lens);
        assert_eq!(lens, [2, 2, 2, 2]);
        let mut codes = [0; 4];
        codewords(&[2, 1, 3, 3], &mut codes);
        assert_eq!(codes, [0b01, 0b0, 0b011, 0b111]);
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
            optimal_lengths(&counts, limit, &mut lens);
            assert!(space(&lens) == 1 << 15 && lens.iter().all(|&l| l as usize <= limit));
            assert!(cost(&counts, &lens) >= before);
            before = cost(&counts, &lens);
        }
    }
}
