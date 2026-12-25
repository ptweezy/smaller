//! The decoding tables of a block, and how to build them from its code lengths.
//!
//! # `litlen`
//!
//! It is indexed by the next [`LITLEN_BITS`] bits of the input. One entry holds up to two symbols: one or two literals, a
//! length, or a literal and a length.
//!
//! | Bits  | Contents |
//! |-------|----------|
//! | 0–5   | the input bits that it uses, including the extra bits of a length. The offset code or the next entry starts there |
//! | 6–7   | the number of literals, or 3 = [`SPECIAL`] |
//! | 8     | [`NO_OFFSET`]: there is no length, so no offset code follows |
//! | 9–12  | the same as bits 0–5 |
//! | 13    | [`LONG`]: the index doesn't tell enough. Bits 0–12 then say that no bits were used, so that a lane stays where it is |
//! | 16–23 | the first literal |
//! | 24–31 | the second literal, or the length |
//!
//! `SPECIAL` entries are:
//! - with `NO_OFFSET`: the end of the block, or with `LONG` as well, a code that is longer than the index or invalid
//!   ([`UNKNOWN`]).
//! - without it: a length over [`SHORT_MATCH`], with the length - 3 in bits 24–31. (So the number of bytes is always bits
//!   6–7 plus bits 24–31, if there is an offset.) With `LONG`, some of its extra bits weren't in the index. Then bits
//!   19–21 say how many were, bits 16–18 how many are missing (the higher ones, right behind the index), and bits 24–31 are
//!   the length - 3 without those.
//!
//! # `step_bits`
//!
//! The input bits that a litlen entry and the offset after it use together. It is indexed by bits 8–12 of the entry (the
//! row), and the 8 bits that follow the entry in the input. It is 0 if the entry or the offset code is too long for the
//! tables or invalid.
//!
//! # Offsets
//!
//! These are indexed by the next [`OFFSET_BITS`] bits of the input:
//! - `offset_info`, for the loop that decodes one position at a time. Bits 0–5: bits used by the code and its extra bits,
//!   8–13: bits used by the code, 16–31: base, 48–63: mask for the extra bits. 0 for long and invalid codes.
//! - `offset_x`, for the SIMD replay: see [`offset_x`]. [`OFFSET_LONG`] for long and invalid codes. The second half is for
//!   entries with `NO_OFFSET`, which get a harmless offset without a branch: 0 bits, [`DUMMY_OFFSET`].
//! - `offset_sym`: the symbol. By symbol, `offset_shape` then has the bits used (0–4), the number of extra bits (8–12), and
//!   the two bits in front of them which make them the offset - 1 (30–31).
use crate::common::*;

pub(super) const LITLEN_BITS: usize = 12;
pub(super) const OFFSET_BITS: usize = 8;
pub(super) const SPECIAL: u32 = 3 << 6;
pub(super) const NO_OFFSET: u32 = 1 << 8;
pub(super) const LONG: u32 = 1 << 13;
pub(super) const UNKNOWN: u32 = SPECIAL | NO_OFFSET | LONG;
/// The part of an entry that is the row of `step_bits`
#[allow(dead_code)] // until the lanes are there
pub(super) const ROW: u32 = 0x1f00;
pub(super) const SHORT_MATCH: usize = 32;
/// Where an entry without an offset copies from
pub(super) const DUMMY_OFFSET: usize = 1024;
/// In `offset_x`: the code is too long, or invalid. In the bits used, that is more than any other has.
pub(super) const OFFSET_LONG: u32 = 0x20;
/// The most bits that a step can use: a length and its extra bits, an offset and its extra bits
#[allow(dead_code)] // until the lanes are there
pub(super) const STEP_BITS_MAX: u32 = 15 + 5 + 15 + 13;

/// The entry's fields for the number of bits
const fn uses(bits: u32) -> u32 {
    bits | bits << 9
}

/// The lengths - 3 of the symbols from 257 on, and their extra bits
pub(super) static LENGTH_BASE: [u8; 29] =
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 255];
pub(super) static LENGTH_EXTRA: [u8; 29] =
    [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];

