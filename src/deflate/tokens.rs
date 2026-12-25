//! The literals and matches of a block as a list of tokens, which gets counted and then written.
//!
//! A token is a literal, a match, or half of a long match. Bits 16 to 26 are the number of an entry in the table of
//! codewords (see [`table`](super::table)), so that one lookup is enough for most matches. The 16 bits below are the
//! extra bits of an offset, as many as it has, followed by zeros.
//!
//! The list has parts, which begin with 3 words: how many tokens follow, and which literals come after them, that are read
//! right from the input: the lowest 32 bits of their position, and how many there are. That is for long runs only, because
//! each new part costs a few mispredicted branches. The tokens of a part, as well as its literals, are whole groups of what
//! gets written at once.
use super::block::Matches;
use super::simd::{VECTORS, used};
use super::table::Table;
use super::tables::*;
use super::write::whole_entry;
use crate::common::*;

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

/// The longest codeword that a literal or a length gets. The output isn't any larger than with 15 bits, which DEFLATE allows.
pub(crate) const LITLEN_LIMIT: u32 = 14;
/// Literals in a group. With this limit, it always fits in one word.
pub(crate) const GROUP: usize = 4;
/// Tokens in a group, which hardly ever have more bits than fit in one word
pub(crate) const TRIPLE: usize = 3;
const LONG_RUN: usize = 64;
/// What has to be added to the bits of a match: the first row is for matches of 3 bytes, and the exponent of 0 is 253.
const FIRST: u32 = (MATCHES as u32 - 3 * COLUMNS as u32).wrapping_sub(253) << ENTRY;
/// The words in front of the tokens of a part
pub(crate) const HEAD: usize = 3;
/// The most words that a match and the literals after it need: two pairs, the literals, and the head of a new part, before which
/// the last group gets filled up.
const MOST_WORDS: usize = 4 + TRIPLE + HEAD + LONG_RUN;
/// The most words for the literals before some matches, a batch of them, and what follows it, in a piece of so many bytes. A
/// long match has more than two pairs, but all others are for 258 bytes, so they are less than two words for each 256.
pub(crate) const fn most_words(bytes: usize) -> usize {
    (BATCH + 2) * MOST_WORDS + bytes / 128
}

pub(crate) const CAPACITY: usize = 1 << 16;
/// The words are in little-endian order, because some of them are read across their borders. Up to 16 words are written
/// at once.
pub(crate) type List = [[u8; 4]; CAPACITY + 16];

/// Matches are looked at in batches of this size.
pub(super) const BATCH: usize = 64;
/// This and the number of literals after it are the same for a match that is too long for a row of the table.
const LONG: u32 = 1 << 31;

zeroable! {
    /// What the next step needs to know about a batch of matches
    pub(crate) struct Batch {
        /// The token that a match has if it isn't too long. There is some room behind them, because 8 are read at once.
        tokens: [u32; BATCH + 8],
        /// The number of literals before the next match, plus [`LONG`] if this one is too long
        literals: [u32; BATCH],
    }
}

/// The next matches, up to 64. If there are fewer, then anything can follow.
struct Next<'a> {
    start: &'a [u32; BATCH + 1],
    end: &'a [u32; BATCH + 1],
    offset: &'a [u32; BATCH + 1],
    /// The number of the last one, and how many literals follow it
    last: usize,
    literals: usize,
    /// The input from where all positions are counted
    bytes: &'a [u8],
}

for_all_cpus! {
#[inline(always)]
fn prepare(batch: &mut Batch, next: &Next) -> () {
    let after = next.start[1..].as_chunks::<8>().0;
    let from = next.start.as_chunks::<8>().0.iter().zip(after).zip(next.end.as_chunks::<8>().0);
    let to = batch.tokens.as_chunks_mut::<8>().0.iter_mut().zip(batch.literals.as_chunks_mut::<8>().0);
    for ((((start, after), end), offset), (tokens, literals)) in from.zip(next.offset.as_chunks::<8>().0).zip(to) {
        no_unrolling();
        for i in 0..8 {
            let len = end[i].wrapping_sub(start[i]);
            // A float has the offset's column in its exponent and the highest bit below it, and then the extra bits.
            tokens[i] = (len << 21).wrapping_add(float(offset[i].wrapping_sub(1)) >> 6).wrapping_add(FIRST);
            let long = (len as i32 >= (MIN_MATCH + ROWS) as i32) as u32;
            literals[i] = after[i].wrapping_sub(end[i]) | long << 31;
        }
    }
}}

