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
//! - for the lanes, and for large inputs in general: [`LITLEN_BITS`] index bits. A length's extra bits are part of the
//!   index, and bits 0–5 and 9–12 are the same. Only lengths over [`SHORT_MATCH`] are `SPECIAL`, so the number of bytes is
//!   always bits 6–7 plus bits 24–31, if there is an offset.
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
/// What [`View::flat`] is about: the bits used, and what the entry has
pub(super) const FLAT_MASK: u32 = 63 | SPECIAL | NO_OFFSET;
/// The part of an entry that is the row of `step_bits`
pub(super) const ROW: u32 = 0x1f00;
pub(super) const SHORT_MATCH: usize = 32;
/// Where an entry without an offset copies from
pub(super) const DUMMY_OFFSET: usize = 1024;
/// In `offset_x`: the code is too long, or invalid.
pub(super) const OFFSET_LONG: u32 = 0x20;
/// Whether the records of the lanes have an `x` (see `replay/mod.rs`). Only the loop for x86-64 is faster without.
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
zeroable! {
    /// What never changes. It takes less room as code that makes it.
    pub(super) struct Constants {
        /// The entries of all symbols that aren't literals, in the order of their numbers, without what [`uses`] adds, but with the
        /// number of extra bits: the end of the block, lengths, offsets (at [`OFFSETS`]), and between them [`REPEATS`]
        others: [u32; 64],
        /// All bytes with their bits in reverse order
        reversed: [u8; REVERSED],
    }
}
/// This is empty where the CPU has an instruction for it.
const REVERSED: usize = 256 * !cfg!(target_arch = "aarch64") as usize;
impl Constants {
    pub(super) fn make(&mut self) {
        if self.others[0] == 0 {
            self.first();
        }
    }
    #[cold]
    #[inline(never)]
    fn first(&mut self) {
        for i in 0..self.reversed.len() / 8 {
            no_unrolling();
            // Of eight in a row, the lowest three bits become the highest ones.
            let same = (self.reversed[i] >> 3) as u64 * 0x0101_0101_0101_0101;
            put(&mut self.reversed, 8 * i, (0xe060_a020_c040_8000 | same).to_le_bytes());
        }
        let (mut length, mut offset) = (SPECIAL, 1 << 16);
        for i in 0..30 {
            no_unrolling();
            // Every fourth length has one more extra bit, and every second offset.
            let extra = [i as u32 / 4, i as u32 / 2].map(|n| n.saturating_sub(1));
            self.others[1 + i] = length | extra[0];
            self.others[OFFSETS - EOB + i] = offset | extra[1];
            length = length.wrapping_add(1 << 24 << extra[0]);
            offset += 1 << 16 << extra[1];
        }
        // What doesn't follow that rule
        self.others[0] = SPECIAL | NO_OFFSET;
        self.others[285 - EOB] = SPECIAL | 255 << 24;
        self.others[REPEATS[0] - EOB] = 2 << 24 | 16 << 16 | 2;
        self.others[REPEATS[1] - EOB] = 2 << 24 | 3;
        self.others[REPEATS[2] - EOB] = 10 << 24 | 7;
        self.others[63] = UNKNOWN;
    }
    #[inline(always)]
    fn other(&self, symbol: u16) -> u32 {
        self.others[symbol as usize % 64]
    }
    /// The entry of any symbol, without what [`uses`] adds
    #[inline(always)]
    pub(super) fn entry(&self, symbol: u16) -> u32 {
        // Literals come first among the codes of one length, and the CPU couldn't guess where they end.
        core::hint::select_unpredictable(symbol < EOB as u16, LITERAL | (symbol as u32) << 16, self.other(symbol))
    }
    /// The lowest 8 bits of v in reverse order
    #[inline(always)]
    fn reverse8(&self, v: usize) -> usize {
        if REVERSED == 0 { (v as u8).reverse_bits() as usize } else { self.reversed[v % REVERSED] as usize }
    }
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
    /// What is needed for any block
    #[repr(C, align(64))]
    pub(super) struct Small {
        pub(super) litlen: [u32; 1 << SMALL_BITS],
        offset: [u32; 1 << OFFSET_BITS],
        pub(super) codes: Codes,
    }
}
/// The tables of static blocks. The whole program shares them, so that a decompressor that is only used for a few bytes costs next to
/// nothing.
pub(super) static STATIC: Once<Small> = Once::new();
impl Constant for Small {
    fn make(&mut self) {
        self.codes.set_static(self.litlen.first_chunk_mut().unwrap());
        self.build(None);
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
        /// How many of 2^15 symbols a compressor expected to be matches of more than 16 bytes, and of more than 32
        pub(super) longer: [u32; 2],
    }
}
/// All tables of a large block
pub(super) struct Tables<'a> {
    pub(super) offset: &'a [u32; 1 << OFFSET_BITS],
    pub(super) codes: &'a Codes,
    pub(super) more: &'a mut Large,
    /// See [`View::flat`].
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
    /// Space for [`build_pairs`](Large::build_pairs)
    #[repr(C, align(64))]
    pub(super) struct Scratch {
        /// What can come second in an entry: all literals, and all lengths up to [`SHORT_MATCH`]. These are where its own
        /// entry is, in bits 16–23 which literal it is, and what it adds to the entry of a literal in front of it.
        places: [u32; 512],
        adds: [u32; 512],
        /// Where those that use n bits start in both. Literals come first.
        starts: [u32; 16],
        /// The codes of all length symbols, and their entries
        lengths: [[u32; 2]; 32],
    }
}

