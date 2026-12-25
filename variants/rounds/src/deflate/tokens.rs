//! The literals and matches of a block as a list of tokens, which gets counted and then written.
//!
//! A token is a literal, a match, or half of a long match. Bits 16 to 26 are the number of an entry in the table of
//! codewords (see [`table`](super::table)), so that one lookup is enough for most matches. The 16 bits below are the
//! extra bits of an offset, as many as it has, followed by zeros.
//!
//! The list has parts, which begin with 3 words: how many tokens follow, and which literals come after them, that are read
//! right from the input: their position, whose bits from 32 to 47 are above the number of tokens, and how many there are. That is
//! for long runs only, because each new part costs a few mispredicted branches. The literals of a part, as well as the tokens in
//! front of them, are whole groups of what gets counted and written at once.
use super::block::Matches;
use super::simd::{VECTORS, used};
use super::tables::*;
use crate::common::*;

/// The number of an entry is above these bits.
pub(crate) const ENTRY: u32 = 16;
/// The size of the table, which is a power of two that is large enough
pub(crate) const ENTRIES: usize = 2048;
/// The first entries are those of all symbols: literals, the end of the block, lengths, and offsets in their columns.
pub(crate) const LENGTHS: usize = EOB + 1;
pub(crate) const OFFSETS: usize = NUM_LITLEN;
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
/// What has to be added to the bits of a match: the first row is for matches of 3 bytes, and the exponent and the first bit of 1
/// are 254.
const FIRST: u32 = (MATCHES as u32 - 3 * COLUMNS as u32).wrapping_sub(254) << ENTRY;
/// The words in front of the tokens of a part
pub(crate) const HEAD: usize = 3;
/// The most words that a match and the literals after it need: two pairs, the literals, and the head of a new part
const MOST_WORDS: usize = 4 + HEAD + LONG_RUN;
/// The most words for the literals before some matches, a batch of them, and what follows it, in a piece of so many bytes. A
/// long match has more than two pairs, but all others are for 258 bytes, so they are less than two words for each 256.
pub(crate) const fn most_words(bytes: usize) -> usize {
    (BATCH + 2) * MOST_WORDS + bytes / 128
}

/// The tokens in a list end before this.
pub(crate) const CAPACITY: usize = 1 << 16;
/// The words are in little-endian order, because some of them are read across their borders.
pub(crate) type List = [[u8; 4]];
/// The part of the list where the tokens of a batch go, up to 16 words at once. It has room for all matches and the literals between
/// them, except for long ones.
type View = [[u8; 4]; BATCH * LONG_RUN + 16];
/// How long the list has to be at least for so many bytes. No token has less than one byte, and only the ends of parts have more
/// words.
pub(crate) const fn list_len(bytes: usize) -> usize {
    let most = bytes + 128;
    (if most < CAPACITY { most } else { CAPACITY }) + size_of::<View>() / 4
}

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

#[inline(always)]
fn prepare(batch: &mut Batch, next: &Next) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = crate::cpu::Avx2::get() {
        return prepare_avx2(cpu, batch, next);
    }
    prepare_in::<4>(batch, next);
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn prepare_avx2(batch: &mut Batch, next: &Next) {
    prepare_in::<8>(batch, next)
}}

/// The compiler makes vectors out of `N` steps.
#[inline(always)]
fn prepare_in<const N: usize>(batch: &mut Batch, next: &Next) {
    let after = next.start[1..].as_chunks::<N>().0;
    let from = next.start.as_chunks::<N>().0.iter().zip(after).zip(next.end.as_chunks::<N>().0);
    let to = batch.tokens.as_chunks_mut::<N>().0.iter_mut().zip(batch.literals.as_chunks_mut::<N>().0);
    for ((((start, after), end), offset), (tokens, literals)) in from.zip(next.offset.as_chunks::<N>().0).zip(to) {
        no_unrolling();
        for i in 0..N {
            let len = end[i].wrapping_sub(start[i]);
            // A float has the offset's symbol in its exponent and the highest bit below it, and then the extra bits.
            tokens[i] = (len << 21).wrapping_add(float(offset[i].wrapping_sub(1)) >> 6).wrapping_add(FIRST);
            let long = (len as i32 >= (MIN_MATCH + ROWS) as i32) as u32;
            literals[i] = after[i].wrapping_sub(end[i]) | long << 31;
        }
    }
}

/// The bits of `x` as a float, or those of 1 and 1.5 instead of 0 and 1
#[inline(always)]
fn float(x: u32) -> u32 {
    if VECTORS {
        let x = x as i32 as f32;
        return x.max(0.5 * x + 1.0).to_bits();
    }
    let zeros = x.leading_zeros();
    if x < 2 { (254 + x) << 22 } else { ((158 - zeros) << 23) + (x << zeros << 1 >> 9) }
}

