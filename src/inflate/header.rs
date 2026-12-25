//! Reads which symbols of a block have codes of how many bits.
use super::tables::{entry, fill, uses};
use crate::common::*;
use core::hint::black_box;

/// The most bytes that a header can have
pub(super) const HEADER_MAX: usize = 320;

/// The table for the code length code, indexed by the next 7 bits. In an entry, bits 0–5 are the bits that it uses, including the
/// extra ones, bits 9–12 those of the code, and the others from 16 on the symbol.
pub(super) type PreTable = [u32; 1 << MAX_PRE_CODELEN];
/// Its symbols 16 to 18 get the numbers of others that no block can have.
pub(super) const REPEATS: [usize; 3] = [286, 287, OFFSETS + 30];
/// What the symbols of the code length code stand for: a code length, or with 15 in the second place, the previous one.
/// The other two are how many symbols have it, and which bits after the code are added to that.
static MEANING: [[u8; 4]; 32] = {
    let mut m = [[0, 0, 1, 0]; 32];
    let mut len = 0;
    while len < 16 {
        m[len as usize][0] = len;
        len += 1;
    }
    m[16] = [0, 15, 3, 3];
    m[17] = [0, 0, 3, 7];
    m[18] = [0, 0, 11, 127];
    m
};

/// The offset symbols are numbered from here on, behind those of the litlen code.
pub(super) const OFFSETS: usize = NUM_LITLEN;

/// Where the symbols with codes of n bits start. In a valid block, both of its codes have at most 2^n of them, and up to 7 more
/// are written behind the last one. Those of an invalid one can end up in the next lists, but not behind the last one.
static START: [u16; 17] = {
    let mut start = [0; 17];
    let mut n = 0;
    while n < 16 {
        let most = if n == 0 { 1 << 15 } else { 1 << n };
        let (litlen, offset) = (if most < 286 { most } else { 286 }, if most < 30 { most } else { 30 });
        start[n + 1] = start[n] + litlen + offset + 8;
        n += 1;
    }
    start
};
type Lists = [u16; START[16] as usize];
fn starts() -> &'static [u16; 16] {
    START.first_chunk().unwrap()
}

zeroable! {
    /// The two codes of a block. The symbols are sorted by the length of their codes while the header is read, because
    /// the tables are built in that order.
    #[repr(C, align(64))]
    pub(super) struct Codes {
        /// From `START[n]` on, those with n bits: literals, other litlen symbols, offset symbols
        lists: Lists,
        /// Where each of the three parts ends
        ends: [[u16; 16]; 3],
    }
}

/// The symbols of one code by the number of its bits
#[derive(Clone, Copy)]
pub(super) struct Code<'a> {
    lists: &'a Lists,
    start: &'a [u16; 16],
    /// Where the literals end, and the others start
    others: &'a [u16; 16],
    end: &'a [u16; 16],
}

impl<'a> Code<'a> {
    /// Those with n bits
    #[inline(always)]
    pub(super) fn of_length(&self, n: usize) -> &'a [u16] {
        &self.lists[self.start[n] as usize..self.end[n] as usize]
    }
    /// The two parts of these
    #[inline(always)]
    pub(super) fn literals(&self, n: usize) -> &'a [u16] {
        &self.lists[self.start[n] as usize..self.others[n] as usize]
    }
    /// Where they start, for [`Codes::literal`]
    #[inline(always)]
    pub(super) fn first(&self, n: usize) -> usize {
        self.start[n] as usize
    }
    #[inline(always)]
    pub(super) fn others(&self, n: usize) -> &'a [u16] {
        &self.lists[self.others[n] as usize..self.end[n] as usize]
    }
    #[inline(always)]
    pub(super) fn count(&self, n: usize) -> u32 {
        (self.end[n] - self.start[n]) as u32
    }
    #[inline(always)]
    pub(super) fn num_literals(&self, n: usize) -> u32 {
        (self.others[n] - self.start[n]) as u32
    }
    /// Codes of up to n bits, as 16-bit numbers, are below this.
    #[inline(never)]
    fn end(&self, n: usize) -> u32 {
        let counts = self.start.iter().zip(self.end).map(|(&start, &end)| (end - start) as u32);
        counts.take(black_box(n) + 1).skip(1).fold(0, |sum, count| sum * 2 + count) << (16 - n)
    }
    /// The entry of the symbol whose code starts at the lowest bit of `b`, whatever its length is
    #[cold]
    #[inline(never)]
    pub(super) fn find(&self, b: u64) -> Option<u32> {
        let mut v = 0; // the bits so far - the first code of that length
        // Without the hint, the compiler would repeat this 15 times.
        for n in 1..=black_box(MAX_CODELEN) {
            v = v * 2 + (b >> (n - 1) & 1) as usize;
            let list = self.of_length(n);
            if let Some(&symbol) = list.get(v) {
                return Some(entry(symbol) + uses(n as u32));
            }
            v -= list.len();
        }
        None
    }
    /// Like in zlib, a code is allowed to be incomplete if it has no symbol, or one of one bit.
    fn is_valid(&self) -> bool {
        let end = self.end(MAX_CODELEN);
        end == 1 << 16 || end == 0 || end == 1 << 15 && self.count(1) == 1
    }
}

