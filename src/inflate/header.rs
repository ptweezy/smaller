//! Reads which symbols of a block have codes of how many bits.
use super::tables::{Info, OFFSETS, fill, set_info, uses};
use crate::common::*;
use core::hint::black_box;

/// The most bytes that a header can have
pub(super) const HEADER_MAX: usize = 320;

/// The table for the code length code, indexed by the next 7 bits. The bytes of an entry are the bits that it uses,
/// including the extra ones, the bits of the code, and the symbol.
pub(super) type PreTable = [u32; 1 << MAX_PRE_CODELEN];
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

/// Places for the symbols with codes of one length: all of them, and what is written too much behind the last one
const PLACES: usize = 328;
/// Where the symbols with codes of n bits start
static START: [u16; 16] = {
    let mut start = [0; 16];
    let mut n = 0;
    while n < 16 {
        start[n] = (n * PLACES) as u16;
        n += 1;
    }
    start
};

zeroable! {
    /// The two codes of a block. The symbols are sorted by the length of their codes while the header is read, because
    /// the tables are built in that order.
    #[repr(C, align(64))]
    pub(super) struct Codes {
        /// From `START[n]` on, those with n bits: literals, other litlen symbols, offset symbols. They are table entries
        /// already, but without n.
        lists: [u32; 16 * PLACES],
        /// Where each of the three parts ends
        ends: [[u16; 16]; 3],
        /// These entries by symbol
        info: Info,
    }
}

/// The symbols of one code by the number of its bits
#[derive(Clone, Copy)]
pub(super) struct Code<'a> {
    lists: &'a [u32; 16 * PLACES],
    start: &'a [u16; 16],
    end: &'a [u16; 16],
}

impl<'a> Code<'a> {
    /// The entries of those with n bits
    #[inline(always)]
    pub(super) fn of_length(&self, n: usize) -> &'a [u32] {
        &self.lists[self.start[n] as usize..self.end[n] as usize]
    }
    #[inline(always)]
    pub(super) fn count(&self, n: usize) -> u32 {
        (self.end[n] - self.start[n]) as u32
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
            if let Some(e) = list.get(v) {
                return Some(e + uses(n as u32));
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
    /// The litlen code, or with `literals`, only its literals
    pub(super) fn litlen(&self, literals: bool) -> Code<'_> {
        Code { lists: &self.lists, start: &START, end: &self.ends[!literals as usize] }
    }
    pub(super) fn offset(&self) -> Code<'_> {
        Code { lists: &self.lists, start: &self.ends[1], end: &self.ends[2] }
    }

    /// The codes of a static block
    pub(super) fn set_static(&mut self) {
        self.set(NUM_LITLEN, NUM_LITLEN + NUM_OFFSET, |sym| match sym {
            0..144 | 280..288 => 8,
            144..256 => 9,
            256..280 => 7,
            _ => 5,
        });
    }

    /// Sets the number of bits of each symbol. The offset symbols come after `num_litlen` others.
    pub(super) fn set(&mut self, num_litlen: usize, num_symbols: usize, bits: impl Fn(usize) -> usize) {
        set_info(&mut self.info);
        self.ends = [START; 3];
        for sym in 0..num_symbols {
            let n = bits(sym);
            let at = self.ends[2][n];
            self.lists[at as usize] = self.info[if sym < num_litlen { sym } else { sym - num_litlen + OFFSETS }];
            for ends in &mut self.ends[(sym >= EOB) as usize + (sym >= num_litlen) as usize..] {
                ends[n] = at + 1;
            }
        }
    }

    /// Reads the header from bit `*pos` of `data` on. If the result is false, it is invalid, and `*pos` is behind the bits
    /// that show it. There have to be [`HEADER_MAX`] + 8 readable bytes, or enough zeros behind the end of the input for
    /// `*pos` to end up behind it.
    #[inline(never)]
    pub(super) fn read(&mut self, pre: &mut PreTable, data: &[u8], pos: &mut u64) -> bool {
        // By symbol of the code length code: 3 * its place in the header, and 256 * its number of extra bits
        const SYMBOLS: [u16; NUM_PRECODE] =
            [9, 51, 45, 39, 33, 27, 21, 15, 12, 18, 24, 30, 36, 42, 48, 54, 2 << 8, 3 << 8 | 3, 7 << 8 | 6];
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
        let mut end = START;
        // Without the hint, the compiler would repeat this code 19 times.
        for (sym, &x) in SYMBOLS.iter().enumerate().take(black_box(NUM_PRECODE)) {
            let end = &mut end[(b >> (x & 63)) as usize & 7];
            self.lists[*end as usize] = (sym as u32) << 16 | x as u32 >> 8;
            *end += 1;
        }
        let code = Code { lists: &self.lists, start: &START, end: &end };
        if code.end(MAX_PRE_CODELEN) != 1 << 16 {
            return false;
        }
        fill(pre, code, 0x101, 0);

        if self.info[0] == 0 {
            set_info(&mut self.info);
        }
        let mut valid = pre[(peek(*pos) & 127) as usize] >> 16 != 16; // There is no previous length yet.
        let (mut b, mut left, mut next) = (peek(*pos), 56 - (*pos & 7) as u32, (*pos >> 3) as usize + 7);
        let (mut sym, mut len) = (0, 0);
        end = START;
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
                let run = count as usize + ((b >> (e >> 8 & 63)) as u8 & mask) as usize;
                b >>= e & 63;
                left = left.wrapping_sub(e); // Only the lowest 6 bits count.
                let n = (len & 15) as usize;
                let at = end[n] as usize;
                end[n] = (at + run) as u16;
                let some: [u32; 8] = *self.info[sym & 511..].first_chunk().unwrap();
                *self.lists[at..at + 8].first_chunk_mut().unwrap() = some;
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
                        let some: [u32; 8] = *self.info[OFFSETS..].first_chunk().unwrap();
                        *self.lists[at..at + 8].first_chunk_mut().unwrap() = some;
                        sym += OFFSETS - litlen;
                        stop = OFFSETS + offset;
                    }
                }
            }
        }
        let left = left & 63;
        *pos = 8 * next as u64 - left as u64;
        valid && sym == stop && self.litlen(false).is_valid() && self.offset().is_valid()
    }
}