/// The tables for decoding one position at a time
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    /// The number of its entries is a power of two.
    pub(super) litlen: &'a [u32],
    pub(super) offset: &'a [u32; 1 << OFFSET_BITS],
    /// For those that are longer than the index
    codes: &'a Codes,
    /// How several literals can be decoded at once: [`EIGHTS`], or what nearly all entries of `litlen` have in common in
    /// bits 0–8, or 0 if there is no such thing
    pub(super) flat: u32,
}
/// The literals of static blocks have 8 or 9 bits.
pub(super) const EIGHTS: u32 = 1 << 31;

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
    let c = &code.codes.constants;
    *table.first_chunk_mut().unwrap() = [UNKNOWN; 16];
    let mut v = 0; // the next code, as the highest of 16 bits
    for n in 1..=table.len().trailing_zeros() as usize {
        double(table, 1 << (n - 1));
        for &symbol in code.of_length(n) {
            table[c.reverse8(v) << 8 | c.reverse8(v >> 8)] = c.entry(symbol) + uses(n as u32);
            v += 1 << (16 - n);
        }
    }
}

/// Makes a table twice as large: for one more bit in the index, which doesn't change the entries so far.
#[inline(never)]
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

/// The entry of a code with any number of bits, unless that is invalid
#[inline(never)]
fn any_entry(table: &[u32], code: Code, b: u64) -> Option<u32> {
    let e = table[b as usize & (table.len() - 1)];
    if e & UNKNOWN == UNKNOWN { code.find(b).filter(|e| e & UNKNOWN != UNKNOWN) } else { Some(e) }
}

impl View<'_> {
    /// Decodes the step that starts at the lowest bit of `b`, which needs [`STEP_BITS_MAX`] bits. Codes can be of any
    /// length. If one is invalid, the result is the number of bits in front of it.
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        let e = any_entry(self.litlen, self.codes.litlen(), b).ok_or(0u32)?;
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
        let o = any_entry(self.offset, self.codes.offset(), b).ok_or(s.bits)?;
        s.offset = ((o >> 16) + extra(b, o)) as usize;
        s.bits += o & 63;
        Ok(s)
    }
}

/// Neoverse CPUs are better than others at one symbol after the other, above all at literals.
pub(super) const ARM_SERVER: bool = cfg!(all(target_arch = "aarch64", not(target_vendor = "apple")));
/// The most index bits for smaller ones
const SMALL_BITS: usize = 11;

/// Lanes don't pay off if 19 of 20 symbols are literals with codes of less than so many bits: on x86-64, two of them fit in an entry.
/// (On Neoverse N2, they make any block with less than 5% of matches up to a third slower.)
const SHORT: usize = if ARM_SERVER {
    MAX_CODELEN + 1
} else if cfg!(target_arch = "x86_64") {
    LITLEN_BITS / 2 + 1
} else {
    1
};

