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
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use super::simd::spread_avx2;
use super::simd::{AT_ONCE, VECTORS, spread};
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
type View = [[u8; 4]; BATCH * LONG_RUN + AT_ONCE];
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

/// The compiler makes vectors out of `N` steps.
#[inline(always)]
fn prepare<const N: usize>(batch: &mut Batch, next: &Next) {
    let after = next.start[1..].as_chunks::<N>().0;
    let [start, end, offset] = [next.start, next.end, next.offset].map(|list| list.as_chunks::<N>().0);
    let (tokens, literals) = (batch.tokens.as_chunks_mut::<N>().0, batch.literals.as_chunks_mut::<N>().0);
    for i in 0..=next.last % BATCH / N {
        no_unrolling();
        let (start, after, end, offset) = (&start[i], &after[i], &end[i], &offset[i]);
        let (tokens, literals) = (&mut tokens[i], &mut literals[i]);
        for i in 0..N {
            tokens[i] = token(start[i], end[i], offset[i]);
            let long = (end[i].wrapping_sub(start[i]) as i32 >= (MIN_MATCH + ROWS) as i32) as u32;
            literals[i] = after[i].wrapping_sub(end[i]) | long << 31;
        }
    }
}

/// The token for a match, if it isn't too long
#[inline(always)]
fn token(start: u32, end: u32, offset: u32) -> u32 {
    // A float has the offset's symbol in its exponent and the highest bit below it, and then the extra bits.
    (end.wrapping_sub(start) << 21).wrapping_add(float(offset.wrapping_sub(1)) >> 6).wrapping_add(FIRST)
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
    /// The input, and where the piece ends. What is behind that doesn't matter, but if there is something, the literals behind the
    /// last matches can be read faster.
    input: &'a [u8],
    end: usize,
    /// How far the tokens go
    pub(crate) at: usize,
    pub(crate) matches: &'a Matches<'a>,
    /// The next match to look at
    next: usize,
    /// Where the current part of the list starts
    part: usize,
    /// How many of the literals in the list's parts aren't tokens
    pub(crate) direct: usize,
}

