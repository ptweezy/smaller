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
//! | 9–12  | the same as bits 0–5, or fewer: then the bits from there on, up to the number in bits 0–5, are added to the length. In the table for the lanes, 0 makes a lane stay where it is: at the end of the block, and with `LONG` |
//! | 13    | [`LONG`]: the index doesn't tell enough |
//! | 14    | [`OPEN`]: with `LONG`, but bits 9–12 aren't 0. So a lane can go on, but the record has to be completed later |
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
//! The input bits that a litlen entry and the offset after it use together (see `step_bits.rs`)
//!
//! # Offsets
//!
//! These are indexed by the next [`OFFSET_BITS`] bits of the input:
//! - `offset`, for the loop that decodes one position at a time. Bits 0–5: bits used by the code and its extra bits, 9–12:
//!   bits used by the code, 16–31: what to add to the extra bits. [`LONG`] for long and invalid codes.
//! - `offset_x`, for the replay: see [`offset_x`]. [`OFFSET_LONG`] for long and invalid codes. The second one of each two is for
//!   entries with `NO_OFFSET`. If the next code is a literal that fits in these bits, a step takes it, too (see
//!   [`MORE_LITERALS`]): then bit 24 is set, bits 16–23 are the literal, and the bits used are those of its code. Otherwise,
//!   these are 0. Taken as an offset, both are harmless: from [`DUMMY_OFFSET`] to twice as much.
use super::header::{Code, Codes, OFFSETS, REPEATS};
use super::step_bits::{Columns, StepBits, literal_column, offset_column};
use crate::common::*;
use crate::mem::{Constant, Once};

pub(super) const LITLEN_BITS: usize = 12;
pub(super) const OFFSET_BITS: usize = 8;
pub(super) const SPECIAL: u32 = 3 << 6;
pub(super) const NO_OFFSET: u32 = 1 << 8;
pub(super) const LONG: u32 = 1 << 13;
pub(super) const OPEN: u32 = 1 << 14;
pub(super) const UNKNOWN: u32 = SPECIAL | NO_OFFSET | LONG;
pub(super) const END_OF_BLOCK: u32 = SPECIAL | NO_OFFSET;
/// Whether a step without an offset takes another literal, if there is one with a short code
pub(super) const MORE_LITERALS: bool = true;
/// `step_bits` has rows for lengths with up to so many missing extra bits.
const MISSING_MAX: u32 = 3;
/// What [`Tables::flat`] is about: the bits used, and what the entry has
pub(super) const FLAT_MASK: u32 = 63 | SPECIAL | NO_OFFSET;
/// The part of an entry that is the row of `step_bits`
pub(super) const ROW: u32 = 0x1f00;
pub(super) const SHORT_MATCH: usize = 32;
/// Where an entry without an offset copies from
pub(super) const DUMMY_OFFSET: usize = 1024;
/// In `offset_x`: the code is too long, or invalid.
pub(super) const OFFSET_LONG: u32 = 0x20;
/// Whether the records of the lanes have an `x` (see `replay.rs`). Only the loop for x86-64 is faster without.
pub(super) const HAS_X: bool = !cfg!(all(target_arch = "x86_64", target_feature = "sse2"));
/// The size of the tables that the replay needs without `x`
const REPLAY_CODES: usize = if HAS_X { 0 } else { 1 << OFFSET_BITS };
/// The most bits that a step can use: a length and its extra bits, an offset and its extra bits
#[allow(dead_code)]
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

