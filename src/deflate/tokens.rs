//! The literals and matches of a block as a list of tokens, which gets counted and then written.
//!
//! A token is a literal, a match, or half of a long match. Bits 16 to 26 are the number of an entry in the table of
//! codewords (see [`table`](super::table)), so that one lookup is enough for most matches. The 16 bits below are the
//! extra bits of an offset, as many as it has, followed by zeros.
//!
//! The list has parts, which begin with 4 words: how many tokens follow, how often the last two of them are repeated
//! (for matches of thousands of bytes), and which literals come after them, that are read right from the input: where
//! they start in the block, and how many groups of 6 there are. That is for long runs only, because each new part costs
//! a few mispredicted branches.
use super::block::{Matches, split};
use super::simd::{self, BATCH, Batch, Cpu};
use super::tables::*;
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;

/// The number of an entry is above these bits.
pub(crate) const ENTRY: u32 = 16;
/// The size of the table, which is a power of two that is large enough
pub(crate) const ENTRIES: usize = 2048;
/// The first entries are those of all symbols: literals, the end of the block, lengths, and offsets in their columns.
pub(crate) const LENGTHS: usize = EOB + 1;
pub(crate) const OFFSETS: usize = NUM_LITLEN;
/// An entry with no bits: a column that no offset has
pub(crate) const NOTHING: usize = OFFSETS + 2;
/// A bit for each of the others, in the 64 symbols that end with them
pub(crate) const OFFSET_COLUMNS: u64 = !0 << (OFFSETS % 64) & !(1 << (NOTHING % 64));
/// Matches of 3 to 34 bytes: a row for each length, with the columns of the offsets
pub(crate) const MATCHES: usize = SYMBOLS;
pub(crate) const ROWS: usize = 32;

/// Literals in a group. A codeword has 15 bits at most, but 6 of them hardly ever more than fit in a register.
pub(crate) const GROUP: usize = 6;
const LONG_RUN: usize = 64;
/// What has to be added to the bits of a match: the first row is for matches of 3 bytes, and the exponent of 0 is 253.
const FIRST: u32 = (MATCHES as u32 - 3 * COLUMNS as u32).wrapping_sub(253) << ENTRY;
pub(crate) const HEAD: usize = 4;
/// How many words the longest match needs, with the literals after it: 2 to fill up the part, its first pair, a new
/// head, two more pairs, and the literals. That's one more than there can be, so a batch leaves room for what ends the
/// list.
const MOST_WORDS: usize = 2 + 2 + HEAD + 4 + LONG_RUN;

/// Large enough for most blocks. Others are taken in several pieces.
const CAPACITY: usize = 1 << 16;
/// The words are in little-endian order, because some of them are read across their borders. Up to 16 words are written
/// at once.
pub(crate) type List = [[u8; 4]; CAPACITY + 16];

/// Puts some words into the list.
#[inline(always)]
fn put<const N: usize>(list: &mut List, at: usize, words: [u32; N]) {
    const { assert!(N <= 16) };
    let to: &mut [[u8; 4]; N] = list[at % CAPACITY..].first_chunk_mut().unwrap();
    for i in 0..N {
        to[i] = words[i].to_le_bytes();
    }
}

/// Puts the tokens of 8 literals into a list, which has 16 words more than a power of two.
#[inline(always)]
pub(crate) fn put_literals<const N: usize>(list: &mut [[u8; 4]; N], at: usize, bytes: &[u8; 8]) {
    const { assert!((N - 16).is_power_of_two()) };
    let to: &mut [[u8; 4]; 8] = list[at % (N - 16)..].first_chunk_mut().unwrap();
    for i in 0..8 {
        to[i] = ((bytes[i] as u32) << ENTRY).to_le_bytes();
    }
}

/// A part of the list
pub(crate) struct Part<'a> {
    /// A multiple of 3, after the 4 words of the head
    pub(crate) tokens: &'a [[u8; 4]],
    /// How often to repeat the last two tokens
    pub(crate) repeats: u32,
    pub(crate) literals: &'a [[u8; GROUP]],
}

