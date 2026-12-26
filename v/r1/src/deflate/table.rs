//! The table with the codewords of all tokens
//!
//! An entry has a codeword at the top, with the first bit to send at the bottom of it, and its number of bits in the
//! lowest 6 bits. Extra bits belong to the codeword. Those of an offset are zeros and get filled in by the token.
use super::codes::Part;
use super::tables::*;
use super::tokens::*;
use crate::common::no_unrolling;
use crate::mem::{Constant, Once};

pub(crate) type Table = [u64; ENTRIES];

zeroable! {
    /// What never changes, and takes more room in the library than what makes it
    pub(crate) struct Constants {
        /// The table of the static codes
        pub(crate) table: Table,
    }
}
pub(crate) static CONSTANTS: Once<Constants> = Once::new();

impl Constant for Constants {
    fn make(&mut self) {
        let litlen = [[0, 144, 8, 0], [144, 256, 9, 0], [256, 280, 7, 0], [280, 288, 8, 0]];
        fill(&mut self.table, &litlen, &[[OFFSETS as u32, SYMBOLS as u32, 5, 0]], !0);
    }
}

/// Writes the entries of all symbols to the table, with room for their extra bits.
#[inline(never)]
pub(crate) fn write_entries(table: &mut Table, parts: &[Part]) {
    // Codewords of the same length are consecutive numbers. This list first has how many there are of the length before
    // each one, and then the next codeword of each length.
    let (mut codes, mut code) = ([0; 17], 0);
    for &[start, end, len, _] in parts {
        no_unrolling();
        codes[len as usize % 16 + 1] += end - start;
    }
    for next in &mut codes {
        no_unrolling();
        code = (code + *next) << 1;
        *next = code;
    }
    for &[start, end, len, _] in parts {
        let next = &mut codes[len as usize % 16];
        // Its lowest bit gets to the top, because the highest one is sent first.
        let mut code = (next.reverse_bits() as u64) << 32;
        *next += end - start;
        for symbol in start as usize..end as usize {
            let extra = EXTRA.get(symbol.wrapping_sub(LENGTHS)).map_or(0, |&extra| extra as u32);
            table[symbol % ENTRIES] = code >> (extra & 63) | (len + extra) as u64;
            // The next number: all ones at the top become zeros, and the zero after them becomes a one.
            let ones = (!code | 1).leading_zeros();
            code ^= (i64::MIN >> (ones & 63)) as u64;
        }
    }
}

/// Fills in the entries for a block's symbols.
pub(crate) fn fill(table: &mut Table, litlen: &[Part], offset: &[Part], rows: u32) {
    write_entries(table, litlen);
    write_entries(table, offset);
    let end = offset.last().map_or(0, |part| part[1] as usize - OFFSETS);
    fill_rows(table, rows, end.div_ceil(2));
}

/// Fills in the entries for matches. They take the longest, so only the lengths that occur get theirs, and only the
/// first groups of 2 columns, as many as needed.
#[inline(always)]
fn fill_rows(table: &mut Table, rows: u32, groups: usize) {
    let (symbols, matches) = table.split_at_mut(MATCHES);
    // 2^32, moved down by the bits of each offset
    let factors: [u64; COLUMNS] = core::array::from_fn(|i| {
        no_unrolling();
        (1u64 << 32) >> (symbols[OFFSETS + i] & 63) & 0xffff_ffff
    });
    let (factors, offsets) = (factors.as_chunks::<2>().0, symbols[OFFSETS..].as_chunks::<2>().0);
    for (len, row) in matches.as_chunks_mut::<COLUMNS>().0.iter_mut().take(ROWS).enumerate() {
        if rows >> len & 1 == 0 {
            continue;
        }
        let slot = LENGTH_SLOT[len] as usize;
        let extra = EXTRA[slot] as u32;
        // The first length of each symbol, minus 3, ends in zeros.
        let length = symbols[LENGTHS + slot] | (len as u64 & ((1 << extra) - 1)).rotate_right(extra);
        for ((row, factors), offsets) in row.as_chunks_mut::<2>().0.iter_mut().zip(factors).zip(offsets).take(groups) {
            no_unrolling();
            for i in 0..2 {
                // The length comes first, so it gets moved down by the bits of the offset.
                row[i] =
                    ((length >> 32) * (factors[i] & 0xffff_ffff)).wrapping_add(offsets[i]).wrapping_add(length & 63);
            }
        }
    }
}