/// The entry of a literal, without its value and what [`uses`] adds
const LITERAL: u32 = 1 << 6 | NO_OFFSET;
/// The entries of all other symbols, in the order of their numbers, without what [`uses`] adds, but with the number of extra bits:
/// the end of the block, lengths, offsets (at [`OFFSETS`]), and between them [`REPEATS`]
static OTHERS: [u32; 64] = {
    let mut t = [UNKNOWN; 64];
    t[0] = SPECIAL | NO_OFFSET;
    let mut i = 0;
    while i < 30 {
        if i < 29 {
            let length = static_length(i) as u32;
            t[EOB - 255 + i as usize] = SPECIAL | length >> 8 << 24 | length & 0xff;
        }
        t[OFFSETS - EOB + i as usize] = static_offset(i as u32);
        i += 1;
    }
    t[REPEATS[0] - EOB] = 16 << 16 | 2;
    t[REPEATS[1] - EOB] = 17 << 16 | 3;
    t[REPEATS[2] - EOB] = 18 << 16 | 7;
    t
};
#[inline(always)]
fn other(symbol: u16) -> u32 {
    OTHERS[symbol as usize % 64]
}
/// The entry of any symbol, without what [`uses`] adds
#[inline(always)]
pub(super) fn entry(symbol: u16) -> u32 {
    // Literals come first among the codes of one length, and the CPU couldn't guess where they end.
    core::hint::select_unpredictable(symbol < EOB as u16, LITERAL | (symbol as u32) << 16, other(symbol))
}

/// How SIMD code gets an offset from an input in which it ends after `total` bits, and before that has `extra` bits: with
/// 32-bit shifts, `(input << (32 - total)) >> (32 - extra) + base`. Bits 0–7 and 8–15 are what the CPU's shift instructions
/// need for that, and 16–31 the base. With [`HAS_X`], bits 0–7 are the total itself, because the lanes use them, too.
pub(super) const fn offset_x(base: u32, total: u32, extra: u32) -> u32 {
    if HAS_X {
        // NEON shifts to the right by negative numbers.
        total | (extra + 224) << 8 | base << 16
    } else {
        (32 - total) | (32 - extra) << 8 | base << 16
    }
}

zeroable! {
    /// What is needed for any block with codes of its own
    #[repr(C, align(64))]
    pub(super) struct Small {
        pub(super) litlen: [u32; 1 << SMALL_BITS],
        offset: [u32; 1 << OFFSET_BITS],
        pub(super) codes: Codes,
    }
}
zeroable! {
    /// What else there is for large blocks, to make them faster
    #[repr(C, align(64))]
    pub(super) struct Large {
        pub(super) litlen: [u32; 1 << LITLEN_BITS],
        pub(super) step_bits: StepBits,
        /// Only for records without `x`: the one for matches in the lower half, and the other one in the upper half
        pub(super) offset_x: [u64; REPLAY_CODES],
        scratch: Scratch,
        /// Bits per symbol * 1024 that a compressor expected when it made the code: every code of n bits is right for a symbol
        /// that comes up once in 2^n.
        pub(super) symbol_bits: u32,
        /// The bits of the code for the end of the block
        pub(super) end_bits: u32,
        /// How many of 2^15 symbols a compressor expected to be matches of more than 16 bytes, and of more than 32
        pub(super) longer: [u32; 2],
    }
}
/// All tables of a large block
pub(super) struct Tables<'a> {
    pub(super) offset: &'a [u32; 1 << OFFSET_BITS],
    pub(super) codes: &'a Codes,
    pub(super) more: &'a mut Large,
    /// See [`Dynamic::flat`].
    flat: u32,
    /// Decoding in several places at once may work.
    pub(super) lanes_fit: bool,
}
impl core::ops::Deref for Tables<'_> {
    type Target = Large;
    #[inline(always)]
    fn deref(&self) -> &Large {
        self.more
    }
}
/// The tables of a block with codes of its own
pub(super) enum Built<'a> {
    Small(View<'a>),
    Large(Tables<'a>),
}
impl Built<'_> {
    pub(super) fn view(&self) -> View<'_> {
        match self {
            Built::Small(view) => *view,
            Built::Large(t) => t.view(),
        }
    }
}
zeroable! {
    /// The tables of static blocks, for the loop that decodes one position at a time. The whole program shares them, so that a
    /// decompressor that is only used for a few bytes costs next to nothing.
    pub(super) struct StaticTables {
        /// The longest code has 9 bits. An entry has only 16 bits:
        ///
        /// | Bits | Contents |
        /// |------|----------|
        /// | 0–3  | the input bits that it uses, including the extra bits of a length |
        /// | 4    | the code of the length has 8 bits, not 7 |
        /// | 5    | [`STATIC_NO_OFFSET`]: a literal, or one of the next two |
        /// | 6    | [`STATIC_END`]: the end of the block |
        /// | 7    | [`STATIC_INVALID`]: no symbol has this code |
        /// | 8–15 | the literal, or the length - 3 without the value of its extra bits |
        pub(super) litlen: [u16; 512],
        /// Like the offset table of other blocks, but with 5 index bits. The last two codes are invalid.
        pub(super) offset: [u32; 32],
    }
}
pub(super) static STATIC: Once<StaticTables> = Once::new();
impl Constant for StaticTables {
    fn make(&mut self) {
        for (i, e) in self.litlen.iter_mut().enumerate() {
            no_unrolling();
            // The next 9 bits as a number: codes are in the order of these.
            let next = (i as u16).reverse_bits() >> 7;
            *e = match next {
                0..4 => 7 | STATIC_NO_OFFSET | STATIC_END,
                4..0x60 => 7 + static_length((next >> 2) - 1),
                0x60..0x180 => 8 | STATIC_NO_OFFSET | ((next >> 1) - 0x30) << 8,
                0x180..0x18c => 8 + (1 << 4 | static_length((next >> 1) - 0xc0 + 23)),
                0x18c..0x190 => STATIC_NO_OFFSET | STATIC_INVALID,
                _ => 9 | STATIC_NO_OFFSET | (next - 0x190 + 144) << 8,
            };
        }
        self.offset.fill(LONG);
        for symbol in 0..30u32 {
            no_unrolling();
            self.offset[(symbol.reverse_bits() >> 27) as usize] = static_offset(symbol) + uses(5);
        }
    }
}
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
/// The number of extra bits of an offset symbol, and in bits 16–31 the offset without their value
const fn static_offset(symbol: u32) -> u32 {
    let extra = (symbol / 2).saturating_sub(1);
    let base = if symbol < 2 { symbol } else { (2 + symbol % 2) << extra } + 1;
    base << 16 | extra
}

