//! How often a block uses each symbol
use super::simd::VECTORS;
use super::tables::*;
use super::tokens::*;
use crate::common::*;
use core::cell::Cell;
use core::hint::black_box;
use core::ops::AddAssign;

/// Counts are kept in several parts, because each one of the same thing has to wait for the one before it. It's an odd
/// number of parts, because numbers of 2 or 4 bytes, in which some bytes are nearly always the same, are common.
const PLACES: usize = 5;
const TABLES: usize = 3;
/// Several tables have to be cleared and added up, which isn't worth it for fewer words than this, or for so few literals.
const MANY: usize = 2048;
/// The entries that a token can have, except for some symbols without a meaning
const USED: usize = MATCHES + ROWS * COLUMNS;
/// Prices come from the symbols of about so many bytes.
const MEMORY: usize = 1 << 16;

/// How often each symbol of a piece comes. The last 8 counts are always 0: [`Code::make`](super::codes::Code::make) reads 8
/// at a time.
pub(crate) type Counts = [u32; SYMBOLS + 8];

zeroable! {
    /// Memory for counting
    pub(crate) struct Counter {
        /// For each entry of the table: how many of a list's tokens it has. A list is too short to make them overflow.
        entries: [[u16; ENTRIES]; TABLES],
        /// For the literals that aren't tokens. In between, these are all 0.
        literals: [[u32; 256]; PLACES],
    }
}

impl Counter {
    /// Counts all symbols of a piece. `block` starts at the position `from` of the input. Returns a bit for each row of
    /// matches in the table that is needed.
    pub(crate) fn count(
        &mut self,
        words: &[[u8; 4]],
        block: &[u8],
        from: usize,
        literals: usize,
        symbols: &mut Counts,
    ) -> u32 {
        symbols.fill(0);
        let tables = if words.len() < MANY { 1 } else { TABLES };
        // Without `black_box`, the compiler would write down the loops over all tables once for each of them.
        for entries in black_box(&mut self.entries[..tables]) {
            entries[..USED].fill(0);
        }
        let entries = Cell::from_mut(&mut self.entries).as_array_of_cells();
        let entries: [&[Cell<u16>; ENTRIES]; TABLES] =
            core::array::from_fn(|i| entries[i % tables].as_array_of_cells());
        let many = literals >= MANY;
        for (tokens, literals) in parts(words, block, from) {
            const { assert!(TRIPLE == TABLES) };
            for tokens in tokens[HEAD..].as_chunks::<TABLES>().0 {
                for (token, counts) in tokens.iter().zip(entries) {
                    let count = &counts[index(token)];
                    count.set(count.get().wrapping_add(1));
                }
            }
            let (groups, rest) = if many { literals.as_chunks::<PLACES>() } else { (&[][..], literals) };
            for group in groups {
                for i in 0..PLACES {
                    self.literals[i][group[i] as usize] += 1;
                }
            }
            for &byte in rest {
                no_unrolling();
                symbols[byte as usize] += 1;
            }
        }
        if many {
            for counts in black_box(&mut self.literals[..]) {
                add_all(&mut symbols[..256], counts);
                counts.fill(0);
            }
        }
        let (entries, others) = self.entries.split_first_mut().unwrap();
        for more in black_box(&others[..tables - 1]) {
            add_all(&mut entries[..USED], more);
        }
        add_all(&mut symbols[..SYMBOLS], entries);
        let (mut columns, mut rows) = ([0; COLUMNS], 0);
        for (len, row) in entries[MATCHES..].as_chunks::<COLUMNS>().0.iter().enumerate().take(ROWS) {
            let mut sum = 0u16;
            for i in 0..COLUMNS {
                columns[i] += row[i];
                sum += row[i];
            }
            rows |= ((sum != 0) as u32) << len;
            symbols[LENGTHS + LENGTH_SLOT[len] as usize] += sum as u32;
        }
        add_all(&mut symbols[OFFSETS..], &columns);
        symbols[NOTHING] = 0;
        rows
    }
}

/// The size of all extra bits
pub(crate) fn extra_size(counts: &Counts) -> u64 {
    // The first 8 lengths don't have any.
    bits(&counts[LENGTHS + 8..], &EXTRA[8..])
}

/// The size of all codewords in a static block, for as many symbols
pub(crate) fn static_size(counts: &Counts, litlens: u32, offsets: u32) -> u64 {
    // Static codewords of literals and lengths have 8 bits, except for those of 9 and 7. The others have 5.
    let [longer, shorter] = [144..256, 256..280].map(|symbols| sum(&counts[symbols]) as u64);
    8 * litlens as u64 + longer - shorter + 5 * offsets as u64
}

/// The sum of some counts, whose number is a multiple of 8
#[inline(never)]
pub(crate) fn sum(counts: &[u32]) -> u32 {
    let mut sums = [0u32; 8];
    for counts in counts.as_chunks::<8>().0 {
        no_unrolling();
        for i in 0..8 {
            sums[i] = sums[i].wrapping_add(counts[i]);
        }
    }
    sums.iter().fold(0, |all, sum| all.wrapping_add(*sum))
}

