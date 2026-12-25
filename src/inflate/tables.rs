//! The decoding tables of a block, and how to build them from its codes.
//!
//! # `litlen`
//!
//! It is indexed by the next bits of the input. One entry holds up to two symbols: one or two literals, a length, or a
//! literal and a length.
//!
//! | Bits  | Contents |
//! |-------|----------|
//! | 0–5   | the input bits that it uses, including the extra bits of a length. The offset code or the next entry starts there |
//! | 6–7   | the number of literals, or 3 = [`SPECIAL`] |
//! | 8     | [`NO_OFFSET`]: there is no length, so no offset code follows |
//! | 9–12  | the same as bits 0–5, or fewer: then the bits from there on, up to the number in bits 0–5, are added to the length |
//! | 13    | [`LONG`]: the index doesn't tell enough. In the table for the lanes, bits 0–12 then say that no bits were used, so that a lane stays where it is |
//! | 16–23 | the first literal |
//! | 24–31 | the second literal, or the length |
//!
//! `SPECIAL` entries are:
//! - with `NO_OFFSET`: the end of the block, or with `LONG` as well, a code that is longer than the index or invalid
//!   ([`UNKNOWN`]).
//! - without it: a length, with the length - 3 in bits 24–31. With `LONG`, some of its extra bits weren't in the index.
//!   Then bits 19–21 say how many were, bits 16–18 how many are missing (the higher ones, right behind the index), and bits
//!   24–31 are the length - 3 without those.
//!
//! There are two ways to build the table:
//! - for the lanes, and for large inputs in general: [`LITLEN_BITS`] index bits. A length's extra bits are part of the index, and bits 0–5 and 9–12 are the
//!   same. Only lengths over [`SHORT_MATCH`] are `SPECIAL`, so the number of bytes is always bits 6–7 plus bits 24–31, if
//!   there is an offset.
//! - otherwise, there are only entries with one symbol, extra bits are never part of the index, there is no `LONG` except in
//!   `UNKNOWN`, and there are no more index bits than the longest code has, but at least 5.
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
//! - `offset`, for the loop that decodes one position at a time. Bits 0–5: bits used by the code and its extra bits, 9–12:
//!   bits used by the code, 16–31: what to add to the extra bits. [`LONG`] for long and invalid codes.
//! - `offset_x`, for the SIMD replay: see [`offset_x`]. [`OFFSET_LONG`] for long and invalid codes. The second half is for
//!   entries with `NO_OFFSET`, which get a harmless offset without a branch: 0 bits, [`DUMMY_OFFSET`].
//! - `offset_sym`: the symbol. By symbol, `offset_shape` then has the bits used (0–4), the number of extra bits (8–12), and
//!   the two bits in front of them which make them the offset - 1 (30–31).
use super::header::{Code, Codes};
use crate::common::*;

pub(super) const LITLEN_BITS: usize = 12;
pub(super) const OFFSET_BITS: usize = 8;
pub(super) const SPECIAL: u32 = 3 << 6;
pub(super) const NO_OFFSET: u32 = 1 << 8;
pub(super) const LONG: u32 = 1 << 13;
pub(super) const UNKNOWN: u32 = SPECIAL | NO_OFFSET | LONG;
/// What [`Tables::flat`] is about: the bits used, and what the entry has
pub(super) const FLAT_MASK: u32 = 63 | SPECIAL | NO_OFFSET;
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
pub(super) const fn uses(bits: u32) -> u32 {
    bits | bits << 9
}
/// The extra bits of an entry: those of `b` from the number in bits 9–12 up to the one in bits 0–5
#[inline(always)]
pub(super) fn extra(b: u64, e: u32) -> u32 {
    ((b & ((1 << (e & 63)) - 1)) >> (e >> 9 & 15)) as u32
}

/// The entries for single symbols, without what `uses` adds, but bits 0–5 have the number of extra bits. The offset symbols
/// start at [`OFFSETS`].
pub(super) type Info = [u32; OFFSETS + 224];
pub(super) const OFFSETS: usize = NUM_LITLEN + 8;