/// The number of extra bits of an offset symbol
const fn offset_extra(sym: u32) -> u32 {
    if sym < 4 { 0 } else { sym / 2 - 1 }
}
/// The two highest bits of the offset - 1, which the extra bits follow
const fn offset_top(sym: u32) -> u32 {
    if sym < 4 { sym } else { 2 | sym & 1 }
}
const fn offset_base(sym: u32) -> u32 {
    (offset_top(sym) << offset_extra(sym)) + 1
}

/// How SIMD code gets an offset from the input that starts at its code: with 32-bit shifts,
/// `(input << (32 - total)) >> (32 - extra) + base`. Bits 0–7 and 8–15 are what the CPU's shift instructions need for
/// that, and 16–31 the base. On ARM, bits 0–7 are the bits used, because the lanes take them from here, too.
pub(super) const fn offset_x(base: u32, total: u32, extra: u32) -> u32 {
    if cfg!(target_arch = "aarch64") {
        // NEON shifts to the right by negative numbers.
        total | (extra + 224) << 8 | base << 16
    } else {
        (32 - total) | (32 - extra) << 8 | base << 16
    }
}

/// A code in its canonical order. It is only needed for building the tables, and for codes that are longer than an index.
#[repr(C)]
pub(super) struct Canonical {
    /// The codes of up to n bits, as 16-bit numbers, are below `limit[n]`.
    limit: [u32; MAX_CODELEN + 1],
    /// `sorted[first[n] + code]` is the symbol of a code of n bits.
    first: [i32; MAX_CODELEN + 1],
    count: [u16; MAX_CODELEN + 1],
    /// The symbols by code length; one more place for those that aren't used
    sorted: [u16; NUM_LITLEN + 1],
}

zeroable! {
    /// Everything that the decoders need to know about a block
    #[repr(C, align(64))]
    pub(super) struct Tables {
        pub(super) litlen: [u32; 1 << LITLEN_BITS],
        pub(super) step_bits: [u8; 32 << OFFSET_BITS],
        pub(super) offset_x: [u32; 2 << OFFSET_BITS],
        pub(super) offset_info: [u64; 1 << OFFSET_BITS],
        pub(super) offset_sym: [u8; 1 << OFFSET_BITS],
        pub(super) offset_shape: [u32; NUM_OFFSET],
        litlen_code: Canonical,
        offset_code: Canonical,
        /// Bits per symbol * 1024 that a compressor expected when it made the code: every code of n bits is right for a symbol
        /// that comes up once in 2^n.
        pub(super) symbol_bits: u32,
        /// What at least 3/4 of the litlen entries have in common in bits 0–8, or 0
        pub(super) flat: u32,
        /// More than a few matches are longer than [`SHORT_MATCH`].
        pub(super) long_matches: bool,
        /// Decoding in several places at once may work.
        pub(super) lanes_fit: bool,
        second: [u32; 1 << LITLEN_BITS],
    }
}
zeroable! { @check Canonical { limit: [u32; 16], first: [i32; 16], count: [u16; 16], sorted: [u16; 289] } }

/// The next code of n bits after `code`, both with their bits reversed. (After the last one, the result is meaningless.)
#[inline(always)]
fn next_reversed(code: u32, n: usize) -> u32 {
    let zeros = !code & ((1 << n) - 1);
    let bit = 1 << (31 - (zeros | 1).leading_zeros());
    code & (bit - 1) | bit
}
/// The lowest n bits in reverse order
#[inline(always)]
fn reverse(v: u32, n: usize) -> u32 {
    (v as u16).reverse_bits() as u32 >> (16 - n)
}