zeroable! {
    /// Space for [`build_pairs`](Tables::build_pairs)
    #[repr(C, align(64))]
    pub(super) struct Scratch {
        /// What can come second in an entry: all literals, and all lengths up to [`SHORT_MATCH`]. These are where its own
        /// entry is, in bits 16–23 which literal it is, and what it adds to the entry of a literal in front of it.
        places: [u32; 512],
        adds: [u32; 512],
        /// The codes of all length symbols, and their entries
        lengths: [[u32; 2]; 32],
    }
}

/// The tables for decoding one position at a time
#[derive(Clone, Copy)]
pub(super) enum View<'a> {
    Static(&'a StaticTables),
    Dynamic(Dynamic<'a>),
}
#[derive(Clone, Copy)]
pub(super) struct Dynamic<'a> {
    /// The number of its entries is a power of two.
    pub(super) litlen: &'a [u32],
    pub(super) offset: &'a [u32; 1 << OFFSET_BITS],
    /// For those that are longer than the index
    codes: &'a Codes,
    /// What about 9 of 10 entries of `litlen` have in common in bits 0–8, or 0 if there is no such thing
    pub(super) flat: u32,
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

/// Fills a table that is indexed by the next bits of the input. Its size is a power of two, from 32 on. What has no code gets
/// [`UNKNOWN`].
///
/// The table doubles with every index bit, which doesn't change the entries so far. Then the symbols whose codes have
/// exactly this many bits are added.
#[inline(never)]
pub(super) fn fill(table: &mut [u32], code: Code) {
    *table.first_chunk_mut().unwrap() = [UNKNOWN; 16];
    let mut v = 0; // the next code, as the highest of 16 bits
    for n in 1..=table.len().trailing_zeros() as usize {
        double(table, 1 << (n - 1));
        for &symbol in code.of_length(n) {
            table[reverse8(v) << 8 | reverse8(v >> 8)] = entry(symbol) + uses(n as u32);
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

/// An entry of [`StaticTables`] as `litlen` would have it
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
            View::Static(t) => widen(t.litlen[b as usize % 512]),
            View::Dynamic(t) => t.litlen[b as usize & (t.litlen.len() - 1)],
        };
        let is_unknown = |e: u32| e & UNKNOWN == UNKNOWN;
        if is_unknown(e) {
            let View::Dynamic(t) = self else { return Err(0) };
            e = t.codes.litlen().find(b).filter(|&e| !is_unknown(e)).ok_or(0u32)?;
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
            View::Static(t) => t.offset[b as usize % 32],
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

/// Entries with two symbols, and with them [`Tables`], pay off for blocks of at least so many bytes.
pub(super) const LARGE: usize = 1024;
/// The most index bits for smaller ones
const SMALL_BITS: usize = 11;

/// How many bits the longest litlen code has, and [`Dynamic::flat`]. `pairs`: whether entries can have two symbols
fn shape(codes: &Codes, pairs: bool) -> (usize, u32) {
    let code = codes.litlen();
    // Shares are in 1/65536. `common` is how many bits nearly all literals have, if they do.
    const NEARLY_ALL: u32 = (1 << 16) / 10 * 9;
    let literals = |n: usize| code.num_literals(n) << (16 - n);
    let (mut longest, mut common) = (5, 0);
    for n in 1..=MAX_CODELEN {
        no_unrolling();
        if code.count(n) != 0 {
            longest = longest.max(n);
        }
        if literals(n) >= NEARLY_ALL {
            common = n;
        }
    }
    let mut flat = 0;
    if common != 0 {
        // An entry has two of them if there is room. Otherwise, another short symbol may be behind the literal.
        let two = pairs && 2 * common <= LITLEN_BITS;
        let next = if two {
            literals(common)
        } else {
            let room = if pairs { LITLEN_BITS - common } else { 0 };
            (1..=room).fold(1 << 16, |left, n| {
                no_unrolling();
                left - (code.count(n) << (16 - n))
            })
        };
        // Four entries are looked up at once then, which only pays off if they nearly always are what it expects. If they have two
        // literals, one after the other is fast, too, and so are lanes.
        let least = if two { (1 << 16) / 20 * 19 } else { NEARLY_ALL };
        if literals(common) * (next >> 2) >> 14 >= least {
            let num = 1 + two as u32;
            flat = num * common as u32 | num << 6 | NO_OFFSET;
        }
    }
    (longest, flat)
}

impl Small {
    /// Builds the tables from the codes. For the lanes, that still leaves [`build_for_lanes`].
    pub(super) fn build<'a>(&'a mut self, large: Option<&'a mut Large>) -> Built<'a> {
        let Small { litlen, offset, codes } = self;
        fill(offset, codes.offset());
        let (longest, flat) = shape(codes, large.is_some());
        if let Some(more) = large {
            more.build_pairs(codes.litlen());
            // If a length and an offset have codes of one bit, most tokens are probably the same.
            let lanes_fit = flat == 0 && !(codes.litlen().count(1) != 0 && codes.offset().count(1) != 0);
            return Built::Large(Tables { offset, codes, more, flat, lanes_fit });
        }
        let litlen = &mut litlen[..1 << longest.min(SMALL_BITS)];
        fill(litlen, codes.litlen());
        Built::Small(View::Dynamic(Dynamic { litlen, offset, codes, flat }))
    }
}

impl Tables<'_> {
    pub(super) fn view(&self) -> View<'_> {
        View::Dynamic(Dynamic { litlen: &self.litlen, offset: self.offset, codes: self.codes, flat: self.flat })
    }

    /// Like [`View::step`]
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        self.view().step(b)
    }

    /// The entry that a literal with a long code would have. `e` is the one that the table has for its first bits.
    pub(super) fn long_literal(&self, e: u32, b: u32) -> u32 {
        let n = code_bits(e);
        // Where the first literal that starts like that is, and the bits behind the index
        let i = (e >> 16) as usize + reverse8((b as usize >> LITLEN_BITS) << (20 - n) & 0xff);
        self.codes.literal(i) << 16 | e & 0x1e00 | LITERAL | n as u32
    }
}

impl Large {
    /// Finds out what the block probably looks like: its compressor has made the codes to fit it. Returns the bits of the
    /// shortest litlen code.
    fn set_expectations(&mut self, codes: &Codes) -> usize {
        let (code, offset) = (codes.litlen(), codes.offset());
        // All shares are times 2^15.
        let (mut bits, mut matches, mut offset_bits) = (0, 0, 0);
        self.longer = [0; 2];
        let mut shortest = 1;
        for n in (1..=MAX_CODELEN).rev() {
            let share = 1u32 << (15 - n);
            bits += code.count(n) * share * n as u32;
            if code.count(n) != 0 {
                shortest = n;
            }
            for &symbol in code.others(n) {
                no_unrolling();
                let e = other(symbol);
                if e & NO_OFFSET == 0 {
                    bits += share * (e & 63);
                    matches += share;
                    let len = (e >> 24) as usize + MIN_MATCH;
                    self.longer[0] += if len > 16 { share } else { 0 };
                    self.longer[1] += if len > 32 { share } else { 0 };
                } else {
                    self.end_bits = n as u32;
                }
            }
            for &symbol in offset.of_length(n) {
                no_unrolling();
                offset_bits += share * (n as u32 + (other(symbol) & 63));
            }
        }
        self.symbol_bits = (bits >> 5) + (matches as u64 * offset_bits as u64 >> 20) as u32;
        shortest
    }

    /// Builds the litlen table for the lanes, with two symbols per entry where they fit, and with the extra bits of the
    /// lengths in the index.
    ///
    /// The table doubles with every index bit. Then the entries that need exactly this many bits are added, each of them
    /// once: single symbols, and all pairs of a literal and an entry that has been added before.
    #[inline(never)]
    fn build_pairs(&mut self, code: Code) {
        const MASK: usize = (1 << LITLEN_BITS) - 1;
        let Large { litlen: table, scratch: Scratch { places, adds, lengths }, .. } = self;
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
            let mut next = || {
                let at = reverse8(v) << 8 | reverse8(v >> 8);
                v += 1 << (16 - bits);
                at
            };
            for &literal in code.literals(bits) {
                let (at, literal) = (next(), literal as u32);
                table[at & MASK] = (LITERAL | literal << 16) + uses(bits as u32);
                places[num & 511] = at as u32 | literal << 16;
                adds[num & 511] = LITERAL - NO_OFFSET + uses(bits as u32) + (literal << 24);
                num += 1;
            }
            for &symbol in code.others(bits) {
                let (at, e) = (next(), other(symbol) + uses(bits as u32));
                if e & NO_OFFSET != 0 {
                    table[at & MASK] = e & !(15 << 9); // the end of the block
                    continue;
                }
                lengths[num_lengths & 31] = [at as u32, e];
                lengths_with[(e as usize & 63).min(LITLEN_BITS)] |= 1 << num_lengths;
                num_lengths += 1;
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
                        let used = OPEN | bits as u32 | (bits as u32 + missing) << 9;
                        let e = e | LONG | missing << 16 | (known as u32) << 19;
                        table[at & MASK] = if missing <= MISSING_MAX { e | used } else { e };
                        continue;
                    }
                    table[at & MASK] = e | uses(bits as u32);
                    let len = (e >> 24) + MIN_MATCH as u32;
                    if len <= SHORT_MATCH as u32 {
                        let e = len << 24 | uses(bits as u32);
                        table[at & MASK] = e;
                        places[num & 511] = at as u32;
                        adds[num & 511] = e.wrapping_sub(NO_OFFSET);
                        num += 1;
                    }
                }
            }
            start[bits + 1] = num;

            for n in 1..bits {
                let firsts = places[start[n] & 511..].iter().take(code.num_literals(n) as usize);
                for second in start[bits - n]..start[bits - n + 1] {
                    let at = places[second & 511] << n;
                    let add = adds[second & 511].wrapping_add(LITERAL + uses(n as u32));
                    for &first in firsts.clone() {
                        table[(at | first) as usize & MASK] = (first & 0xff_0000).wrapping_add(add);
                    }
                }
            }
        }

        // If all codes that start like an index are literals of n bits, a lane can skip them. The upper half of the entry says
        // where the first one is.
        for n in LITLEN_BITS + 1..=MAX_CODELEN {
            no_unrolling();
            let end = v + ((code.num_literals(n) as usize) << (16 - n));
            for i in v.div_ceil(16)..end / 16 {
                let first = code.first(n) + (((i << 4) - v) >> (16 - n));
                table[(reverse8(i << 4) << 8 | reverse8(i >> 4)) & MASK] |=
                    OPEN | (n as u32) << 9 | (first as u32) << 16;
            }
            v += (code.count(n) as usize) << (16 - n);
        }
    }
}

