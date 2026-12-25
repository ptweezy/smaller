//! How often a block uses each symbol
use super::simd::add_up;
use super::tables::*;
use super::tokens::*;
use crate::common::*;
use core::cell::Cell;

/// Counts are kept in several parts, because each one of the same thing has to wait for the one before it. It's an odd
/// number of parts, because numbers of 2 or 4 bytes, in which some bytes are nearly always the same, are common.
const PLACES: usize = 5;
const TABLES: usize = 3;

zeroable! {
    pub(crate) struct Counts {
        /// The last 8 are always 0: [`Code::make`](super::codes::Code::make) reads 8 at a time.
        pub(crate) symbols: [u32; SYMBOLS + 8],
        /// Not 0 for each row of matches in the table that is needed
        pub(crate) rows: [u16; ROWS],
        /// For each entry of the table: how many of a list's tokens it has. A list is too short to make them overflow.
        entries: [[u16; ENTRIES]; TABLES],
        /// Literals that aren't tokens
        literals: [[u32; 256]; PLACES],
    }
}

impl Counts {
    pub(crate) fn clear(&mut self) {
        self.symbols.fill(0);
        self.rows.fill(0);
    }

    /// Adds all symbols of a list.
    pub(crate) fn add(&mut self, list: &List, end: usize, block: &[u8]) {
        // The more tables, the fewer counts have to wait for each other, but a short list isn't worth adding up three.
        let tables = if end < 512 { 1 } else { TABLES };
        for entries in &mut self.entries[..tables] {
            entries[..MATCHES + ROWS * COLUMNS].fill(0);
        }
        let entries = Cell::from_mut(&mut self.entries).as_array_of_cells();
        let entries: [&[Cell<u16>; ENTRIES]; TABLES] =
            core::array::from_fn(|i| entries[i % tables].as_array_of_cells());
        let mut more_literals = false;
        for part in parts(list, end, block) {
            for tokens in part.tokens[HEAD..].as_chunks::<TABLES>().0 {
                for (token, counts) in tokens.iter().zip(entries) {
                    let count = &counts[index(token)];
                    count.set(count.get().wrapping_add(1));
                }
            }
            if part.repeats != 0
                && let [.., length, offset] = part.tokens
            {
                for token in [length, offset] {
                    if let Some(all) = self.symbols.get_mut(index(token)) {
                        *all += part.repeats;
                    }
                }
            }
            if !part.literals.is_empty() {
                if !more_literals {
                    self.literals = [[0; 256]; PLACES];
                    more_literals = true;
                }
                let (groups, rest) = part.literals.as_flattened().as_chunks::<PLACES>();
                for group in groups {
                    for i in 0..PLACES {
                        self.literals[i][group[i] as usize] += 1;
                    }
                }
                for &byte in rest {
                    no_unrolling();
                    self.literals[0][byte as usize] += 1;
                }
            }
        }
        if more_literals {
            // The compiler shouldn't write this down once for each part.
            for counts in core::hint::black_box(&self.literals[..]) {
                for (all, counts) in self.symbols.as_chunks_mut::<8>().0.iter_mut().zip(counts.as_chunks::<8>().0) {
                    no_unrolling();
                    for i in 0..8 {
                        all[i] += counts[i];
                    }
                }
            }
        }
        for entries in &self.entries[..tables] {
            add_all(&mut self.symbols[..SYMBOLS], entries);
            let (rows, columns) = add_up(entries[MATCHES..].as_chunks().0.first_chunk().unwrap());
            add_all(&mut self.symbols[OFFSETS..], &columns);
            for (len, sum) in rows.into_iter().enumerate() {
                self.rows[len] |= sum;
                self.symbols[LENGTHS + ROW_SLOTS[len] as usize] += sum as u32;
            }
        }
        self.symbols[NOTHING] = 0;
    }

    /// The number of all extra bits, and the size of all codewords in a static block, for as many symbols
    pub(crate) fn sizes(&self, litlens: u32, offsets: u32) -> (u64, u64) {
        // Static codewords of literals and lengths have 8 bits, except for those of 9 and 7. The others have 5.
        let (longer, shorter) = (sum(&self.symbols[144..256]), sum(&self.symbols[256..280]));
        let extra = extra_bits(&self.symbols[LENGTHS + 8..], &EXTRA[LENGTHS + 8..]);
        (extra, 8 * litlens as u64 + longer - shorter + 5 * offsets as u64)
    }
}

#[inline(never)]
fn add_all(to: &mut [u32], counts: &[u16]) {
    for (all, counts) in to.as_chunks_mut::<8>().0.iter_mut().zip(counts.as_chunks::<8>().0) {
        no_unrolling();
        for i in 0..8 {
            all[i] += counts[i] as u32;
        }
    }
}

#[inline(never)]
fn sum(counts: &[u32]) -> u64 {
    counts.iter().sum::<u32>() as u64
}

#[inline(never)]
pub(crate) fn extra_bits(counts: &[u32], bits: &[u8]) -> u64 {
    let mut sum = 0;
    for (&count, &bits) in counts.iter().zip(bits) {
        no_unrolling();
        sum += count as u64 * bits as u64;
    }
    sum
}