#[cold]
#[inline(never)]
pub(super) fn set_info(info: &mut Info) {
    for (sym, e) in info.iter_mut().enumerate() {
        no_unrolling();
        *e = if sym < EOB { 1 << 6 | NO_OFFSET | (sym as u32) << 16 } else { UNKNOWN };
    }
    info[EOB] = SPECIAL | NO_OFFSET;
    // A few symbols in a row have the same number of extra bits, and the next few one more. The first ones have none.
    let set = |some: &mut [u32], in_a_row: usize, first: u32, field: u32| {
        let mut base = first;
        for (i, e) in some.iter_mut().enumerate() {
            no_unrolling();
            let extra = (i / in_a_row).saturating_sub(1) as u32;
            *e = base | extra;
            base = base.wrapping_add(1 << (field + extra));
        }
    };
    set(&mut info[EOB + 1..285], 4, SPECIAL, 24); // the length - 3
    info[285] = SPECIAL | 255 << 24;
    set(&mut info[OFFSETS..OFFSETS + 30], 2, 1 << 16, 16);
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

zeroable! {
    /// Everything that the decoders need to know about a block
    #[repr(C, align(64))]
    pub(super) struct Tables {
        pub(super) litlen: [u32; 1 << LITLEN_BITS],
        pub(super) step_bits: [u8; 32 << OFFSET_BITS],
        pub(super) offset_x: [u32; 2 << OFFSET_BITS],
        pub(super) offset_sym: [u8; 1 << OFFSET_BITS],
        pub(super) offset_shape: [u32; NUM_OFFSET],
        pub(super) offset: [u32; 1 << OFFSET_BITS],
        pub(super) litlen_bits: usize,
        pub(super) codes: Codes,
        /// Bits per symbol * 1024 that a compressor expected when it made the code: every code of n bits is right for a symbol
        /// that comes up once in 2^n.
        pub(super) symbol_bits: u32,
        /// What about 9 of 10 litlen entries have in common in bits 0–8, or 0 if there is no such thing
        pub(super) flat: u32,
        /// More than a few matches are longer than [`SHORT_MATCH`].
        pub(super) long_matches: bool,
        /// Decoding in several places at once may work.
        pub(super) lanes_fit: bool,
    }
}
/// The litlen table of static blocks, for the loop that decodes one position at a time. The longest code has 9 bits. This and
/// [`STATIC_OFFSET`] are constants, so that a decompressor that is only used for a few bytes costs next to nothing. An entry has
/// only 16 bits:
///
/// | Bits | Contents |
/// |------|----------|
/// | 0–3  | the input bits that it uses, including the extra bits of a length |
/// | 4    | the code of the length has 8 bits, not 7 |
/// | 5    | [`STATIC_NO_OFFSET`]: a literal, or one of the next two |
/// | 6    | [`STATIC_END`]: the end of the block |
/// | 7    | [`STATIC_INVALID`]: no symbol has this code |
/// | 8–15 | the literal, or the length - 3 without the value of its extra bits |
pub(super) static STATIC_LITLEN: [u16; 512] = {
    let mut t = [0; 512];
    let mut i = 0;
    while i < 512 {
        // The next 9 bits as a number: codes are in the order of these.
        let next = (i as u16).reverse_bits() >> 7;
        t[i] = match next {
            0..4 => 7 | STATIC_NO_OFFSET | STATIC_END,
            4..0x60 => 7 + static_length((next >> 2) - 1),
            0x60..0x180 => 8 | STATIC_NO_OFFSET | ((next >> 1) - 0x30) << 8,
            0x180..0x18c => 8 + (1 << 4 | static_length((next >> 1) - 0xc0 + 23)),
            0x18c..0x190 => STATIC_NO_OFFSET | STATIC_INVALID,
            _ => 9 | STATIC_NO_OFFSET | (next - 0x190 + 144) << 8,
        };
        i += 1;
    }
    t
};
pub(super) const STATIC_NO_OFFSET: u16 = 1 << 5;
pub(super) const STATIC_END: u16 = 1 << 6;
pub(super) const STATIC_INVALID: u16 = 1 << 7;
/// The number of extra bits of a length symbol, counted from 257 on, and in bits 8–15 the length - 3
const fn static_length(symbol: u16) -> u16 {
    match symbol {
        0..8 => symbol << 8,
        28 => 255 << 8,
        _ => {
            let extra = symbol / 4 - 1;
            extra | (4 + symbol % 4) << extra << 8
        }
    }
}
/// The offset table of static blocks: like `offset`, but with 5 index bits. The last two codes are invalid.
pub(super) static STATIC_OFFSET: [u32; 32] = {
    let mut t = [LONG; 32];
    let mut symbol = 0u32;
    while symbol < 30 {
        let extra = (symbol / 2).saturating_sub(1);
        let base = if symbol < 2 { symbol } else { (2 + symbol % 2) << extra } + 1;
        t[(symbol.reverse_bits() >> 27) as usize] = base << 16 | (uses(5) + extra);
        symbol += 1;
    }
    t
};

zeroable! {
    /// Space for [`build_pairs`](Tables::build_pairs)
    #[repr(C, align(64))]
    pub(super) struct Scratch {
        /// What can come second in an entry: all literals, and all lengths up to [`SHORT_MATCH`]. These are where its own
        /// entry is, and what it adds to the entry of a literal in front of it.
        places: [u16; 512],
        adds: [u32; 512],
        /// The codes of all length symbols, and their entries
        lengths: [[u32; 2]; 32],
    }
}

/// The tables for decoding one position at a time
#[derive(Clone, Copy)]
pub(super) enum View<'a> {
    Static,
    /// This is also where codes are that are longer than the index.
    Dynamic(&'a Tables),
}

#[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
static REVERSED: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = (i as u8).reverse_bits();
        i += 1;
    }
    t
};
/// The lowest 8 bits of v in reverse order
#[inline(always)]
pub(super) fn reverse8(v: usize) -> usize {
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return (v as u8).reverse_bits() as usize;
    #[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
    return REVERSED[v & 255] as usize;
}