/// Space for tables that are only needed for a moment
struct Moment {
    literals: [u32; 1 << OFFSET_BITS],
    /// What the next 8 bits stand for where the offset's code would be: first for steps with an offset, and then for those that
    /// take another literal there
    columns: [Columns; 2],
}

/// Fills `columns` and `offset_x`. The offsets' own table is `offset`.
fn set_columns(moment: &mut Moment, offset: &[u32; 1 << OFFSET_BITS], codes: &Codes, xs: &mut [u64; REPLAY_CODES]) {
    let Moment { literals, columns: [first, second] } = moment;
    fill(literals, codes.litlen());
    for (i, (e, l)) in offset.iter().zip(literals).enumerate() {
        let (total, code, is_long) = (e & 63, e >> 9 & 15, e & LONG != 0);
        let x = offset_x(e >> 16, total, total - code);
        first[i] = if is_long { 0 } else { offset_column(x, total, code) };
        let (text, n) = if MORE_LITERALS && *l >> 6 & 3 == 1 { (1 << 8 | *l >> 16, *l & 63) } else { (0, 0) };
        let y = offset_x(DUMMY_OFFSET as u32 | text, n, 0);
        second[i] = literal_column(y, n);
        if let Some(both) = xs.get_mut(i) {
            *both = if is_long { OFFSET_LONG } else { x } as u64 | (y as u64) << 32;
        }
    }
}