/// How many bits the longest litlen code has, [`View::flat`], and whether lanes may pay off. `pairs`: whether entries can have two
/// symbols
fn shape(code: Code, pairs: bool) -> (usize, u32, bool) {
    let (mut longest, mut same, mut short) = (0, 0, 0);
    for n in 1..=MAX_CODELEN {
        no_unrolling();
        if code.count(n) != 0 {
            longest = n;
        }
        let share = code.num_literals(n) << (16 - n);
        if n < SHORT {
            short += share;
        }
        // If 39 of 40 symbols are literals with n bits, then nearly every entry has one of them, or two if there is room. If there are
        // less, lanes are better.
        if share >= (1 << 16) / 40 * 39 {
            same = n;
        }
    }
    let num = 1 + (pairs && 2 * same <= LITLEN_BITS) as u32;
    let flat = if same == 0 { 0 } else { num * same as u32 | num << 6 | NO_OFFSET };
    (longest, flat, same == 0 && short <= (1 << 16) / 20 * 19)
}

impl Small {
    /// Builds the tables from the codes. For the lanes, that still leaves [`build_for_lanes`].
    pub(super) fn build<'a>(&'a mut self, large: Option<&'a mut Large>) -> Built<'a> {
        fill(&mut self.offset, self.codes.offset());
        let (longest, flat, lanes_fit) = shape(self.codes.litlen(), large.is_some());
        if let Some(more) = large {
            return self.with_pairs(more, flat, lanes_fit);
        }
        let litlen = &mut self.litlen[..1 << longest.clamp(5, SMALL_BITS)];
        fill(litlen, self.codes.litlen());
        Built::Small(View { litlen, offset: &self.offset, codes: &self.codes, flat })
    }
    #[inline(never)]
    pub(super) fn with_pairs<'a>(&'a self, more: &'a mut Large, flat: u32, lanes_fit: bool) -> Built<'a> {
        let Small { offset, codes, .. } = self;
        more.build_pairs(codes.litlen());
        // If a length and an offset have codes of one bit, most tokens are probably the same.
        let lanes_fit = lanes_fit && !(codes.litlen().count(1) != 0 && codes.offset().count(1) != 0);
        Built::Large(Tables { offset, codes, more, flat, lanes_fit })
    }
    /// The tables of [`STATIC`]
    pub(super) fn static_view(&self) -> View<'_> {
        View { litlen: &self.litlen[..512], offset: &self.offset, codes: &self.codes, flat: EIGHTS }
    }
}

/// The codes of a block
pub(super) enum Source<'a> {
    Static(&'a Small),
    Own(&'a mut Small),
}
impl Source<'_> {
    pub(super) fn codes(&self) -> &Codes {
        match self {
            Source::Static(t) => &t.codes,
            Source::Own(t) => &t.codes,
        }
    }
    pub(super) fn build<'a>(&'a mut self, large: Option<&'a mut Large>) -> Built<'a> {
        match (self, large) {
            (Source::Own(t), large) => t.build(large),
            (Source::Static(t), Some(more)) => t.with_pairs(more, 0, true),
            (Source::Static(t), None) => Built::Small(t.static_view()),
        }
    }
}

impl Tables<'_> {
    pub(super) fn view(&self) -> View<'_> {
        View { litlen: &self.litlen, offset: self.offset, codes: self.codes, flat: self.flat }
    }

    /// Like [`View::step`]
    pub(super) fn step(&self, b: u64) -> Result<Step, u32> {
        self.view().step(b)
    }

    /// The entry that a literal with a long code would have. `e` is the one that the table has for its first bits.
    pub(super) fn long_literal(&self, e: u32, b: u32) -> u32 {
        let n = code_bits(e);
        // Where the first literal that starts like that is, and the bits behind the index
        let i = (e >> 16) as usize + self.codes.constants.reverse8((b as usize >> LITLEN_BITS) << (20 - n) & 0xff);
        self.codes.literal(i) << 16 | e & 0x1e00 | LITERAL | n as u32
    }
}

