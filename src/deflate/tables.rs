//! How DEFLATE codes the lengths and offsets of matches, and the lengths of codewords
use crate::common::*;

/// Symbols for literals, the end of the block, and lengths
pub(crate) const NUM_LITLEN_USED: usize = 286;
/// Symbols for offsets
pub(crate) const NUM_OFFSET_USED: usize = 30;
/// Offsets are in 32 columns: column 2 is unused, and the symbols from 2 on are one further.
pub(crate) const COLUMNS: usize = NUM_OFFSET;
/// All symbols of a block in one row: the literals and lengths, then the columns of the offsets
pub(crate) const SYMBOLS: usize = NUM_LITLEN + COLUMNS;
/// The symbols of the precode are behind them.
pub(crate) const PRECODE: usize = SYMBOLS;
pub(crate) const NUM_LENGTH: usize = NUM_LITLEN_USED - EOB - 1;

/// For all symbols: the number of extra bits, and the length of the codeword in static blocks
pub(crate) static EXTRA: [u8; PRECODE + NUM_PRECODE] = SYMBOL_TABLES.0;
pub(crate) static STATIC_LENGTHS: [u8; SYMBOLS] = SYMBOL_TABLES.1;
const SYMBOL_TABLES: ([u8; PRECODE + NUM_PRECODE], [u8; SYMBOLS]) = {
    let (mut extra, mut lens, mut i) = ([0; PRECODE + NUM_PRECODE], [0; SYMBOLS], 0);
    while i < NUM_LITLEN {
        lens[i] = if i < 144 || i >= 280 {
            8
        } else if i < 256 {
            9
        } else {
            7
        };
        i += 1;
    }
    i = 0;
    while i < MAX_MATCH - MIN_MATCH {
        let (slot, bits) = length_slot(i);
        extra[EOB + 1 + slot] = bits as u8;
        i += 1;
    }
    i = 0;
    while i < NUM_OFFSET_USED {
        extra[NUM_LITLEN + i + (i >= 2) as usize] = (i as u8 / 2).saturating_sub(1);
        lens[NUM_LITLEN + i + (i >= 2) as usize] = 5;
        i += 1;
    }
    (extra[PRECODE + 16], extra[PRECODE + 17], extra[PRECODE + 18]) = (2, 3, 7);
    (extra, lens)
};

/// For a length minus 3: its symbol minus 257, and the number of extra bits
pub(crate) const fn length_slot(x: usize) -> (usize, u32) {
    match x {
        0..8 => (x, 0),
        255 => (NUM_LENGTH - 1, 0), // Length 258 has a symbol of its own.
        _ => {
            let extra = x.ilog2() - 2;
            (4 * extra as usize + (x >> extra), extra)
        }
    }
}

/// The slot of the lengths from 3 to 34
pub(crate) static ROW_SLOTS: [u8; 32] = {
    let (mut slots, mut len) = ([0; 32], 0);
    while len < 32 {
        slots[len] = length_slot(len).0 as u8;
        len += 1;
    }
    slots
};

/// When the length of each precode symbol is sent: 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15
pub(crate) static PRECODE_PLACE: [u8; NUM_PRECODE] = [3, 17, 15, 13, 11, 9, 7, 5, 4, 6, 8, 10, 12, 14, 16, 18, 0, 1, 2];