/// The number of bits of an entry's code, or with extra bits in the index, together with those
#[inline(always)]
fn code_bits(e: u32) -> usize {
    (e >> 9 & 15) as usize
}

/// Fills a table that is indexed by the next bits of the input. Its size is a power of two, from 32 on. The entries are
/// those of `code`, plus `n * bit` for codes of n bits, and `unknown` for everything else.
///
/// The table doubles with every index bit, which doesn't change the entries so far. Then the symbols whose codes have
/// exactly this many bits are added.
#[inline(never)]
pub(super) fn fill(table: &mut [u32], code: Code, bit: u32, unknown: u32) {
    *table.first_chunk_mut().unwrap() = [unknown; 16];
    let mut v = 0; // the next code, as the highest of 16 bits
    for n in 1..=table.len().trailing_zeros() as usize {
        double(table, 1 << (n - 1));
        for &e in code.of_length(n) {
            table[reverse8(v) << 8 | reverse8(v >> 8)] = e + n as u32 * bit;
            v += 1 << (16 - n);
        }
    }
}

/// Makes a table twice as large: for one more bit in the index, which doesn't change the entries so far.
#[inline(always)]
fn double(table: &mut [u32], size: usize) {
    if size < 16 {
        // What is copied too much gets overwritten later.
        let low: [u32; 16] = *table.first_chunk().unwrap();
        *table[size..].first_chunk_mut().unwrap() = low;
    } else {
        let (low, high) = table.split_at_mut(size);
        for (h, l) in high.as_chunks_mut::<16>().0.iter_mut().zip(low.as_chunks::<16>().0) {
            *h = *l;
        }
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

/// An entry of [`STATIC_LITLEN`] as `litlen` would have it
fn widen(e: u16) -> u32 {
    let (bits, value) = (e as u32 & 15, e as u32 >> 8);
    if e & STATIC_INVALID != 0 {
        UNKNOWN
    } else if e & STATIC_END != 0 {
        SPECIAL | NO_OFFSET | uses(7)
    } else if e & STATIC_NO_OFFSET != 0 {
        1 << 6 | NO_OFFSET | value << 16 | uses(bits)
    } else {
        SPECIAL | value << 24 | bits | static_code_bits(e) << 9
    }
}
/// How many bits the code of a length has, without the extra bits
#[inline(always)]
pub(super) fn static_code_bits(e: u16) -> u32 {
    7 + (e as u32 >> 4 & 1)
}

impl View<'_> {
    /// Decodes the step that starts at the lowest bit of `b`, which needs [`STEP_BITS_MAX`] bits. Codes can be of any
    /// length. If one is invalid, the result is the number of bits in front of it.
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        let mut e = match self {
            View::Static => widen(STATIC_LITLEN[b as usize % 512]),
            View::Dynamic(t) => t.litlen[b as usize & ((1 << t.litlen_bits) - 1)],
        };
        let is_unknown = |e: u32| e & UNKNOWN == UNKNOWN;
        if is_unknown(e) {
            let View::Dynamic(t) = self else { return Err(0) };
            e = t.codes.litlen(false).find(b).filter(|&e| !is_unknown(e)).ok_or(0u32)?;
        }
        let special = e & SPECIAL == SPECIAL;
        let mut s = Step {
            literals: [(e >> 16) as u8, (e >> 24) as u8],
            num_literals: if special { 0 } else { (e >> 6 & 3) as usize },
            len: 0,
            offset: 0,
            bits: e & 63,
            end: false,
        };
        if e & NO_OFFSET != 0 {
            s.end = special;
            return Ok(s);
        }
        s.len = (e >> 24) as usize + if special { MIN_MATCH } else { 0 } + extra(b, e) as usize;
        if e & LONG != 0 {
            let (missing, known) = (e >> 16 & 7, e >> 19 & 7);
            s.len += ((b >> LITLEN_BITS & ((1 << missing) - 1)) << known) as usize;
            s.bits = LITLEN_BITS as u32 + missing;
        }
        let b = b >> s.bits;
        let mut o = match self {
            View::Static => STATIC_OFFSET[b as usize % 32],
            View::Dynamic(t) => t.offset[b as u8 as usize],
        };
        if o & LONG != 0 {
            let View::Dynamic(t) = self else { return Err(s.bits) };
            o = t.codes.offset().find(b).filter(|o| o & LONG == 0).ok_or(s.bits)?;
        }
        s.offset = ((o >> 16) + extra(b, o)) as usize;
        s.bits += o & 63;
        Ok(s)
    }
}

