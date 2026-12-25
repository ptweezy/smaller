//! The header of dynamic blocks: the lengths of all codewords, themselves compressed
use super::bits::{BitWriter, Window};
use super::codes::Code;
use super::table::{Table, add_extra};
use super::tables::*;
use super::tokens::{ENTRY, HEAD, NOTHING, OFFSETS};
use super::write::write;
use crate::common::*;

/// More than there can be tokens, and a power of two, so that indices can't be too large
const ROOM: usize = 512;

/// How often each symbol of the precode comes: the lengths themselves, and 16 to 18, which repeat a length. There is
/// some more room, as [`Code::make`] needs it.
type Counts = [u32; 64 + 8];

zeroable! {
    /// A header that is ready to be written
    pub(crate) struct Header {
        /// How many lengths are sent for literals and lengths, for offsets, and for the precode
        sent: [usize; 3],
        code: Code,
        /// The lengths of the precode's codewords as they are sent
        precode_lens: u64,
        /// The symbol where tokens have the number of an entry, and its extra bits where they have those of an offset
        tokens: [[u8; 4]; ROOM + 16],
        count: usize,
    }
}

impl Header {
    /// Prepares the header for two codes, and returns its size in bits, without the 3 bits that every block starts with.
    pub(crate) fn make(&mut self, litlen: &Code, offset: &Code) -> u64 {
        let mut counts = [0; 64 + 8];
        self.count = HEAD;
        for (i, (code, first)) in [(litlen, 0), (offset, OFFSETS)].into_iter().enumerate() {
            let mut at = first;
            for &[start, end, len, _] in code.parts() {
                // The column that no offset has isn't sent.
                let [start, end] = [start, end].map(|symbol| symbol as usize - (symbol as usize > NOTHING) as usize);
                self.put(0, start - at, &mut counts);
                self.put(len as u32, end - start, &mut counts);
                at = end;
            }
            self.sent[i] = at - first;
        }

        let mut bits = self.code.make(&counts, 0..1, !0, MAX_PRE_CODELEN as u32, 0);
        self.precode_lens = 0;
        for &[start, end, len, _] in self.code.parts() {
            for symbol in start..end {
                no_unrolling();
                self.precode_lens |= (len as u64) << (3 * PRECODE_PLACE[symbol as usize % 32]);
            }
        }
        let precodes = (64 - self.precode_lens.leading_zeros() as usize).div_ceil(3).max(4);
        self.sent[2] = precodes;
        bits += (2 * counts[16] + 3 * counts[17] + 7 * counts[18]) as u64;
        bits + 5 + 5 + 4 + 3 * precodes as u64
    }

    /// Adds tokens for `n` codewords of the same length, or for unused symbols if that is 0.
    #[inline(always)]
    fn put(&mut self, len: u32, n: usize, counts: &mut Counts) {
        if n >= 3 + (len != 0) as usize {
            return self.put_many(len, n, counts);
        }
        // Up to 4 that aren't needed get overwritten.
        *self.tokens[self.count % ROOM..].first_chunk_mut().unwrap() = [(len << ENTRY).to_le_bytes(); 4];
        self.count += n;
        counts[len as usize % 64] += n as u32;
    }

    #[inline(never)]
    fn put_many(&mut self, len: u32, n: usize, counts: &mut Counts) {
        let mut left = n;
        if len != 0 {
            self.put(len, 1, counts);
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
            let extra = ((k - least) as u32) << (ENTRY as u8 - EXTRA[PRECODE + symbol as usize]);
            self.tokens[self.count % ROOM] = (symbol << ENTRY | extra).to_le_bytes();
            self.count += 1;
            counts[symbol as usize] += 1;
            left -= k;
        }
        self.put(len, left, counts);
    }

    /// Appends the header. The first entries of the table are used for it.
    pub(crate) fn write(&mut self, table: &mut Table, out: &mut BitWriter, spare: &mut Window) {
        let [litlens, offsets, precodes] = self.sent;
        out.put(((litlens - 257) | (offsets - 1) << 5 | (precodes - 4) << 10) as u64, 14);
        out.put(self.precode_lens, 3 * precodes as u32);
        self.code.write_entries(table);
        add_extra(&mut table[15..NUM_PRECODE], &EXTRA[PRECODE + 15..]);
        *self.tokens[self.count % ROOM..].first_chunk_mut().unwrap() = [((NOTHING as u32) << ENTRY).to_le_bytes(); 2];
        let end = HEAD + (self.count - HEAD).next_multiple_of(3);
        self.tokens[0] = ((end - HEAD) as u32).to_le_bytes();
        write(table, &self.tokens, end, &[], out, spare);
    }
}