impl Large {
    /// Finds out what the block probably looks like: its compressor has made the codes to fit it. Returns the bits of the
    /// shortest litlen code.
    fn set_expectations(&mut self, codes: &Codes) -> usize {
        let code = codes.litlen();
        // All shares are times 2^15.
        let (mut bits, mut matches, mut longer, mut offset_bits) = (0, 0, [0; 2], 0);
        let mut shortest = 1;
        for n in (1..=MAX_CODELEN).rev() {
            let share = 1u32 << (15 - n);
            bits += code.num_literals(n) * share * n as u32;
            if code.count(n) != 0 {
                shortest = n;
            }
            for &symbol in codes.others(n) {
                no_unrolling();
                let e = codes.constants.other(symbol);
                let all = share * (n as u32 + (e & 63));
                if symbol >= OFFSETS as u16 {
                    offset_bits += all;
                    continue;
                }
                bits += all;
                if e & NO_OFFSET == 0 {
                    matches += share;
                    let len = (e >> 24) as usize + MIN_MATCH;
                    longer[0] += if len > 16 { share } else { 0 };
                    longer[1] += if len > 32 { share } else { 0 };
                }
            }
        }
        self.longer = longer;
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
        let Large { litlen: table, scratch: Scratch { places, adds, starts, lengths }, .. } = self;
        let c = &code.codes.constants;
        let mut num = 0;
        // Which of `lengths` use n bits with their extra bits. 12 stands for more, too.
        let mut lengths_with = [0u32; 16];
        let mut num_lengths = 0;
        let mut v = 0; // the next code, as the highest of 16 bits
        *table.first_chunk_mut().unwrap() = [UNKNOWN; 16];

        for bits in 1..=LITLEN_BITS {
            double(table, 1 << (bits - 1));
            starts[bits] = num as u32;
            let mut next = || {
                let at = c.reverse8(v) << 8 | c.reverse8(v >> 8);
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
                let (at, e) = (next(), c.other(symbol) + uses(bits as u32));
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
                let [mut at, e] = lengths[some.trailing_zeros() as usize & 31];
                some &= some - 1;
                let step = 1 << code_bits(e);
                let missing = (e & 63) - bits as u32;
                // The entry of the first length, and up to where they can come second, too
                let (mut e, short) = if missing == 0 {
                    (e >> 24 << 24 | uses(bits as u32), ((SHORT_MATCH + 1 - MIN_MATCH) as u32) << 24)
                } else {
                    let used = OPEN | bits as u32 | (bits as u32 + missing) << 9;
                    let known = (bits - code_bits(e)) as u32;
                    let more = LONG | missing << 16 | known << 19 | if missing <= MISSING_MAX { used } else { 0 };
                    (e >> 24 << 24 | more, 0)
                };
                while at >> bits == 0 {
                    table[at as usize & MASK] = e | SPECIAL;
                    if e < short {
                        let e = e + ((MIN_MATCH as u32) << 24);
                        table[at as usize & MASK] = e;
                        places[num & 511] = at;
                        adds[num & 511] = e.wrapping_sub(NO_OFFSET);
                        num += 1;
                    }
                    at += step;
                    e = e.wrapping_add(1 << 24);
                }
            }
            starts[bits + 1] = num as u32;

            for n in 1..bits {
                let firsts = places[starts[n] as usize & 511..].iter().take(code.num_literals(n) as usize);
                for second in starts[bits - n]..starts[bits - n + 1] {
                    let at = places[second as usize & 511] << n;
                    let add = adds[second as usize & 511].wrapping_add(LITERAL + uses(n as u32));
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
                table[(c.reverse8(i << 4) << 8 | c.reverse8(i >> 4)) & MASK] |=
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
    /// [`build`](Small::build), with the same codes.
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
        let t = STATIC.for_ever();
        for low in (0..1 << 14).step_by(step) {
            check(t.static_view(), &litlen, &offset, r.next() << 14 | low);
        }
        // For long blocks
        let t = t.with_pairs(&mut large, 0, true);
        for low in (0..1 << 13).step_by(step) {
            check(t.view(), &litlen, &offset, r.next() << 13 | low);
        }
    }
}