/// Entries with two symbols pay off for blocks of at least so many bytes.
const PAIRS_INPUT: usize = 2048;
/// Index bits of tables without them
const SMALL_BITS: usize = 11;

impl Tables {
    /// Builds the tables that every block needs from `codes`. `size` is about how many bytes of input the block has at most.
    pub(super) fn build(&mut self, scratch: &mut Scratch, size: usize) {
        let (litlen, literals, offset) = (self.codes.litlen(false), self.codes.litlen(true), self.codes.offset());
        fill(&mut self.offset, offset, uses(1), LONG);

        // How many bits the longest code has, and how many nearly all literals have, if they do. Shares are in 1/65536.
        const NEARLY_ALL: u32 = (1 << 16) / 10 * 9;
        let (mut longest, mut common) = (5, 0);
        for n in 1..=MAX_CODELEN {
            no_unrolling();
            if litlen.count(n) != 0 {
                longest = longest.max(n);
            }
            if literals.count(n) << (16 - n) >= NEARLY_ALL {
                common = n;
            }
        }
        let pairs = size >= PAIRS_INPUT;
        self.litlen_bits = if pairs { LITLEN_BITS } else { longest.min(SMALL_BITS) };
        self.flat = 0;
        if common != 0 {
            // An entry has two of them if there is room. Otherwise, another short symbol may be behind the literal.
            let share = |code: Code, n: usize| code.count(n) << (16 - n);
            let two = pairs && 2 * common <= LITLEN_BITS;
            let next = if two {
                share(literals, common)
            } else {
                let room = if pairs { LITLEN_BITS - common } else { 0 };
                (1..=room).fold(1 << 16, |left, n| {
                    no_unrolling();
                    left - share(litlen, n)
                })
            };
            // Four entries are looked up at once then, which only pays off if they nearly always are what it expects.
            if share(literals, common) * (next >> 2) >> 14 >= NEARLY_ALL {
                let num = 1 + two as u32;
                self.flat = num * common as u32 | num << 6 | NO_OFFSET;
            }
        }
        // If a length and an offset have codes of one bit, most tokens are probably the same.
        self.lanes_fit = pairs && self.flat == 0 && !(litlen.count(1) != 0 && offset.count(1) != 0);
        if pairs {
            self.build_pairs(scratch);
        } else {
            fill(&mut self.litlen[..1 << self.litlen_bits], litlen, uses(1), UNKNOWN);
        }
    }

