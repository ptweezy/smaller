//! The header of dynamic blocks: the lengths of all codewords, themselves compressed
use super::bits::{BitWriter, Window};
use super::codes::Code;
use super::table::{Table, add_extra};
use super::tables::*;
use super::tokens::{ENTRY, HEAD, LENGTHS, NOTHING, OFFSETS};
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
        // The run of equal lengths that isn't written yet. It can go on from one code to the other.
        let (mut len, mut n) = (0, 0);
        for (i, (code, first)) in [(litlen, 0), (offset, OFFSETS)].into_iter().enumerate() {
            let mut at = first;
            for &[start, end, next, _] in code.parts() {
                // The column that no offset has isn't sent.
                let [start, end] = [start, end].map(|symbol| symbol as usize - (symbol as usize > NOTHING) as usize);
                if next != len || start != at {
                    self.put(len as u32, n, &mut counts);
                    if start != at {
                        self.put_many(0, start - at, &mut counts);
                    }
                    (len, n) = (next, 0);
                }
                n += end - start;
                at = end;
            }
            self.sent[i] = at - first;
        }
        // This can do all that `put` does, which would be written out here once more.
        self.put_many(len as u32, n, &mut counts);

        let mut bits = self.code.make(&counts, 0..1, !0, MAX_PRE_CODELEN as u32, 0);
        (self.precode_lens, self.sent[2]) = (0, 4);
        for &[start, end, len, _] in self.code.parts() {
            for symbol in start..end {
                no_unrolling();
                let place = PRECODE_PLACE[symbol as usize % 32] as usize;
                self.precode_lens |= (len as u64) << (3 * place);
                self.sent[2] = self.sent[2].max(place + 1);
            }
        }
        bits += (2 * counts[16] + 3 * counts[17] + 7 * counts[18]) as u64;
        bits + 5 + 5 + 4 + 3 * self.sent[2] as u64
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
            let extra = ((k - least) as u32) << (ENTRY as u8 - EXTRA[PRECODE - LENGTHS + symbol as usize]);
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
        add_extra(&mut table[15..NUM_PRECODE], &EXTRA[PRECODE - LENGTHS + 15..]);
        *self.tokens[self.count % ROOM..].first_chunk_mut().unwrap() = [((NOTHING as u32) << ENTRY).to_le_bytes(); 2];
        let end = HEAD + (self.count - HEAD).next_multiple_of(3);
        self.tokens[0] = ((end - HEAD) as u32).to_le_bytes();
        write(table, &self.tokens[..end], &[], 0, out, spare);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codewords of the same length are sent with as few symbols as possible, also where the second code begins and beside
    /// the column that isn't sent.
    #[test]
    fn few_symbols() {
        // `most` is how many one symbol can stand for.
        let least = |n: usize, most| if n < 3 { n } else { n.div_ceil(most) };
        let mut header = crate::mem::zeroed::<Header>().unwrap();
        let [mut litlen, mut offset] = [0; 2].map(|_| crate::mem::zeroed::<Code>().unwrap());
        for n in (1..256).step_by(if cfg!(miri) { 50 } else { 1 }) {
            let more = n % 28;
            litlen.set(&[[0, n as u16, 8, 0], [256, 257, 8, 0]]);
            offset.set(&[[288, 290, 8, 0], [291, 292 + more as u16, 8, 0]]);
            header.make(&litlen, &offset);
            let want = 1 + least(n - 1, 6) + least(256 - n, 138) + 1 + least(3 + more, 6);
            assert_eq!(header.count - HEAD, want, "{n} codewords, and {more} more offsets");
        }
    }
}
