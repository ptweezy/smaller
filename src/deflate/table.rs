//! The table with the codewords of all tokens
//!
//! An entry has a codeword at the top, with the first bit to send at the bottom of it, and its number of bits in the
//! lowest 6 bits. Extra bits belong to the codeword. Those of an offset are zeros and get filled in by the token.
use super::codes::Code;
use super::tables::*;
use super::tokens::*;
use crate::common::no_unrolling;

pub(crate) type Table = [u64; ENTRIES];

/// The entry for a codeword in the highest bits, with room for some extra bits
#[inline(always)]
pub(crate) fn entry(word: u64, len: u32, extra: u32) -> u64 {
    word >> (extra & 63) | (len + extra) as u64
}

/// Fills in the entries for a block's symbols.
pub(crate) fn fill(table: &mut Table, litlen: &mut Code, offset: &mut Code, rows: &[u16; ROWS]) {
    table[OFFSETS..OFFSETS + COLUMNS].fill(0);
    litlen.write_entries(table, 0, &EXTRA[..OFFSETS]);
    offset.write_entries(table, OFFSETS, &EXTRA[OFFSETS..PRECODE]);
    fill_rows(table, rows, offset.last_symbol() / 4 + 1);
}

for_all_cpus! {
/// Fills in the entries for matches. They take the longest, so only the lengths that occur get theirs, and only the
/// first groups of 4 columns, as many as needed.
fn fill_rows(table: &mut Table, rows: &[u16; ROWS], groups: usize) -> () {
    let (symbols, matches) = table.split_at_mut(MATCHES);
    let offsets = symbols[OFFSETS..].as_chunks::<4>().0;
    // 2^32, moved down by the bits of each offset
    let mut factors = [[0; 4]; COLUMNS / 4];
    for (factors, offsets) in factors.iter_mut().zip(offsets).take(groups) {
        no_unrolling();
        *factors = offsets.map(|offset| (1u64 << 32) >> (offset & 63) & 0xffff_ffff);
    }
    for (len, (row, &used)) in matches.as_chunks_mut::<COLUMNS>().0.iter_mut().zip(rows).enumerate() {
        if used == 0 {
            continue;
        }
        let symbol = LENGTHS + ROW_SLOTS[len] as usize;
        let extra = EXTRA[symbol] as u32;
        // The first length of each symbol, minus 3, ends in zeros.
        let length = symbols[symbol] | (len as u64 & ((1 << extra) - 1)).rotate_right(extra);
        for ((row, factors), offsets) in row.as_chunks_mut::<4>().0.iter_mut().zip(&factors).zip(offsets).take(groups) {
            no_unrolling();
            for i in 0..4 {
                // The length comes first, so it gets moved down by the bits of the offset.
                row[i] = (length >> 32) * (factors[i] & 0xffff_ffff) + offsets[i] + (length & 63);
            }
        }
    }
}}
