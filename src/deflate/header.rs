//! The header of dynamic blocks: the lengths of all codewords, themselves compressed
use super::bits::BitWriter;
use super::codes::{codewords, optimal_lengths};
use super::tables::*;
use crate::common::*;

/// A header that is ready to be written
pub(crate) struct Header {
    /// Its size in bits, without the 3 bits that every block starts with
    pub(crate) size: u32,
    litlen: usize,
    offset: usize,
    precode: usize,
    lens: [u8; NUM_PRECODE],
    /// Symbol | value of the extra bits << 8
    items: [u16; NUM_LITLEN_USED + NUM_OFFSET_USED],
    count: usize,
}

impl Header {
    pub(crate) fn new(litlen: &[u8; NUM_LITLEN], offset: &[u8; NUM_OFFSET]) -> Header {
        // Lengths of 0 at the end aren't sent.
        let used = |lens: &[u8], least: usize| lens.iter().rposition(|&l| l != 0).map_or(least, |i| least.max(i + 1));
        let (litlens, offsets) = (used(litlen, EOB + 1), used(offset, 1));
        let mut lens = [0; NUM_LITLEN_USED + NUM_OFFSET_USED];
        lens[..litlens].copy_from_slice(&litlen[..litlens]);
        lens[litlens..][..offsets].copy_from_slice(&offset[..offsets]);

        let mut h = Header {
            size: 0,
            litlen: litlens,
            offset: offsets,
            precode: 4,
            lens: [0; NUM_PRECODE],
            items: [0; NUM_LITLEN_USED + NUM_OFFSET_USED],
            count: 0,
        };
        let mut counts = [0; NUM_PRECODE];
        for run in lens[..litlens + offsets].chunk_by(|a, b| a == b) {
            let (len, mut left) = (run[0], run.len());
            while left > 0 {
                let (symbol, n, extra) = match (len, left) {
                    (0, 11..) => (18, left.min(138), 11),
                    (0, 3..) => (17, left, 3),
                    (1.., 4..) if left == run.len() => (len, 1, 1), // something to repeat
                    (1.., 3..) if left < run.len() => (16, left.min(6), 3),
                    _ => (len, 1, 1),
                };
                h.items[h.count] = symbol as u16 | ((n - extra) as u16) << 8;
                h.count += 1;
                counts[symbol as usize] += 1;
                left -= n;
            }
        }
        optimal_lengths(&counts, MAX_PRE_CODELEN, &mut h.lens);
        for (i, &symbol) in PRECODE_ORDER.iter().enumerate().skip(4) {
            if h.lens[symbol as usize] != 0 {
                h.precode = i + 1;
            }
        }
        h.size = 5 + 5 + 4 + 3 * h.precode as u32;
        for i in 0..NUM_PRECODE {
            h.size += counts[i] * (h.lens[i] + PRECODE_EXTRA[i]) as u32;
        }
        h
    }

    pub(crate) fn write(&self, out: &mut BitWriter) {
        out.put((self.litlen - 257) as u64, 5);
        out.put((self.offset - 1) as u64, 5);
        out.put((self.precode - 4) as u64, 4);
        for &symbol in &PRECODE_ORDER[..self.precode] {
            out.put(self.lens[symbol as usize] as u64, 3);
        }
        let mut codes = [0; NUM_PRECODE];
        codewords(&self.lens, &mut codes);
        for &item in &self.items[..self.count] {
            let (symbol, extra) = ((item & 0xff) as usize, item >> 8);
            let len = self.lens[symbol] as u32;
            out.put(codes[symbol] as u64 | (extra as u64) << len, len + PRECODE_EXTRA[symbol] as u32);
        }
    }
}