/// The parts of a list that has `end` words
#[inline(always)]
pub(crate) fn parts<'a>(list: &'a [[u8; 4]], end: usize, block: &'a [u8]) -> impl Iterator<Item = Part<'a>> {
    let mut rest = &list[..end];
    core::iter::from_fn(move || {
        let [count, repeats, start, groups] = rest.first_chunk()?.map(u32::from_le_bytes);
        let (tokens, after) = rest.split_at(HEAD + count as usize);
        rest = after;
        let literals = block[start as usize..].as_chunks().0;
        Some(Part { tokens, repeats, literals: &literals[..groups as usize] })
    })
}

/// Goes through a block and makes its tokens.
pub(crate) struct Maker<'a> {
    /// Everything up to the end of the block
    input: &'a [u8],
    /// Where the block starts
    from: usize,
    matches: &'a Matches<'a>,
    /// The next match to look at
    next: usize,
    /// Where the current part of the list starts
    part: usize,
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn fill_avx2(cpu: Avx2, maker: &mut Maker, list: &mut List, batch: &mut Batch) -> (usize, bool) {
    maker.fill_with(Cpu { avx2: Some(cpu) }, list, batch)
}}

impl<'a> Maker<'a> {
    pub(crate) fn new(input: &'a [u8], from: usize, matches: &'a Matches<'a>) -> Maker<'a> {
        Maker { input, from, matches, next: 0, part: 0 }
    }

    /// Makes tokens until all are done or the list is full. Returns how many words it has, and whether that was all.
    pub(crate) fn fill(&mut self, list: &mut List, batch: &mut Batch) -> (usize, bool) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if let Some(cpu) = Avx2::get() {
            return fill_avx2(cpu, cpu, self, list, batch);
        }
        self.fill_with(Cpu::PLAIN, list, batch)
    }

    #[inline(always)]
    fn fill_with(&mut self, cpu: Cpu, list: &mut List, batch: &mut Batch) -> (usize, bool) {
        self.part = 0;
        let (mut at, m) = (HEAD, self.matches);
        if self.next == 0 {
            let start = if m.count == 0 { self.input.len() } else { m.base + m.start[0] as usize };
            at = self.literals(list, at, self.from, start - self.from);
        }
        // Where matches end, from `base` on
        let bytes = &self.input[m.base..];
        while self.next < m.count {
            if at > CAPACITY - BATCH * MOST_WORDS {
                self.close(list, at, 0, 0, 0);
                return (self.part, false);
            }
            let (first, count) = (self.next, (m.count - self.next).min(BATCH));
            let mut special = simd::prepare(cpu, m, first, count, 34, FIRST, batch);
            self.next += count;
            if self.next == m.count {
                // There is no next match.
                let last = (count - 1) % BATCH;
                let literals = self.input.len() - (m.base + m.end[m.count - 1] as usize);
                let place = &mut batch.literals.as_flattened_mut()[last];
                *place = *place & simd::LONG | literals as u32;
            }
            let (tokens, literals, end) =
                (batch.tokens.as_flattened(), batch.literals.as_flattened(), batch.end.as_flattened());
            // The last one always counts as special, so that nothing is left behind the loop.
            special = special & (!0 >> (BATCH - count)) | 1 << (count - 1);
            // Most matches are short, and followed by another match, so many can be copied at once. `shift` is how much
            // further they are in the list.
            let (mut from, mut shift) = (0, at);
            let most = at + BATCH * (MOST_WORDS - 1);
            while special != 0 {
                let i = special.trailing_zeros() as usize;
                special &= special - 1;
                loop {
                    put::<8>(list, shift + from, *tokens[from % BATCH..].first_chunk().unwrap());
                    from += 8;
                    if likely(from > i) {
                        break;
                    }
                }
                from = i + 1;
                let (mut count, p) = (literals[i % BATCH] as usize, end[i % BATCH] as usize);
                loop {
                    if likely(count < LONG_RUN)
                        && let Some(bytes) = bytes.get(p..p + LONG_RUN)
                    {
                        let groups = bytes.as_chunks::<8>().0;
                        put_literals(list, shift + from, &groups[0]);
                        if count > 8 {
                            for k in 1..4 {
                                put_literals(list, shift + from + 8 * k, &groups[k]);
                            }
                            if count > 32 {
                                for k in 4..LONG_RUN / 8 {
                                    put_literals(list, shift + from + 8 * k, &groups[k]);
                                }
                            }
                        }
                        shift += count;
                    } else if count < simd::LONG as usize {
                        shift = self.literals(list, shift + from, m.base + p, count) - from;
                    } else {
                        shift = self.long_match(list, shift + from - 1, first + i) - from;
                        count -= simd::LONG as usize;
                        continue;
                    }
                    break;
                }
            }
            at = shift + count;
            debug_assert!(at <= most);
        }
        put(list, at, [(EOB as u32) << ENTRY]);
        self.close(list, at + 1, 0, 0, 0);
        (self.part, true)
    }