/// The bits of `x` as a float, or those of 0.75 instead of 0
#[inline(always)]
fn float(x: u32) -> u32 {
    if VECTORS {
        return (x as i32 as f32).max(0.75).to_bits();
    }
    let zeros = x.leading_zeros();
    if x == 0 { 253 << 22 } else { ((158 - zeros) << 23) + (x << zeros << 1 >> 9) }
}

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

/// The tokens in each part of a list, behind the words of its head, and the literals after them. `block` starts at the
/// position `from` of the input, and they are all in it. Otherwise, this would end too early.
#[inline(always)]
pub(crate) fn parts<'a>(
    words: &'a [[u8; 4]],
    block: &'a [u8],
    from: usize,
) -> impl Iterator<Item = (&'a [[u8; 4]], &'a [u8])> {
    let mut rest = words;
    core::iter::from_fn(move || {
        let [count, start, literals]: [_; HEAD] = rest.first_chunk()?.map(u32::from_le_bytes);
        let tokens;
        (tokens, rest) = rest.split_at_checked(HEAD + count as usize)?;
        let start = if literals == 0 { 0 } else { start.wrapping_sub(from as u32) as usize };
        Some((tokens, block.get(start..)?.get(..literals as usize)?))
    })
}

/// Goes through a piece of the input and makes its tokens.
pub(crate) struct Maker<'a> {
    /// Everything up to the end of the piece
    input: &'a [u8],
    /// How far the tokens go
    pub(crate) at: usize,
    matches: &'a Matches<'a>,
    /// The next match to look at
    next: usize,
    /// Where the current part of the list starts
    part: usize,
    /// How many of the literals in the list's parts aren't tokens
    pub(crate) direct: usize,
}