impl Canonical {
    /// Counts and sorts the symbols of a code. Returns false if it is invalid. Like in zlib, a code is allowed to be
    /// incomplete if it has no symbol, or one of one bit.
    fn sort(&mut self, lens: &[u8]) -> bool {
        let mut next = [0u16; MAX_CODELEN + 1];
        let (mut total, mut max, mut code) = (0, 0, 0);

        self.count = [0; MAX_CODELEN + 1];
        for &n in lens {
            self.count[n as usize & 15] += 1;
        }
        self.count[0] = 0;
        for n in 1..=MAX_CODELEN {
            let count = self.count[n] as u32;
            next[n] = total as u16;
            self.first[n] = total as i32 - code as i32;
            total += count;
            code += count;
            if code > 1 << n {
                return false;
            }
            self.limit[n] = code << (16 - n);
            code <<= 1;
            if count != 0 {
                max = n;
            }
        }
        if self.limit[MAX_CODELEN] != 1 << 16 && max > 1 {
            return false;
        }
        next[0] = NUM_LITLEN as u16; // The unused symbols all go there.
        for (i, &n) in lens.iter().enumerate() {
            let next = &mut next[n as usize & 15];
            self.sorted[*next as usize] = i as u16;
            *next += (n != 0) as u16;
        }
        true
    }

    /// The symbol whose code starts at the lowest bit of `bits`, and the code's length
    #[inline(never)]
    pub(super) fn decode(&self, bits: u64) -> Option<(usize, u32)> {
        let v = (bits as u16).reverse_bits() as u32;
        let n = (1..=MAX_CODELEN).find(|&n| v < self.limit[n])?;
        Some((self.sorted[(self.first[n] + (v >> (16 - n)) as i32) as usize] as usize, n as u32))
    }

    /// The symbols with codes of n bits, and the first code, with its bits reversed
    fn symbols(&self, n: usize) -> (&[u16], u32) {
        let first = self.limit[n - 1] >> (16 - n);
        let start = (self.first[n] + first as i32) as usize;
        (&self.sorted[start..start + self.count[n] as usize], reverse(first, n))
    }
}

/// What the input at some place stands for: up to two literals, up to one and a match, or the end of the block
pub(super) struct Step {
    pub(super) literals: [u8; 2],
    pub(super) num_literals: usize,
    /// 0 if there is no match
    pub(super) len: usize,
    pub(super) offset: usize,
    /// The bits that all of it uses
    pub(super) bits: u32,
    pub(super) end: bool,
}

impl Tables {
    /// Builds the tables. `litlen` and `offset` are the code lengths. Returns false if a code is invalid.
    pub(super) fn build(&mut self, litlen: &[u8], offset: &[u8]) -> bool {
        if !self.offset_code.sort(offset) || !self.litlen_code.sort(litlen) {
            return false;
        }
        self.build_offset();
        self.build_litlen();
        self.set_expectations(litlen, offset);
        self.flat = self.find_flat();
        // If a length and an offset have codes of one bit, most tokens are probably the same.
        self.lanes_fit = self.flat == 0 && !(self.litlen_code.count[1] != 0 && self.offset_code.count[1] != 0);
        true
    }

    /// Decodes the step that starts at the lowest bit of `b`, which needs [`STEP_BITS_MAX`] bits. Codes can be of any
    /// length. If one is invalid, the result is the number of bits in front of it.
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        let e = self.litlen[b as usize & ((1 << LITLEN_BITS) - 1)];
        let mut s = Step {
            literals: [(e >> 16) as u8, (e >> 24) as u8],
            num_literals: 0,
            len: 0,
            offset: 0,
            bits: 0,
            end: false,
        };