lanes_fn! {
    /// Builds what only the lanes and the replay of their records need, and finds out what they can expect. This comes after
    /// [`build`](Tables::build), with the same codes.
    pub(super) fn build_for_lanes(t: &mut Tables) {
        let Tables { offset, codes, more, .. } = t;
        let mut moment = Moment { literals: [0; 1 << OFFSET_BITS], columns: [[0; 1 << OFFSET_BITS]; 2] };
        set_columns(&mut moment, offset, codes, &mut more.offset_x);
        let shortest = more.set_expectations(codes);
        more.step_bits.build(&mut moment.columns, shortest);
    }
}

#[cfg(test)]
mod tests {
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    use super::super::lanes_plain::Loop;
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    use super::super::lanes_x86::Loop;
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
        let mut small: Box<Small> = zeroed().unwrap();
        let mut large: Box<Large> = zeroed().unwrap();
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
            small.codes.set(286, 316, |sym| if sym < 286 { litlen[sym] } else { offset[sym - 286] });
            let (litlen, offset) = (sorted(&litlen), sorted(&offset));
            for is_large in [false, true] {
                let mut t = small.build(is_large.then_some(&mut large));
                if let (Built::Large(t), Some(cpu)) = (&mut t, Loop::cpu()) {
                    build_for_lanes(cpu, t);
                }
                for low in (0..1 << 13).step_by(step) {
                    check(t.view(), &litlen, &offset, r.next() << 13 | low);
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
        let mut own = None;
        let t = STATIC.get(&mut own).unwrap();
        for low in (0..1 << 14).step_by(step) {
            check(View::Static(t), &litlen, &offset, r.next() << 14 | low);
        }
    }
}