impl<'a> Maker<'a> {
    pub(crate) fn new(input: &'a [u8], from: usize, matches: &'a Matches<'a>) -> Maker<'a> {
        Maker { input, at: from, matches, next: 0, part: 0, direct: 0 }
    }

    /// Where the next match starts, or the end if there is none
    #[inline(never)]
    fn next_match(&self) -> usize {
        let m = self.matches;
        if self.next == m.count { self.input.len() } else { m.base + m.start[self.next] as usize }
    }

    /// Makes tokens until all are done or the list is full. They begin at the word `start` of the list, behind which there has
    /// to be some room. Returns where they end, and whether that was all.
    #[inline(never)]
    pub(crate) fn fill(&mut self, list: &mut List, start: usize, batch: &mut Batch) -> (usize, bool) {
        (self.part, self.direct) = (start, 0);
        let mut at = self.literals(list, start + HEAD, self.at, self.next_match() - self.at);
        let m = self.matches;
        let room = most_words(self.input.len() - self.at);
        while self.next < m.count && at + room <= CAPACITY + MOST_WORDS {
            let [start, end, offset] = [m.start, m.end, m.offset].map(|list| batch_of(list, self.next));
            let last = (m.count - self.next - 1).min(BATCH - 1);
            self.next += last + 1;
            let literals = self.next_match() - (m.base + end[last] as usize);
            let next = Next { start, end, offset, last, literals, bytes: &self.input[m.base..] };
            at = next_matches(self, list, at, batch, &next);
            debug_assert!(at + MOST_WORDS <= CAPACITY);
        }
        self.close(list, at, 0, 0);
        self.at = self.next_match();
        (self.part, self.next == m.count)
    }

    /// The tokens for any number of literals
    #[inline(never)]
    fn literals(&mut self, list: &mut List, mut at: usize, from: usize, count: usize) -> usize {
        if count < LONG_RUN {
            return self.few_literals(list, at, from, count);
        }
        // What is left behind the groups of literals belongs to the next part.
        let direct = count / GROUP * GROUP;
        at = self.close(list, at, from, direct);
        self.few_literals(list, at, from + direct, count - direct)
    }
    #[inline(never)]
    fn few_literals(&self, list: &mut List, at: usize, from: usize, count: usize) -> usize {
        for (i, &byte) in self.input[from..from + count].iter().enumerate() {
            no_unrolling();
            list[(at + i) % CAPACITY] = ((byte as u32) << ENTRY).to_le_bytes();
        }
        at + count
    }

    /// Ends the part, and returns where the tokens of the next one start.
    #[inline(never)]
    fn close(&mut self, list: &mut List, at: usize, from: usize, literals: usize) -> usize {
        // The last group gets filled up with tokens that have no bits.
        put(list, at, [(NOTHING as u32) << ENTRY; TRIPLE - 1]);
        let tokens = ((at - self.part - HEAD) as u32).next_multiple_of(TRIPLE as u32);
        put(list, self.part, [tokens, from as u32, literals as u32]);
        self.direct += literals;
        self.part += HEAD + tokens as usize;
        self.part + HEAD
    }
}

/// The next matches in one of the three lists
#[inline(never)]
fn batch_of(list: &[u32], from: usize) -> &[u32; BATCH + 1] {
    list.get(from..).and_then(|rest| rest.first_chunk()).expect("no room behind the matches")
}

/// Makes the tokens of the next matches and of the literals after each of them, from the word `at` of the list on. Returns
/// where they end.
#[inline(never)]
fn next_matches(maker: &mut Maker, list: &mut List, at: usize, batch: &mut Batch, next: &Next) -> usize {
    prepare(batch, next);
    // The last one always counts as special, so that nothing is left behind the loop. Its number of literals isn't right yet.
    let last = next.last % BATCH;
    let mut special = used(&batch.literals) & (!0 >> (BATCH - 1 - last)) | 1 << last;
    batch.literals[last] = batch.literals[last] & LONG | next.literals as u32;
    // Most matches are short, and followed by another match, so many can be copied at once. `shift` is how much further
    // they are in the list.
    let (mut from, mut shift) = (0, at);
    while special != 0 {
        let i = special.trailing_zeros() as usize;
        special &= special - 1;
        loop {
            put::<8>(list, shift + from, *batch.tokens[from % BATCH..].first_chunk().unwrap());
            from += 8;
            if likely(from > i) {
                break;
            }
        }
        from = i + 1;
        let (mut count, p) = (batch.literals[i % BATCH] as usize, next.end[i % BATCH] as usize);
        loop {
            if likely(count < LONG_RUN)
                && let Some(bytes) = next.bytes.get(p..p + LONG_RUN)
            {
                let groups = bytes.as_chunks::<8>().0;
                put_literals(list, shift + from, &groups[0]);
                if count > 8 {
                    let more = if count > 32 { &groups[1..] } else { &groups[1..4] };
                    for (k, group) in more.iter().enumerate() {
                        no_unrolling();
                        put_literals(list, shift + from + 8 + 8 * k, group);
                    }
                }
                shift += count;
                break;
            } else if count < LONG as usize {
                shift = maker.literals(list, shift + from, maker.matches.base + p, count) - from;
                break;
            }
            shift = long_match(list, shift + from - 1, p - next.start[i % BATCH] as usize) - from;
            count -= LONG as usize;
        }
    }
    shift + from
}

/// The token of an offset alone, from that of any match with it. A row has as many entries as there are columns.
fn lone_offset(token: u32) -> u32 {
    token % ((COLUMNS as u32) << ENTRY) | (OFFSETS as u32) << ENTRY
}

/// The token of a length alone, up to 258
fn lone_length(len: usize) -> u32 {
    let (slot, extra) = length_slot(len - MIN_MATCH);
    ((LENGTHS + slot) as u32) << ENTRY | ((len - MIN_MATCH) << (ENTRY - extra)) as u32 & 0xffff
}

/// How much of a match that has so many bytes left becomes the next one of the block. What is left then has at least 3 bytes again.
pub(crate) fn next_len(left: usize) -> usize {
    if left > MAX_MATCH { MAX_MATCH.min(left - MIN_MATCH) } else { left }
}

/// Puts the tokens of a match with more than 34 bytes into the list, two for up to 258 bytes, instead of the one that is there.
/// Returns where they end.
#[inline(never)]
fn long_match(list: &mut List, mut at: usize, mut left: usize) -> usize {
    let offset = lone_offset(u32::from_le_bytes(list[at % CAPACITY]));
    while left != 0 {
        let len = next_len(left);
        put(list, at, [lone_length(len), offset]);
        at += 2;
        left -= len;
    }
    at
}

/// The codewords of a match with up to 258 bytes, without a list, for [`Tail::append`](super::bits::Tail::append)
#[inline(never)]
pub(crate) fn match_entry(table: &Table, len: usize, offset: u32) -> (u64, u64) {
    let offset = lone_offset((float(offset.wrapping_sub(1)) >> 6).wrapping_add(FIRST));
    let [length, offset] = [lone_length(len), offset].map(|token| whole_entry(table, token.to_le_bytes()));
    ((length & !63) >> (offset & 63) | offset, length + (offset & 63))
}

/// The number of a token's entry
#[inline(always)]
pub(crate) fn index(token: &[u8; 4]) -> usize {
    u16::from_le_bytes(*token.last_chunk().unwrap()) as usize % ENTRIES
}