/// Adds some more counts.
#[inline(never)]
pub(crate) fn add_all<S: Copy + AddAssign, T: Copy + Into<S>>(to: &mut [S], counts: &[T]) {
    for (all, counts) in to.as_chunks_mut::<8>().0.iter_mut().zip(counts.as_chunks::<8>().0) {
        no_unrolling();
        for i in 0..8 {
            all[i] += counts[i].into();
        }
    }
}

/// 256 times the binary logarithm of a number below 2^21, plus a constant. For 0, it can be anything.
///
/// The highest bits of a float are its logarithm, with straight lines between the powers of two. Those lines are short here,
/// because the float is the fourth power of the number.
#[inline(always)]
fn log(x: u32) -> u32 {
    if VECTORS { log_float(x) } else { log_int(x) }
}
#[inline(always)]
fn log_float(x: u32) -> u32 {
    let square = x as i32 as f32 * x as i32 as f32;
    (square * square).to_bits() >> 17
}
#[inline(always)]
fn log_int(x: u32) -> u32 {
    let square = |x: u32| (x as u64 * x as u64 >> 32) as u32;
    let x = x.max(1);
    let (a, x) = (x.leading_zeros(), square(x << x.leading_zeros()));
    let (b, x) = (x.leading_zeros(), square(x << x.leading_zeros()));
    let c = x.leading_zeros();
    64 * (253 - 4 * a - 2 * b - c) + (x << c >> 25)
}

/// About how large a block is that has all symbols of both, times 256: the codewords, as short as they could be at best, and
/// the header. The extra bits, which don't depend on where a block ends, are missing.
#[inline(never)]
fn estimate(a: &Counts, b: &Counts, price: u32) -> [u32; 2] {
    let (mut all, mut sizes, mut used) = ([0; 8], [0u32; 8], [0; 8]);
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        no_unrolling();
        for i in 0..8 {
            let count = a[i] + b[i];
            if !VECTORS && count == 0 {
                continue;
            }
            all[i] += count;
            sizes[i] = sizes[i].wrapping_add(count.wrapping_mul(log(count)));
            used[i] += (count != 0) as u32;
        }
    }
    let offsets = sum(&a[OFFSETS..]) + sum(&b[OFFSETS..]);
    let mut size = 0u32;
    for all in [offsets, sum(&all) - offsets] {
        size = size.wrapping_add(all.wrapping_mul(log(all)));
    }
    [size.wrapping_sub(sum(&sizes)), 256 * (2 * sum(&used) + price)]
}

/// Adds the counts of a piece with so many bytes, and forgets as many of the others that are the oldest.
#[inline(never)]
pub(crate) fn learn(recent: &mut Counts, counts: &Counts, bytes: usize) {
    let part = (bytes.min(MEMORY) / (MEMORY / 1024)) as u32;
    for (recent, counts) in recent.as_chunks_mut::<8>().0.iter_mut().zip(counts.as_chunks::<8>().0) {
        no_unrolling();
        for i in 0..8 {
            recent[i] = recent[i] - (recent[i] * part >> 10) + counts[i];
        }
    }
    recent[SYMBOLS] += bytes as u32;
}

/// How many bits each symbol would take if codewords could have any length
#[inline(never)]
pub(crate) fn lengths(counts: &Counts) -> [u8; SYMBOLS + 8] {
    let mut lens = [0; SYMBOLS + 8];
    let all = [&counts[..OFFSETS], &counts[OFFSETS..SYMBOLS]].map(|counts| log(sum(counts)) + 128);
    for (symbol, (len, &count)) in lens.iter_mut().zip(&counts[..SYMBOLS]).enumerate() {
        no_unrolling();
        if count != 0 {
            *len = ((all[(symbol >= OFFSETS) as usize] - log(count)) >> 8).clamp(1, 15) as u8;
        }
    }
    lens
}

/// About how many bits a block with these symbols takes, times 256
pub(crate) fn size(counts: &Counts, price: u32) -> u32 {
    // With all counts doubled, the codewords take twice as much.
    let [codewords, header] = estimate(counts, counts, price);
    codewords / 2 + header
}

/// The same for a block with the symbols of two others
pub(crate) fn size_together(a: &Counts, b: &Counts, price: u32) -> u32 {
    let [codewords, header] = estimate(a, b, price);
    codewords + header
}

/// The size of all symbols together if each has so many bits
#[inline(never)]
pub(crate) fn bits(counts: &[u32], bits: &[u8]) -> u64 {
    let mut sum = 0;
    for (&count, &bits) in counts.iter().zip(bits) {
        no_unrolling();
        sum += count as u64 * bits as u64;
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Both ways to calculate logarithms have the same results, and they are right.
    #[test]
    fn logarithms() {
        for x in (1..1 << 21).step_by(if cfg!(miri) { 12345 } else { 1 }) {
            assert_eq!(log_float(x), log_int(x), "{x}");
            assert!(((x as f64).log2() * 256.0 + 127.0 * 64.0 - log_int(x) as f64).abs() < 6.6, "{x}");
        }
    }
}