    pub(super) fn view(&self) -> View<'_> {
        View::Dynamic(self)
    }

    /// Like [`View::step`]
    #[allow(dead_code)] // until the lanes are there
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        self.view().step(b)
    }

    /// Builds the litlen table for the lanes, with two symbols per entry where they fit, and with the extra bits of the
    /// lengths in the index.
    ///
    /// The table doubles with every index bit. Then the entries that need exactly this many bits are added, each of them
    /// once: single symbols, and all pairs of a literal and an entry that has been added before.
    #[inline(never)]
    fn build_pairs(&mut self, scratch: &mut Scratch) {
        const MASK: usize = (1 << LITLEN_BITS) - 1;
        let (table, Scratch { places, adds, lengths }) = (&mut self.litlen, scratch);
        let (code, literals) = (self.codes.litlen(false), self.codes.litlen(true));
        // Where those that use n bits start in `places` and `adds`. Literals come first.
        let mut start = [0; 16];
        let mut num = 0;
        // Which of `lengths` use n bits with their extra bits. 12 stands for more, too.
        let mut lengths_with = [0u32; 16];
        let mut num_lengths = 0;
        let mut v = 0; // the next code, as the highest of 16 bits
        *table.first_chunk_mut().unwrap() = [UNKNOWN; 16];

        for bits in 1..=LITLEN_BITS {
            double(table, 1 << (bits - 1));
            start[bits] = num;
            for &e in code.of_length(bits) {
                let (at, e) = (reverse8(v) << 8 | reverse8(v >> 8), e + uses(bits as u32));
                v += 1 << (16 - bits);
                if e & NO_OFFSET == 0 {
                    lengths[num_lengths & 31] = [at as u32, e];
                    lengths_with[(e as usize & 63).min(LITLEN_BITS)] |= 1 << num_lengths;
                    num_lengths += 1;
                    continue;
                }
                table[at & MASK] = if e & LONG != 0 { UNKNOWN } else { e };
                if e & SPECIAL != SPECIAL {
                    places[num & 511] = at as u16;
                    adds[num & 511] = (e & 0xffff) - NO_OFFSET + (e >> 16 << 24);
                    num += 1;
                }
            }
            // The lengths, with all values of the extra bits
            let mut some = lengths_with[bits];
            while some != 0 {
                let [code, e] = lengths[some.trailing_zeros() as usize & 31];
                some &= some - 1;
                let known = bits - code_bits(e);
                let missing = (e & 63) - bits as u32;
                for value in 0..1 << known {
                    let at = code as usize | value << code_bits(e);
                    let e = SPECIAL | (e >> 24 << 24) + ((value as u32) << 24);
                    if missing != 0 {
                        table[at & MASK] = e | LONG | missing << 16 | (known as u32) << 19;
                        continue;
                    }
                    table[at & MASK] = e | uses(bits as u32);
                    let len = (e >> 24) + MIN_MATCH as u32;
                    if len <= SHORT_MATCH as u32 {
                        let e = len << 24 | uses(bits as u32);
                        table[at & MASK] = e;
                        places[num & 511] = at as u16;
                        adds[num & 511] = e.wrapping_sub(NO_OFFSET);
                        num += 1;
                    }
                }
            }
            start[bits + 1] = num;

            for n in 1..bits {
                let firsts = literals.of_length(n);
                for second in start[bits - n]..start[bits - n + 1] {
                    let at = (places[second & 511] as usize) << n;
                    let add = adds[second & 511].wrapping_add(uses(n as u32));
                    for (&place, &e) in places[start[n] & 511..].iter().zip(firsts) {
                        table[(at | place as usize) & MASK] = e.wrapping_add(add);
                    }
                }
            }
        }
    }

    /// Builds what only the lanes and the replay of their records need, and finds out what they can expect. This comes
    /// after [`build`](Self::build), with the same codes.
    #[allow(dead_code)] // until the lanes are there
    #[inline(never)]
    pub(super) fn build_for_lanes(&mut self) {
        let mut used = [0u8; 1 << OFFSET_BITS];
        let (first, second) = self.offset_x.split_at_mut(1 << OFFSET_BITS);
        second.fill(offset_x(DUMMY_OFFSET as u32, 0, 0));
        for i in 0..1 << OFFSET_BITS {
            let e = self.offset[i];
            if e & LONG != 0 {
                first[i] = OFFSET_LONG;
                self.offset_sym[i] = 0;
                continue;
            }
            let (base, total, extra) = (e >> 16, e & 63, (e & 63) - (e >> 9 & 15));
            used[i] = total as u8;
            first[i] = offset_x(base, total, extra);
            // The symbol, from the two highest bits of the offset - 1 and the number of bits behind them
            let top = (base - 1) >> extra;
            let sym = if extra == 0 { top } else { 2 * extra + top };
            self.offset_sym[i] = sym as u8;
            self.offset_shape[sym as usize & 31] = total | extra << 8 | top << 30;
        }
        for (i, row) in self.step_bits.as_chunks_mut::<{ 1 << OFFSET_BITS }>().0.iter_mut().enumerate() {
            let entry = (i / 2) as u8;
            if i % 2 != 0 || entry == 0 {
                row.fill(entry); // NO_OFFSET, or a code that is too long
            } else {
                for (r, u) in row.iter_mut().zip(used) {
                    *r = if u != 0 { u + entry } else { 0 };
                }
            }
        }
        self.set_expectations();
    }

    fn set_expectations(&mut self) {
        let (code, literals, offset) = (self.codes.litlen(false), self.codes.litlen(true), self.codes.offset());
        // All shares are times 2^15.
        let (mut bits, mut matches, mut long, mut offset_bits) = (0, 0, 0, 0);
        for n in 1..=MAX_CODELEN {
            let share = 1u32 << (15 - n);
            bits += code.count(n) * share * n as u32;
            for &e in &code.of_length(n)[literals.count(n) as usize..] {
                if e & NO_OFFSET == 0 {
                    bits += share * (e & 63);
                    matches += share;
                    if (e >> 24) as usize + MIN_MATCH > SHORT_MATCH {
                        long += share;
                    }
                }
            }
            for &e in offset.of_length(n) {
                offset_bits += share * (n as u32 + (e & 63));
            }
        }
        self.symbol_bits = (bits >> 5) + (matches as u64 * offset_bits as u64 >> 20) as u32;
        self.long_matches = long * 20 > matches;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::zeroed;
    use alloc::boxed::Box;
    use alloc::vec::Vec;

    // The tables of RFC 1951
    const LENGTH_BASE: [usize; 29] = [
        3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227,
        258,
    ];
    const LENGTH_EXTRA: [u8; 29] =
        [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
    const OFFSET_BASE: [usize; 30] = [
        1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097,
        6145, 8193, 12289, 16385, 24577,
    ];
    const OFFSET_EXTRA: [u8; 30] =
        [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

    struct Random(u64);
    impl Random {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E3779B97F4A7C15);
            let z = (self.0 ^ self.0 >> 30).wrapping_mul(0xBF58476D1CE4E5B9);
            let z = (z ^ z >> 27).wrapping_mul(0x94D049BB133111EB);
            z ^ z >> 31
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() >> 32) as usize % n
        }
        /// A complete code for `used` random symbols: how many bits each of them has
        fn code(&mut self, symbols: usize, used: usize, longest: usize) -> Vec<usize> {
            let mut leaves = [0].to_vec();
            let near_end = self.below(3);
            while leaves.len() < used {
                // The later in the list, the longer: splitting only those makes long codes.
                let from = if near_end == 0 { leaves.len().saturating_sub(4) } else { 0 };
                let i = from + self.below(leaves.len() - from);
                if leaves[i] < longest {
                    leaves[i] += 1;
                    leaves.push(leaves[i]);
                } else if near_end == 0 {
                    leaves.sort_by(|a, b| b.cmp(a));
                }
            }
            leaves.resize(symbols, 0);
            for i in 1..symbols {
                leaves.swap(i, self.below(i + 1));
            }
            leaves
        }
    }

    /// The symbols by the number of their bits
    fn sorted(lengths: &[usize]) -> [Vec<usize>; 16] {
        core::array::from_fn(|n| (0..lengths.len()).filter(|&sym| lengths[sym] == n).collect())
    }
    /// The symbol whose code starts at the lowest bit of b, and the code's length, found bit by bit
    fn symbol(code: &[Vec<usize>; 16], b: u64) -> Option<(usize, u32)> {
        let mut v = 0; // the bits so far - the first code of that length
        for (n, symbols) in code.iter().enumerate().skip(1) {
            v = v * 2 + (b >> (n - 1) & 1) as usize;
            if let Some(&sym) = symbols.get(v) {
                return Some((sym, n as u32));
            }
            v -= symbols.len();
        }
        None
    }

    fn check(view: View, litlen: &[Vec<usize>; 16], offset: &[Vec<usize>; 16], b: u64) {
        let x = match view.step(b) {
            Ok(x) => x,
            Err(0) => return assert!(symbol(litlen, b).is_none_or(|x| x.0 > 285)),
            Err(n) => Step { literals: [0; 2], num_literals: 0, len: 1, offset: 0, bits: n, end: false },
        };
        let mut bits = 0;
        for &literal in &x.literals[..x.num_literals] {
            let (sym, n) = symbol(litlen, b >> bits).unwrap();
            assert_eq!(sym, literal as usize);
            bits += n;
        }
        if x.end {
            assert_eq!(symbol(litlen, b >> bits), Some((EOB, x.bits - bits)));
        } else if x.len != 0 {
            let (mut sym, mut n) = symbol(litlen, b >> bits).unwrap();
            if x.offset == 0 && sym < EOB {
                // The offset after a literal and a length is invalid.
                bits += n;
                (sym, n) = symbol(litlen, b >> bits).unwrap();
            }
            let extra = LENGTH_EXTRA[sym - 257] as u32;
            let len = LENGTH_BASE[sym - 257] + (b >> (bits + n) & ((1 << extra) - 1)) as usize;
            bits += n + extra;
            let Some((sym, n)) = symbol(offset, b >> bits).filter(|x| x.0 < 30) else {
                return assert_eq!(view.step(b).err(), Some(bits));
            };
            let extra = OFFSET_EXTRA[sym] as u32;
            let offset = OFFSET_BASE[sym] + (b >> (bits + n) & ((1 << extra) - 1)) as usize;
            assert_eq!((x.len, x.offset, x.bits), (len, offset, bits + n + extra));
        } else {
            assert_eq!(x.bits, bits);
        }
    }

    #[test]
    fn tables_agree_with_codes() {
        let mut r = Random(1);
        let mut t: Box<Tables> = zeroed().unwrap();
        let mut scratch: Box<Scratch> = zeroed().unwrap();
        // Miri is about a thousand times slower.
        let (rounds, step) = if cfg!(miri) { (6, 101) } else { (150, 1) };
        for round in 0..rounds {
            let (used, longest) = (2 + r.below([4, 40, 285][round % 3]), 9 + r.below(7));
            let mut litlen = r.code(286, used, longest);
            let used = 2 + r.below(29);
            let mut offset = r.code(30, used, 15);
            match r.below(20) {
                0 => offset.fill(0),
                1 => {
                    offset.fill(0);
                    offset[r.below(30)] = 1;
                }
                2 => {
                    litlen.fill(0);
                    litlen[EOB] = 1;
                }
                _ => {}
            }
            t.codes.set(286, 316, |sym| if sym < 286 { litlen[sym] } else { offset[sym - 286] });
            let (litlen, offset) = (sorted(&litlen), sorted(&offset));
            for input_left in [0, PAIRS_INPUT] {
                t.build(&mut scratch, input_left);
                t.build_for_lanes();
                for low in (0..1 << 13).step_by(step) {
                    let b = r.next() << 13 | low;
                    check(t.view(), &litlen, &offset, b);
                    let e = t.litlen[b as usize & ((1 << t.litlen_bits) - 1)];
                    if input_left < PAIRS_INPUT {
                        continue;
                    }
                    let bits = t.step_bits[(e & ROW | (b >> (e & 63)) as u8 as u32) as usize] as u32;
                    let step = t.step(b);
                    let resolved = step.as_ref().is_ok_and(|s| {
                        let all = symbol(&litlen, b).unwrap().1 as usize <= LITLEN_BITS;
                        let o = s.offset != 0 && bits == 0;
                        all && (e & LONG == 0) && !o
                    });
                    assert_eq!(bits, if resolved { step.ok().unwrap().bits } else { 0 });
                }
            }
        }
        let litlen: Vec<usize> = (0..288)
            .map(|i| match i {
                144..256 => 9,
                256..280 => 7,
                _ => 8,
            })
            .collect();
        let (litlen, offset) = (sorted(&litlen), sorted(&[5; 32]));
        for low in (0..1 << 14).step_by(step) {
            check(View::Static, &litlen, &offset, r.next() << 14 | low);
        }
    }
}