impl Codes {
    /// The literal in place `i`
    pub(super) fn literal(&self, i: usize) -> u32 {
        self.lists.get(i).map_or(0, |&literal| literal as u32)
    }
    pub(super) fn litlen(&self) -> Code<'_> {
        Code { lists: &self.lists, start: starts(), others: &self.ends[0], end: &self.ends[1] }
    }
    pub(super) fn offset(&self) -> Code<'_> {
        Code { lists: &self.lists, start: &self.ends[1], others: &self.ends[1], end: &self.ends[2] }
    }

    #[cfg(test)]
    /// Sets the number of bits of each symbol. The offset symbols come after `num_litlen` others.
    pub(super) fn set(&mut self, num_litlen: usize, num_symbols: usize, bits: impl Fn(usize) -> usize) {
        self.ends = [*starts(); 3];
        for sym in 0..num_symbols {
            let n = bits(sym);
            let at = self.ends[2][n];
            self.lists[at as usize] = if sym < num_litlen { sym } else { sym - num_litlen + OFFSETS } as u16;
            for ends in &mut self.ends[(sym >= EOB) as usize + (sym >= num_litlen) as usize..] {
                ends[n] = at + 1;
            }
        }
    }

    /// Reads the header from bit `*pos` of `data` on. If the result is false, it is invalid, and `*pos` is behind the bits
    /// that show it. There have to be [`HEADER_MAX`] + 8 readable bytes, or enough zeros behind the end of the input for
    /// `*pos` to end up behind it. `pre` is space for a table.
    #[inline(never)]
    pub(super) fn read(&mut self, pre: &mut PreTable, data: &[u8], pos: &mut u64) -> bool {
        // By symbol of the code length code: 3 * its place in the header, and from bit 6 on its number
        const PLACES: [u16; NUM_PRECODE] = {
            let mut places = [9, 51, 45, 39, 33, 27, 21, 15, 12, 18, 24, 30, 36, 42, 48, 54, 0, 3, 6];
            let mut sym = 0;
            while sym < NUM_PRECODE {
                places[sym] |= (if sym < 16 { sym } else { REPEATS[sym - 16] } as u16) << 6;
                sym += 1;
            }
            places
        };
        let peek = |p: u64| load64(data, (p >> 3) as usize) >> (p & 7);
        let b = peek(*pos);
        let (litlen, offset, num_pre) =
            (257 + (b & 31) as usize, 1 + (b >> 5 & 31) as usize, 4 + (b >> 10 & 15) as usize);
        *pos += 14;
        if litlen > 286 || offset > 30 {
            return false;
        }
        let b = peek(*pos) & ((1 << (3 * num_pre)) - 1); // up to 57 bits
        *pos += 3 * num_pre as u64;
        let mut end = *starts();
        for &x in &PLACES {
            no_unrolling();
            let end = &mut end[(b >> (x & 63)) as usize & 7];
            self.lists[*end as usize] = x >> 6;
            *end += 1;
        }
        let code = Code { lists: &self.lists, start: starts(), others: starts(), end: &end };
        if code.end(MAX_PRE_CODELEN) != 1 << 16 {
            return false;
        }
        fill(pre, code);

        let mut valid = pre[(peek(*pos) & 127) as usize] >> 16 != 16; // There is no previous length yet.
        let (mut b, mut left, mut next) = (peek(*pos), 56 - (*pos & 7) as u32, (*pos >> 3) as usize + 7);
        let (mut sym, mut len) = (0, 0);
        end = *starts();
        // The symbols from `sym` on
        let next_few = |sym: usize| -> [u16; 8] { core::array::from_fn(|i| (sym + i) as u16) };
        // The literals end with the run that has symbol 256 in it.
        let (mut part, mut stop) = (0, EOB + 1);
        'symbols: loop {
            let Some(more) = data.get(next..).and_then(|d| d.first_chunk()) else {
                *pos = 8 * data.len() as u64;
                return false;
            };
            b |= u64::from_le_bytes(*more) << (left & 63);
            next += (63 - (left & 63) as usize) >> 3;
            left |= 56;
            for _ in 0..4 {
                // at most 14 bits each
                let e = pre[b as usize & 127];
                let [new, previous, count, mask] = MEANING[(e >> 16) as usize & 31];
                len = len & previous | new;
                let run = count as usize + ((b >> (e >> 9 & 15)) as u8 & mask) as usize;
                b >>= e & 63;
                left = left.wrapping_sub(e); // Only the lowest 6 bits count.
                let n = (len & 15) as usize;
                let at = end[n] as usize;
                end[n] = (at + run) as u16;
                *self.lists[at..at + 8].first_chunk_mut().unwrap() = next_few(sym);
                sym += run;
                while unlikely(sym >= stop) {
                    // The run can go on in the next part.
                    self.ends[part] = end;
                    self.ends[part][n] -= (sym - if part == 0 { EOB } else { stop }) as u16;
                    valid &= part != 0 || n != 0; // Symbol 256 needs a code.
                    part += 1;
                    if part == 3 {
                        break 'symbols;
                    }
                    stop = litlen;
                    if part == 2 {
                        let at = self.ends[1][n] as usize;
                        *self.lists[at..at + 8].first_chunk_mut().unwrap() = next_few(OFFSETS);
                        sym += OFFSETS - litlen;
                        stop = OFFSETS + offset;
                    }
                }
            }
        }
        let left = left & 63;
        *pos = 8 * next as u64 - left as u64;
        valid && sym == stop && self.litlen().is_valid() && self.offset().is_valid()
    }
}
