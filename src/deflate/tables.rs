//! How DEFLATE codes the lengths and offsets of matches, and the lengths of codewords
use crate::common::*;

/// Symbols for literals, the end of the block, and lengths
pub(crate) const NUM_LITLEN_USED: usize = 286;
/// Symbols for offsets
pub(crate) const NUM_OFFSET_USED: usize = 30;
pub(crate) const NUM_LENGTH: usize = NUM_LITLEN_USED - EOB - 1;

/// The extra bits of each length symbol, from 257 on
pub(crate) const LENGTH_EXTRA: [u8; NUM_LENGTH] =
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];

/// For each length minus 3: its symbol minus 257
pub(crate) const LENGTH_SLOT: [u8; 256] = {
    let (mut slots, mut slot, mut at) = ([0; 256], 0, 0);
    while slot < NUM_LENGTH {
        let end = at + (1 << LENGTH_EXTRA[slot]);
        while at < end && at < 256 {
            slots[at] = slot as u8;
            at += 1;
        }
        slot += 1;
    }
    slots[255] = NUM_LENGTH as u8 - 1; // Length 258 has a symbol of its own.
    slots
};

/// The number of extra bits of an offset symbol
#[inline(always)]
pub(crate) const fn offset_extra(symbol: usize) -> u32 {
    (symbol as u32 / 2).saturating_sub(1)
}

/// The symbol of an offset, which is given minus 1
#[inline(always)]
pub(crate) const fn offset_symbol(offset: u32) -> usize {
    let extra = 30 - (offset | 2).leading_zeros(); // all bits but the two highest
    (2 * extra + (offset >> extra)) as usize
}

/// The extra bits of each precode symbol
pub(crate) const PRECODE_EXTRA: [u8; NUM_PRECODE] = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 3, 7];
/// The order in which the lengths of the precode are sent
pub(crate) const PRECODE_ORDER: [u8; NUM_PRECODE] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