    /// The tokens for any number of literals
    #[inline(never)]
    fn literals(&mut self, list: &mut List, mut at: usize, from: usize, count: usize) -> usize {
        let long = count >= LONG_RUN;
        let bytes = &self.input[from..][..if long { count % GROUP } else { count }];
        for chunk in bytes.chunks(8) {
            let mut all = [0; 8];
            all[..chunk.len()].copy_from_slice(chunk);
            put_literals(list, at, &all);
            at += chunk.len();
        }
        if long { self.close(list, at, 0, from + bytes.len() - self.from, count / GROUP) } else { at }
    }

    /// The tokens for a match of more than 34 bytes, which has the number i, instead of the one that is there
    #[inline(never)]
    fn long_match(&mut self, list: &mut List, mut at: usize, i: usize) -> usize {
        let len = self.matches.end[i].wrapping_sub(self.matches.start[i]) as usize;
        // A row has as many entries as there are columns.
        let offset = u32::from_le_bytes(list[at % CAPACITY]) % ((COLUMNS as u32) << ENTRY) | (OFFSETS as u32) << ENTRY;
        if len <= MAX_MATCH {
            put(list, at, [length_token(len), offset]);
            return at + 2;
        }
        let (full, rest) = split(len);
        if full > 1 {
            // The number of tokens before the last two has to be 1 more than a multiple of 3.
            put(list, at, [(NOTHING as u32) << ENTRY; 3]);
            at = self.part + HEAD + (at - self.part - HEAD + 1) / 3 * 3 + 1;
        }
        for len in [full.min(1) * MAX_MATCH, rest[0], rest[1]] {
            if len != 0 {
                put(list, at, [length_token(len), offset]);
                at += 2;
            }
            if len == MAX_MATCH && full > 1 {
                at = self.close(list, at, full as u32 - 1, 0, 0);
            }
        }
        at
    }

    /// Ends the part, and returns where the tokens of the next one start.
    #[inline(never)]
    fn close(&mut self, list: &mut List, at: usize, repeats: u32, literals: usize, groups: usize) -> usize {
        put(list, at, [(NOTHING as u32) << ENTRY; 3]);
        let tokens = (at - self.part - HEAD).next_multiple_of(3);
        put(list, self.part, [tokens as u32, repeats, literals as u32, groups as u32]);
        self.part += HEAD + tokens;
        self.part + HEAD
    }
}

/// The token of a length without an offset
fn length_token(len: usize) -> u32 {
    let (slot, extra) = length_slot(len - MIN_MATCH);
    ((LENGTHS + slot) as u32) << ENTRY | ((len - MIN_MATCH) << (ENTRY - extra)) as u32 & 0xffff
}
/// The number of a token's entry
#[inline(always)]
pub(crate) fn index(token: &[u8; 4]) -> usize {
    u16::from_le_bytes(*token.last_chunk().unwrap()) as usize % ENTRIES
}