/// The part of the list from the word `at` on
#[inline(never)]
fn view(list: &mut List, at: usize) -> &mut View {
    list.get_mut(at..).and_then(|rest| rest.first_chunk_mut()).unwrap()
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

/// The tokens in each part of a list, behind the words of its head, and the literals after them.
#[inline(always)]
pub(crate) fn parts<'a>(words: &'a [[u8; 4]], input: &'a [u8]) -> impl Iterator<Item = (&'a [[u8; 4]], &'a [u8])> {
    let mut rest = words;
    core::iter::from_fn(move || {
        let [count, start, literals]: [_; HEAD] = rest.first_chunk()?.map(u32::from_le_bytes);
        let tokens;
        (tokens, rest) = rest.split_at_checked(HEAD + count as usize % CAPACITY)?;
        let start = (start as u64 | (count as u64) >> 16 << 32) as usize;
        Some((tokens, input.get(start..start.wrapping_add(literals as usize))?))
    })
}

/// Goes through a piece of the input and makes its tokens.
pub(crate) struct Maker<'a> {
    /// Everything up to the end of the piece
    input: &'a [u8],
    /// How far the tokens go
    pub(crate) at: usize,
    pub(crate) matches: &'a Matches<'a>,
    /// The next match to look at
    next: usize,
    /// Where the current part of the list starts
    part: usize,
    /// How many of the literals in the list's parts aren't tokens
    pub(crate) direct: usize,
    /// A piece ends with the first batch of matches that has so many bytes or more.
    pub(crate) most: usize,
}

impl<'a> Maker<'a> {
    pub(crate) fn new(input: &'a [u8], from: usize, matches: &'a Matches<'a>) -> Maker<'a> {
        Maker { input, at: from, matches, next: 0, part: 0, direct: 0, most: usize::MAX }
    }

    /// Where the next match starts, or the end if there is none
    #[inline(always)]
    fn next_match(&self) -> usize {
        self.matches.get(self.next, self.input.len()).0
    }

    /// Makes tokens until all are done or the list is full. They begin at the word `start` of the list, behind which there has
    /// to be some room. Returns where they end, and whether that was all.
    #[inline(never)]
    pub(crate) fn fill(&mut self, list: &mut List, start: usize, batch: &mut Batch) -> (usize, bool) {
        (self.part, self.direct) = (start, 0);
        let mut at = self.literals(list, start + HEAD, self.at, self.next_match() - self.at);
        let m = self.matches;
        let room = most_words(self.input.len() - self.at);
        while self.next < m.count && at + room <= CAPACITY + MOST_WORDS && self.next_match() - self.at < self.most {
            let [start, end, offset] = [m.start, m.end, m.offset].map(|list| batch_of(list, self.next));
            let last = (m.count - self.next - 1).min(BATCH - 1);
            self.next += last + 1;
            let literals = self.next_match() - (m.base + end[last] as usize);
            let next = Next { start, end, offset, last, literals, bytes: self.input.get(m.base..).unwrap_or_default() };
            at = next_matches(self, list, at, batch, &next);
            debug_assert!(at + MOST_WORDS <= CAPACITY);
        }
        self.close(list, at, 0, 0);
        self.at = self.next_match();
        (self.part, self.next == m.count)
    }

    /// The tokens for any number of literals
    #[inline(never)]
    fn literals(&mut self, list: &mut List, mut at: usize, mut from: usize, mut count: usize) -> usize {
        if count >= LONG_RUN {
            // The first ones fill up the last group of tokens. What is left behind the groups of literals belongs to the next part.
            let fill = 2 * (at - self.part - HEAD) % TRIPLE;
            let direct = (count - fill) / (GROUP * TRIPLE) * (GROUP * TRIPLE);
            at = self.few_literals(list, at, from, fill);
            at = self.close(list, at, from + fill, direct);
            (from, count) = (from + fill + direct, count - fill - direct);
        }
        self.few_literals(list, at, from, count)
    }
    #[inline(never)]
    fn few_literals(&self, list: &mut List, at: usize, from: usize, count: usize) -> usize {
        for (to, &byte) in list[at..].iter_mut().zip(&self.input[from..from + count]) {
            no_unrolling();
            *to = ((byte as u32) << ENTRY).to_le_bytes();
        }
        at + count
    }

    /// Ends the part, and returns where the tokens of the next one start.
    #[inline(never)]
    fn close(&mut self, list: &mut List, at: usize, from: usize, literals: usize) -> usize {
        let high = (from as u64 >> 32 << 16) as usize;
        let head = [at - self.part - HEAD | high, from, literals].map(|n| (n as u32).to_le_bytes());
        view(list, self.part)[..HEAD].copy_from_slice(&head);
        (self.part, self.direct) = (at, self.direct + literals);
        at + HEAD
    }
}

/// The next matches in one of the three lists
#[inline(never)]
fn batch_of(list: &[u32], from: usize) -> &[u32; BATCH + 1] {
    // This fails if there is no room behind the matches.
    list.get(from..).and_then(|rest| rest.first_chunk()).unwrap()
}

/// Makes the tokens of the next matches and of the literals after each of them, from the word `at` of the list on. Returns
/// where they end.
#[inline(never)]
fn next_matches(maker: &mut Maker, list: &mut List, mut at: usize, batch: &mut Batch, next: &Next) -> usize {
    prepare(batch, next);
    // The last one always counts as special, so that nothing is left behind the loop. There may be no match after it, so
    // both the number of its literals and whether it is too long still have to be found out.
    let last = next.last % BATCH;
    let [low, high] = [0, 1].map(|half| used(&batch.literals.as_chunks().0[half]) as u64);
    let mut special = (low | high << 32) & (!0 >> (BATCH - 1 - last)) | 1 << last;
    let len = next.end[last].wrapping_sub(next.start[last]);
    batch.literals[last] = next.literals as u32 | if len < (MIN_MATCH + ROWS) as u32 { 0 } else { LONG };
    // Most matches are short, and followed by another match, so many can be copied at once. `shift` is how much further
    // they are in the part of the list that is in view, which can also be a bit less.
    let (mut from, mut shift) = (0, 0usize);
    let mut to = view(list, at);
    while special != 0 {
        let i = special.trailing_zeros() as usize;
        special &= special - 1;
        loop {
            let tokens: &[u32; 8] = batch.tokens[from % BATCH..].first_chunk().unwrap();
            *to[shift.wrapping_add(from) % (BATCH * LONG_RUN)..].first_chunk_mut().unwrap() =
                tokens.map(u32::to_le_bytes);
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
                let here = shift.wrapping_add(from);
                put_literals(to, here, &groups[0]);
                if count > 8 {
                    let more = if count > 32 { &groups[1..] } else { &groups[1..4] };
                    for (k, group) in more.iter().enumerate() {
                        no_unrolling();
                        put_literals(to, here.wrapping_add(8 + 8 * k), group);
                    }
                }
                shift = shift.wrapping_add(count);
                break;
            }
            // These can have any number of tokens, so the view moves on behind them.
            at = at.wrapping_add(shift).wrapping_add(from);
            let long = count >= LONG as usize;
            at = if long {
                long_match(list, at - 1, p as u32 - next.start[i % BATCH])
            } else {
                maker.literals(list, at, maker.matches.base + p, count)
            };
            (to, shift) = (view(list, at), 0usize.wrapping_sub(from));
            if !long {
                break;
            }
            count -= LONG as usize;
        }
    }
    at.wrapping_add(shift).wrapping_add(from)
}