impl<'a> Maker<'a> {
    pub(crate) fn new(input: &'a [u8], [at, end]: [usize; 2], matches: &'a Matches<'a>) -> Maker<'a> {
        Maker { input, end, at, matches, next: 0, part: 0, direct: 0 }
    }

    /// Whether there is nothing left to make tokens of
    pub(crate) fn is_done(&self) -> bool {
        self.at == self.end
    }

    /// Where the next match starts, or the end if there is none
    #[inline(never)]
    fn next_match(&self) -> usize {
        match self.matches.start.get(self.next) {
            Some(start) if self.next < self.matches.count => self.matches.base + *start as usize,
            _ => self.end,
        }
    }

    /// Makes tokens until all are done or the list is full. They begin at the word `start` of the list, behind which there has
    /// to be some room. Returns where they end, and whether that was all.
    #[inline(never)]
    pub(crate) fn fill(&mut self, list: &mut List, start: usize) -> (usize, bool) {
        (self.part, self.direct) = (start, 0);
        let mut at = self.literals(list, start + HEAD, self.at, self.next_match() - self.at);
        let m = self.matches;
        let room = most_words(self.end - self.at);
        let batch = &mut Batch { tokens: [0; _], literals: [0; _] };
        while self.next < m.count && at + room <= CAPACITY + MOST_WORDS {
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
#[inline(always)]
fn next_matches(maker: &mut Maker, list: &mut List, at: usize, batch: &mut Batch, next: &Next) -> usize {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = crate::cpu::Avx2::get() {
        return next_avx2(cpu, maker, list, at, batch, next);
    }
    next_plain(maker, list, at, batch, next)
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn next_avx2(maker: &mut Maker, list: &mut List, at: usize, batch: &mut Batch, next: &Next) -> usize {
    next_in::<8>(maker, list, at, batch, next, |bytes, to| spread_avx2(bytes, to))
}}
#[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
#[inline(never)]
fn next_plain(maker: &mut Maker, list: &mut List, at: usize, batch: &mut Batch, next: &Next) -> usize {
    next_in::<4>(maker, list, at, batch, next, spread)
}
/// The same tokens. On x86-64, only old CPUs need this, so it's short.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
#[inline(never)]
fn next_plain(maker: &mut Maker, list: &mut List, mut at: usize, _: &mut Batch, next: &Next) -> usize {
    let last = next.last % BATCH;
    for i in 0..=last {
        no_unrolling();
        let (start, end) = (next.start[i], next.end[i]);
        let literals = if i == last { next.literals } else { next.start[i + 1].wrapping_sub(end) as usize };
        list[at] = token(start, end, next.offset[i]).to_le_bytes();
        at += 1;
        let len = end.wrapping_sub(start);
        if unlikely(len >= (MIN_MATCH + ROWS) as u32) {
            at = long_match(list, at - 1, len);
        }
        let from = maker.matches.base + end as usize;
        match maker.input.get(from..).and_then(|rest| rest.first_chunk()) {
            Some(bytes) if likely(literals <= AT_ONCE) => {
                spread(bytes, list[at..].first_chunk_mut().unwrap());
                at += literals;
            }
            _ => at = maker.literals(list, at, from, literals),
        }
    }
    at
}

/// `spread` makes tokens of some literals.
#[inline(always)]
fn next_in<const N: usize>(
    maker: &mut Maker,
    list: &mut List,
    mut at: usize,
    batch: &mut Batch,
    next: &Next,
    spread: impl Fn(&[u8; AT_ONCE], &mut [[u8; 4]; AT_ONCE]),
) -> usize {
    prepare::<N>(batch, next);
    // There may be no match after the last one, so both the number of its literals and whether it is too long still have to be
    // found out.
    let last = next.last % BATCH;
    let len = next.end[last].wrapping_sub(next.start[last]);
    batch.literals[last] = next.literals as u32 | if len < (MIN_MATCH + ROWS) as u32 { 0 } else { LONG };
    // `here` is how far the tokens go in the part of the list that is in view.
    let (mut to, mut here) = (view(list, at), 0usize);
    'matches: for i in 0..=last {
        no_unrolling();
        let (mut count, mut p) = (batch.literals[i] as usize, next.end[i] as usize);
        to[here % (BATCH * LONG_RUN)] = batch.tokens[i].to_le_bytes();
        here += 1;
        // Up to 16 literals get copied without a look at their number, because CPUs often guess it wrong. The next match overwrites
        // those that are too many.
        while let Some(bytes) = next.bytes.get(p..p + AT_ONCE) {
            no_unrolling();
            let to = to[here % (BATCH * LONG_RUN)..].first_chunk_mut().unwrap();
            spread(bytes.first_chunk().unwrap(), to);
            if likely(count <= AT_ONCE) {
                here += count;
                continue 'matches;
            }
            if count >= LONG_RUN {
                break;
            }
            (here, p, count) = (here + AT_ONCE, p + AT_ONCE, count - AT_ONCE);
        }
        // The others can have any number of tokens, so the view moves on behind them.
        at += here;
        if count >= LONG as usize {
            at = long_match(list, at - 1, p as u32 - next.start[i]);
            count -= LONG as usize;
        }
        at = maker.literals(list, at, maker.matches.base + p, count);
        (to, here) = (view(list, at), 0);
    }
    at + here
}

/// Puts the tokens of a match with more than 34 bytes into the list, two for up to 258 bytes, instead of the one that is there.
/// Returns where they end.
#[inline(never)]
fn long_match(list: &mut List, mut at: usize, mut left: u32) -> usize {
    // A row has as many entries as there are columns.
    let token = u32::from_le_bytes(view(list, at)[0]);
    let offset = token % ((COLUMNS as u32) << ENTRY) | (OFFSETS as u32) << ENTRY;
    while left != 0 {
        // What is left then has at least 3 bytes again.
        let all = left as usize;
        let len = if all > MAX_MATCH { MAX_MATCH.min(all - MIN_MATCH) } else { all };
        left -= len as u32;
        let (slot, extra) = length_slot(len - MIN_MATCH);
        let length = ((LENGTHS + slot) as u32) << ENTRY | ((len - MIN_MATCH) << (ENTRY - extra)) as u32 & 0xffff;
        view(list, at)[..2].copy_from_slice(&[length, offset].map(u32::to_le_bytes));
        at += 2;
    }
    at
}

/// The number of a token's entry
#[inline(always)]
pub(crate) fn index(token: &[u8; 4]) -> usize {
    u16::from_le_bytes(*token.last_chunk().unwrap()) as usize % ENTRIES
}
