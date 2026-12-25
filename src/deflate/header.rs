//! The header of dynamic blocks: the lengths of all codewords, themselves compressed
use super::bits::{BitWriter, Window};
use super::codes::Code;
use super::counts::extra_bits;
use super::simd::equal;
use super::table::Table;
use super::tables::*;
use super::tokens::{ENTRY, HEAD, NOTHING, put_literals};
use super::write::write;
use crate::common::*;

/// More than there can be of anything, so that indices can't be too large
const ROOM: usize = 512;
/// One bit for each length
type Mask = [u64; SYMBOLS / 64];

zeroable! {
    /// A header that is ready to be written
    pub(crate) struct Header {
        /// How many lengths are sent for literals and lengths, for offsets, and for the precode
        sent: [usize; 3],
        /// The lengths of all codewords
        lens: [u8; ROOM + 8],
        code: Code,
        /// The lengths of the precode's codewords as they are sent
        precode_lens: u64,
        /// The symbol where tokens have the number of an entry, and its extra bits where they have those of an offset
        tokens: [[u8; 4]; ROOM + 16],
        count: usize,
    }
}

/// The first position from `from` on whose bit is set, or where the mask ends
fn next(mask: &Mask, from: usize) -> usize {
    let (mut i, mut rest) = (from / 64, !0 << (from % 64));
    while let Some(word) = mask.get(i) {
        if word & rest != 0 {
            return 64 * i + (word & rest).trailing_zeros() as usize;
        }
        (i, rest) = (i + 1, !0);
    }
    64 * i
}

impl Header {
    /// Prepares the header for two codes, and returns its size in bits, without the 3 bits that every block starts with.
    pub(crate) fn make(&mut self, litlen: &Code, offset: &Code) -> u64 {
        // The end of the block, symbol 256, is always there.
        let (litlens, column) = (litlen.last_symbol() + 1, offset.last_symbol());
        let offsets = column + (column <= 2) as usize;
        let (n, lens) = (litlens + offsets, &mut self.lens);
        lens[..NUM_LITLEN].copy_from_slice(&litlen.lengths()[..NUM_LITLEN]);
        // Column 2 doesn't exist.
        lens[litlens..][..COLUMNS].copy_from_slice(&offset.lengths()[..COLUMNS]);
        lens[litlens + 2..][..COLUMNS].copy_from_slice(&offset.lengths()[3..][..COLUMNS]);
        lens[n] = 0xff;

        // Which lengths are the same as the next one, and at which of those it's worth to stop: where there are at least
        // three zeros in a row, or something else that comes three more times
        let (mut same, mut runs, mut ends): ([u64; 6], Mask, Mask) = Default::default();
        let words = (n / 64 + 1).min(SYMBOLS / 64);
        for i in 0..words {
            same[i] = equal(lens[64 * i..].first_chunk().unwrap(), lens[64 * i + 1..].first_chunk().unwrap());
        }
        for i in 0..words {
            let zero = equal(lens[64 * i..].first_chunk().unwrap(), &[0; 64]);
            let after = |k: u32| same[i] >> k | same[i + 1] << (64 - k);
            (runs[i], ends[i]) = (same[i] & after(1) & (zero | after(2)), !same[i]);
        }
        let mut counts = [0u32; 32];
        for (count, (a, b)) in counts.iter_mut().zip(litlen.sizes.iter().zip(&offset.sizes)) {
            *count = (a + b) as u32;
        }
        counts[0] = (n - litlen.used() - offset.used()) as u32;
        self.count = HEAD;
        let mut at = 0;
        while at < n {
            let start = next(&runs, at).min(n);
            // The lengths before the run
            while at < start {
                put_literals(&mut self.tokens, self.count, self.lens[at % ROOM..].first_chunk().unwrap());
                self.count += (start - at).min(8);
                at += (start - at).min(8);
            }
            if start == n {
                break;
            }
            let len = self.lens[start % ROOM];
            let mut left = next(&ends, start) + 1 - start;
            at += left;
            if len != 0 {
                self.push(len as u32, 0);
                left -= 1;
            }
            while left >= 3 {
                let (symbol, least, most) = match (len, left) {
                    (1.., _) => (16, 3, 6),
                    (0, 11..) => (18, 11, 138),
                    _ => (17, 3, 10),
                };
                // Two that are left over cost more than another symbol, which takes three.
                let k = left.min(most) - (left == most + 2) as usize;
                self.push(symbol, ((k - least) as u32) << (ENTRY as u8 - EXTRA[PRECODE + symbol as usize]));
                counts[symbol as usize] += 1;
                counts[len as usize % 16] -= k as u32;
                left -= k;
            }
            at -= left;
        }

        let mut bits = self.code.make(counts.as_chunks().0, MAX_PRE_CODELEN as u32, 0, 0);
        self.precode_lens = 0;
        for (&len, place) in self.code.lengths().iter().zip(PRECODE_PLACE) {
            no_unrolling();
            self.precode_lens |= (len as u64) << (3 * place);
        }
        let precodes = (64 - self.precode_lens.leading_zeros() as usize).div_ceil(3).max(4);
        self.sent = [litlens, offsets, precodes];
        bits += extra_bits(&counts[16..], &EXTRA[PRECODE + 16..]);
        bits + 5 + 5 + 4 + 3 * precodes as u64
    }

    #[inline(always)]
    fn push(&mut self, symbol: u32, extra: u32) {
        self.tokens[self.count % ROOM] = (symbol << ENTRY | extra).to_le_bytes();
        self.count += 1;
    }

    /// Appends the header. The first entries of the table are used for it.
    pub(crate) fn write(&mut self, table: &mut Table, out: &mut BitWriter, spare: &mut Window) {
        let [litlens, offsets, precodes] = self.sent;
        out.put(((litlens - 257) | (offsets - 1) << 5 | (precodes - 4) << 10) as u64, 14);
        out.put(self.precode_lens, 3 * precodes as u32);
        self.code.write_entries(table, 0, &EXTRA[PRECODE..]);
        table[NOTHING] = 0;
        for _ in 0..2 {
            self.push(NOTHING as u32, 0);
        }
        let end = HEAD + (self.count - HEAD) / 3 * 3;
        self.tokens[0] = ((end - HEAD) as u32).to_le_bytes();
        write(table, &self.tokens, end, &[], out, spare);
    }
}