/// The token of an offset without a length
#[inline(always)]
pub(crate) fn lone_offset(offset: u32) -> [u8; 4] {
    offset_only((float(offset.wrapping_sub(1)) >> 6).wrapping_add(FIRST))
}
/// The same from the token of a match. A row has as many entries as there are columns.
#[inline(always)]
fn offset_only(token: u32) -> [u8; 4] {
    (token % ((COLUMNS as u32) << ENTRY) | (OFFSETS as u32) << ENTRY).to_le_bytes()
}

/// Takes up to 258 bytes from those that are left of a match, and returns the token of their length.
#[inline(never)]
pub(crate) fn next_length(left: &mut u32) -> [u8; 4] {
    // What is left then has at least 3 bytes again.
    let all = *left as usize;
    let len = if all > MAX_MATCH { MAX_MATCH.min(all - MIN_MATCH) } else { all };
    *left -= len as u32;
    let (slot, extra) = length_slot(len - MIN_MATCH);
    (((LENGTHS + slot) as u32) << ENTRY | ((len - MIN_MATCH) << (ENTRY - extra)) as u32 & 0xffff).to_le_bytes()
}

/// Puts the tokens of a match with more than 34 bytes into the list, two for up to 258 bytes, instead of the one that is there.
/// Returns where they end.
#[inline(never)]
fn long_match(list: &mut List, mut at: usize, mut left: u32) -> usize {
    let offset = offset_only(u32::from_le_bytes(view(list, at)[0]));
    while left != 0 {
        view(list, at)[..2].copy_from_slice(&[next_length(&mut left), offset]);
        at += 2;
    }
    at
}

/// The number of a token's entry
#[inline(always)]
pub(crate) fn index(token: &[u8; 4]) -> usize {
    u16::from_le_bytes(*token.last_chunk().unwrap()) as usize % ENTRIES
}