        if e & UNKNOWN == UNKNOWN {
            let (sym, n) = self.litlen_code.decode(b).ok_or(0u32)?;
            s.bits = n;
            if sym <= EOB {
                s.end = sym == EOB;
                s.num_literals = (sym < EOB) as usize;
                s.literals[0] = sym as u8;
                return Ok(s);
            }
            let x = *LENGTH_EXTRA.get(sym - EOB - 1).ok_or(0u32)? as u32;
            s.len = LENGTH_BASE[sym - EOB - 1] as usize + (b >> n & ((1 << x) - 1)) as usize + MIN_MATCH;
            s.bits += x;
        } else {
            let special = e & SPECIAL == SPECIAL;
            s.bits = e & 63;
            s.num_literals = if special { 0 } else { (e >> 6 & 3) as usize };
            if e & NO_OFFSET != 0 {
                s.end = special;
                return Ok(s);
            }
            s.len = (e >> 24) as usize + if special { MIN_MATCH } else { 0 };
            if e & LONG != 0 {
                let (missing, known) = (e >> 16 & 7, e >> 19 & 7);
                s.len += ((b >> LITLEN_BITS & ((1 << missing) - 1)) << known) as usize;
                s.bits = LITLEN_BITS as u32 + missing;
            }
        }
        let b = b >> s.bits;
        let mut o = self.offset_info[b as u8 as usize];
        if o == 0 {
            let (sym, n) = self.offset_code.decode(b).ok_or(s.bits)?;
            if sym >= 30 {
                return Err(s.bits);
            }
            o = offset_info(sym as u32, n);
        }
        s.offset = (o >> 16 & 0xffff) as usize + (b >> (o >> 8 & 63) & o >> 48) as usize;
        s.bits += o as u32 & 63;
        Ok(s)
    }

    fn build_offset(&mut self) {
        self.offset_sym.fill(0);
        self.offset_info.fill(0);
        self.offset_x[..1 << OFFSET_BITS].fill(OFFSET_LONG);
        self.offset_x[1 << OFFSET_BITS..].fill(offset_x(DUMMY_OFFSET as u32, 0, 0));
        let mut bits = [0u8; 1 << OFFSET_BITS];
        for n in 1..=OFFSET_BITS {
            let (symbols, mut code) = self.offset_code.symbols(n);
            for &sym in symbols {
                let sym = sym as u32;
                if sym < 30 {
                    let x = offset_extra(sym);
                    let total = n as u32 + x;
                    self.offset_shape[sym as usize] = total | x << 8 | offset_top(sym) << 30;
                    for i in (code as usize..1 << OFFSET_BITS).step_by(1 << n) {
                        bits[i] = total as u8;
                        self.offset_sym[i] = sym as u8;
                        self.offset_info[i] = offset_info(sym, n as u32);
                        self.offset_x[i] = offset_x(offset_base(sym), total, x);
                    }
                }
                code = next_reversed(code, n);
            }
        }
        for (i, row) in self.step_bits.as_chunks_mut::<{ 1 << OFFSET_BITS }>().0.iter_mut().enumerate() {
            let used = (i / 2) as u8;
            if i % 2 != 0 || used == 0 {
                row.fill(used); // NO_OFFSET, or a code that is too long
            } else {
                for (r, b) in row.iter_mut().zip(bits) {
                    *r = if b != 0 { b + used } else { 0 };
                }
            }
        }
    }

    /// Builds the litlen table.
    ///
    /// A literal of n bits leaves `LITLEN_BITS` - n for a second symbol. The entries for all literals of that length need the
    /// same table of second symbols, just with their own literal added. That table has `LITLEN_BITS` - n index bits, so
    /// going through the literals from long to short, it doubles with every step.
    fn build_litlen(&mut self) {
        const BITS: usize = LITLEN_BITS;
        const NONE: u32 = 1 << 6 | NO_OFFSET;
        let Tables { litlen: table, second, litlen_code: c, .. } = self;

        // The codes that don't fit in the index are the last ones.
        let first_long = c.limit[BITS] >> (16 - BITS);
        let mut i = reverse(first_long, BITS);
        for _ in first_long..1 << BITS {
            table[i as usize] = UNKNOWN;
            i = next_reversed(i, BITS);
        }

        // The lengths, and the end of the block
        for n in 1..=BITS {
            let (symbols, mut code) = c.symbols(n);
            for &sym in symbols {
                let sym = sym as usize;
                if sym >= EOB {
                    for i in (code as usize..1 << BITS).step_by(1 << n) {
                        table[i] = single_entry(sym, n as u32, (i >> n) as u32);
                    }
                }
                code = next_reversed(code, n);
            }
        }

        // The literals. `second` has `left` index bits.
        second[0] = NONE;
        for left in 0..BITS {
            if left > 0 {
                let half = 1 << (left - 1);
                second.copy_within(..half, half);
                let (symbols, mut code) = c.symbols(left);
                for &sym in symbols.iter().take_while(|&&sym| (sym as usize) < EOB) {
                    second[code as usize] = 2 << 6 | NO_OFFSET | (sym as u32) << 24 | uses(left as u32);
                    code = next_reversed(code, left);
                }
                // The lengths that use exactly this many bits, with their extra bits
                for n in left.saturating_sub(5).max(1)..=left {
                    let (symbols, mut code) = c.symbols(n);
                    for &sym in symbols {
                        let sym = sym as usize;
                        if (EOB + 1..=285).contains(&sym) && LENGTH_EXTRA[sym - EOB - 1] as usize == left - n {
                            for v in 0..1 << (left - n) {
                                let len = LENGTH_BASE[sym - EOB - 1] as usize + v + MIN_MATCH;
                                if len <= SHORT_MATCH {
                                    second[code as usize | v << n] = 1 << 6 | (len as u32) << 24 | uses(left as u32);
                                }
                            }
                        }
                        code = next_reversed(code, n);
                    }
                }
            }
            let n = BITS - left;
            let (symbols, mut code) = c.symbols(n);
            for &sym in symbols.iter().take_while(|&&sym| (sym as usize) < EOB) {
                let add = (sym as u32) << 16 | uses(n as u32);
                for (e, s) in table[code as usize..].iter_mut().step_by(1 << n).zip(&second[..1 << left]) {
                    *e = s + add;
                }
                code = next_reversed(code, n);
            }
        }
    }

    /// Finds out whether at least 3/4 of the entries are literals with the same number of bits.
    fn find_flat(&self) -> u32 {
        for n in 1..=LITLEN_BITS {
            if (self.litlen_code.count[n] as u32) < 3 << n >> 2 {
                continue;
            }
            let literals = self.litlen_code.symbols(n).0.iter().filter(|&&s| (s as usize) < EOB).count() as u32;
            // An entry has two of them if there is room.
            let k = if 2 * n <= LITLEN_BITS { 2 } else { 1 };
            let mut share = literals << (16 - n);
            if k == 2 {
                share = (share as u64 * share as u64 >> 16) as u32;
            }
            return if share < 3 << 14 { 0 } else { k * n as u32 | k << 6 | NO_OFFSET };
        }
        0
    }

    fn set_expectations(&mut self, litlen: &[u8], offset: &[u8]) {
        // All shares are times 2^15.
        let share = |n: u8| if n != 0 { 1 << 15 >> n } else { 0 };
        let (mut bits, mut matches, mut long, mut offset_bits) = (0, 0, 0, 0);

        for (i, &n) in litlen.iter().enumerate() {
            let share: u32 = share(n);
            bits += share * n as u32;
            if i > EOB && i < 286 {
                bits += share * LENGTH_EXTRA[i - EOB - 1] as u32;
                matches += share;
                if LENGTH_BASE[i - EOB - 1] as usize + MIN_MATCH > SHORT_MATCH {
                    long += share;
                }
            }
        }
        for (i, &n) in offset.iter().enumerate().take(30) {
            offset_bits += share(n) * (n as u32 + offset_extra(i as u32));
        }
        self.symbol_bits = (bits >> 5) + (matches as u64 * offset_bits as u64 >> 20) as u32;
        self.long_matches = long * 20 > matches;
    }
}

/// The entry for the end of the block or a length whose code has n bits. `extra` are the bits after the code, as many as
/// the index has.
fn single_entry(sym: usize, n: u32, extra: u32) -> u32 {
    if sym == EOB {
        return SPECIAL | NO_OFFSET | uses(n);
    }
    if sym > 285 {
        return UNKNOWN;
    }
    let x = LENGTH_EXTRA[sym - EOB - 1] as u32;
    let known = x.min(LITLEN_BITS as u32 - n);
    let len = LENGTH_BASE[sym - EOB - 1] as u32 + (extra & ((1 << known) - 1));
    if known < x {
        LONG | SPECIAL | (x - known) << 16 | known << 19 | len << 24
    } else if len + MIN_MATCH as u32 > SHORT_MATCH as u32 {
        SPECIAL | len << 24 | uses(n + x)
    } else {
        (len + MIN_MATCH as u32) << 24 | uses(n + x)
    }
}

fn offset_info(sym: u32, n: u32) -> u64 {
    let x = offset_extra(sym);
    (n + x) as u64 | (n as u64) << 8 | (offset_base(sym) as u64) << 16 | ((1u64 << x) - 1) << 48
}
