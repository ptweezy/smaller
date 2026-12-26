//! The header of dynamic blocks: the lengths of all codewords, themselves compressed
use super::bits::BitWriter;
use super::codes::{Code, Runs};
use super::table::{Table, write_entries};
use super::tables::*;
use super::tokens::{ENTRY, HEAD, OFFSETS};
use super::write::write;
use crate::common::*;
#[cfg(test)]
use crate::mem::{Junk, spoil};
use core::hint::black_box;

/// More than there can be tokens, and a power of two, so that indices can't be too large
const ROOM: usize = 512;

zeroable! {
    /// A header that is ready to be written
    pub(crate) struct Header {
        /// How many lengths are sent for literals and lengths, for offsets, and for the precode
        sent: [usize; 3],
        /// How often each symbol of the precode comes: the lengths themselves, and 16 to 18, which repeat a length
        counts: [u32; 32],
        pub(crate) code: Code,
        /// The lengths of the precode's codewords as they are sent
        precode_lens: u64,
        /// The symbol where tokens have the number of an entry, and its extra bits where they have those of an offset
        tokens: [[u8; 4]; ROOM],
        count: usize,
    }
}

impl Header {
    /// Puts junk into all that earlier blocks may have changed. Nobody writes the second and third token.
    #[cfg(test)]
    pub(crate) fn spoil(&mut self, junk: &mut Junk) {
        spoil(self, junk);
        self.tokens[1..HEAD].fill([0; 4]);
    }

    /// Prepares the header for two codes, and returns its size in bits, without the 3 bits that every block starts with.
    pub(crate) fn make(&mut self, runs: &mut Runs, litlen: &Code, offset: &Code) -> u64 {
        black_box(&mut self.counts[..]).fill(0);
        self.count = HEAD;
        // The run of equal lengths that isn't written yet. It can go on from one code to the other.
        let (mut len, mut n) = (0, 0);
        for (i, (code, first)) in [(litlen, 0), (offset, OFFSETS)].into_iter().enumerate() {
            let mut at = first;
            for &[start, end, next, _] in code.parts() {
                let [start, end] = [start, end].map(|symbol| symbol as usize);
                if next != len || start != at {
                    self.put(len, n);
                    self.put(0, start - at);
                    (len, n) = (next, 0);
                }
                n += end - start;
                at = end;
            }
            self.sent[i] = at - first;
        }
        self.put(len, n);

        let mut bits = self.code.make(runs, &self.counts, [PRECODE as u32, MAX_PRE_CODELEN as u32], false);
        (self.precode_lens, self.sent[2]) = (0, 4);
        for &[start, end, len, _] in self.code.parts() {
            for symbol in start..end {
                no_unrolling();
                let place = PRECODE_PLACE[symbol as usize % 32] as usize;
                self.precode_lens |= (len as u64) << (3 * place);
                self.sent[2] = self.sent[2].max(place + 1);
            }
        }
        let counts = &self.counts;
        bits += (2 * counts[16] + 3 * counts[17] + 7 * counts[18]) as u64;
        bits + 5 + 5 + 4 + 3 * self.sent[2] as u64
    }

    /// Adds tokens for `n` codewords of the same length, or for unused symbols if that is 0.
    #[inline(never)]
    fn put(&mut self, len: u32, n: usize) {
        let mut left = n;
        while left != 0 {
            // This also keeps the compiler from writing down one loop for 0 and one for all other lengths.
            let len = black_box(len);
            let (mut symbol, mut extra, mut k) = (len, 0, 1);
            // The first codeword of a length can't be a repeated one.
            if left >= 3 && (len == 0 || left != n) {
                // What repeats it, how many extra bits that has, and how many codewords it can stand for
                let [repeat, bits, most, _] = u32::to_le_bytes(match left {
                    _ if len != 0 => 16 | 2 << 8 | 6 << 16,
                    11.. => 18 | 7 << 8 | 138 << 16,
                    _ => 17 | 3 << 8 | 10 << 16,
                });
                symbol = repeat as u32;
                // Two that are left over cost more than another symbol, which takes three.
                k = left.min(most as usize) - (left == most as usize + 2) as usize;
                // The extra bits are all ones for the most.
                extra = (k as u32).wrapping_sub(most as u32 + 1) << (ENTRY - bits as u32) & 0xffff;
            }
            self.tokens[self.count % ROOM] = ((PRECODE as u32 + symbol) << ENTRY | extra).to_le_bytes();
            self.count += 1;
            self.counts[symbol as usize % 32] += 1;
            left -= k;
        }
    }

    /// Appends the header. The first entries for matches in the table are used for it.
    pub(crate) fn write(&mut self, table: &mut Table, out: &mut BitWriter) {
        let [litlens, offsets, precodes] = self.sent;
        out.put(((litlens - 257) | (offsets - 1) << 5 | (precodes - 4) << 10) as u64, 14);
        out.put(self.precode_lens, 3 * precodes as u32);
        write_entries(table, self.code.parts());
        self.tokens[0] = ((self.count - HEAD) as u32).to_le_bytes();
        write(table, &self.tokens[..self.count % ROOM], &[], out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codewords of the same length are sent with as few symbols as possible, also where the second code begins.
    #[test]
    fn few_symbols() {
        // `most` is how many one symbol can stand for.
        let least = |n: usize, most| if n < 3 { n } else { n.div_ceil(most) };
        let (mut header, mut runs) = (crate::mem::zeroed::<Header>().unwrap(), crate::mem::zeroed::<Runs>().unwrap());
        let [mut litlen, mut offset] = [0; 2].map(|_| crate::mem::zeroed::<Code>().unwrap());
        for n in (1..256).step_by(if cfg!(miri) { 50 } else { 1 }) {
            let more = n % 28;
            litlen.set(&[[0, n as u32, 8, 0], [256, 257, 8, 0]]);
            offset.set(&[[288, 291 + more as u32, 8, 0]]);
            header.make(&mut runs, &litlen, &offset);
            let want = 1 + least(n - 1, 6) + least(256 - n, 138) + 1 + least(3 + more, 6);
            assert_eq!(header.count - HEAD, want, "{n} codewords, and {more} more offsets");
        }
    }
}
