//! Finds the matches of a small input, and chooses among them.
//!
//! It goes through the text in chunks, and through each chunk in stages. Each stage is a loop of its own, without branches
//! that depend on the data, because in small inputs those are hardly ever predicted:
//!
//! 1. `hash` hashes the 3 bytes at each position.
//! 2. `lookup` asks the hash table at each position, and stores the position there.
//! 3. `hits` checks which answers have the right 3 bytes. A match makes a row of hits at the same distance, and
//!    `last_hits` lists where these rows end.
//! 4. `measure` compares the bytes on both sides of these ends, which gives whole matches.
//! 5. `choose` finds the cheapest way through the chunk, from its last match to its first.
//! 6. `walk` goes along that way, and makes the list of its matches.
use super::super::block::Matches;
use super::super::lanes::*;
use super::Constants;
use crate::common::*;
use core::hint::{black_box, select_unpredictable as pick};

/// The largest input, and the most new bytes in a segment of a stream that have to be compressed
pub(in crate::deflate) const MOST: usize = 4096;
/// The most new bytes that only have to get known. This is also how much of a stream the finder knows at least.
pub(in crate::deflate) const LIMIT: usize = 16384;
/// So much of the text stays if there is no room for more bytes behind it.
const KEEP: usize = LIMIT - BEFORE;
/// Room for a match that ends at each position of a chunk, and one for the end of the way
const LIST: usize = 2048;
const CHUNK: usize = LIST - 64;
/// How many bytes behind a hit a match can have at most, or a few more. Otherwise, some texts would take very long.
const FURTHER: usize = 1024;
const HASH_BITS: u32 = 12;
/// Room around the text, so that loads don't have to look out for its ends
pub(super) const BEFORE: usize = 8;
const BEHIND: usize = 64;
pub(super) type Text = [u8; 2 * LIMIT + BEHIND];

zeroable! {
    pub(crate) struct Finder {
        /// The input, or the last part of a stream, which has `len` bytes
        pub(super) text: Text,
        pub(super) len: usize,
        /// For each hash value the last key that had it
        table: [u32; 1 << HASH_BITS],
        /// Where the text begins in the table. Everything before it doesn't count any more, so it needn't be cleared.
        base: usize,
        /// Hash value << 16 | position since the table was cleared, for even and for odd positions
        keys: [[u32; CHUNK / 2]; 2],
        /// How far back the last key with the same hash value was, or some number above all distances if there is none.
        /// Each entry has two little-endian numbers, for two positions.
        back: [[u8; 8]; CHUNK / 2],
        /// The distances of hits, and 0 for everything else
        hits: [u16; LIST + 16],
        /// Where rows of hits end
        last: [u16; LIST + LANES],
        /// The matches of the chunk in the order of their last hits: start, end, distance, and the number of the one that the way goes
        /// on with
        matches: [[u16; 4]; LIST],
        /// The matches of the way through the whole text
        pub(super) way: Way,
    }
}

zeroable! {
    /// Matches for the block encoder: start, end and distance
    pub(super) struct Way {
        pub(super) lists: [[u32; WAY]; 3],
        pub(super) count: usize,
        /// Where the text begins in the input of the segment
        pub(super) base: usize,
    }
}
/// More than there can be, with the room that [`Matches`] need
const WAY: usize = MOST / 3 + 2 * Matches::SLACK;

impl Way {
    pub(super) fn matches(&self) -> Matches<'_> {
        let [start, end, offset] = &self.lists;
        Matches { base: self.base, count: self.count, start, end, offset }
    }
    /// Adds a match. If it isn't `real`, then only its place gets overwritten.
    #[inline(always)]
    pub(super) fn add(&mut self, start: usize, end: usize, offset: usize, real: bool) {
        for (list, value) in self.lists.iter_mut().zip([start, end, offset]) {
            if let Some(to) = list.get_mut(self.count) {
                *to = value as u32;
            }
        }
        self.count += real as usize;
    }
}

/// The way through a chunk ends here, instead of with the number of a match.
const END: usize = LIST - 1;

impl Finder {
    /// Puts at most [`LIMIT`] more bytes behind the text, or starts a new one with them.
    #[inline(always)]
    pub(super) fn append(&mut self, new: &[u8], start: bool) {
        let fits = self.len + new.len() <= 2 * LIMIT - BEFORE;
        let keep = if start { 0 } else { pick(fits, self.len, KEEP) };
        let gone = self.len - keep;
        if gone != 0 {
            self.text.copy_within(gone..BEFORE + self.len, 0);
        }
        self.base += gone + start as usize; // There can also be something at the position behind the end.
        self.len = keep + new.len();
        self.text[BEFORE + keep..][..new.len()].copy_from_slice(new);
        self.text[BEFORE + self.len..][..BEHIND].fill(0);
        if self.base == 0 || self.base + self.len >= 0xffff {
            // Entries that are 0 have to look like those from before the text.
            let less = self.base.max(1) as u32 - 1;
            for key in &mut self.table {
                no_unrolling();
                *key = pick(*key & 0xffff > less, key.wrapping_sub(less), 0);
            }
            self.base = 1;
        }
    }

    /// Finds all matches of the text from `from` on, and a way through them. If the text is the `whole` input, then a short one
    /// only needs a part of the table. If it's `known`, then it only has to get into the table.
    #[inline(always)]
    pub(super) fn find(&mut self, constants: &Constants, from: usize, whole: bool, known: bool) {
        let bits = if whole { usize::BITS - self.len.leading_zeros() } else { HASH_BITS };
        // The hash values of the last two positions before weren't complete.
        let (mut at, mut next) = (from, from.saturating_sub(2));
        self.way.count = 0;
        while next < self.len {
            let size = CHUNK.min(self.len - next);
            prof!(hash, self.hash(next, size, HASH_BITS - bits.clamp(8, HASH_BITS)));
            prof!(lookup, self.lookup(size));
            if !known {
                prof!(hits, self.hits(next, size));
                let count = prof!(last, self.last_hits(constants, size));
                prof!(measure, self.measure(next, count, from));
                let first = prof!(choose, self.choose(count));
                at = prof!(walk, self.walk(first, at));
            }
            next += size;
        }
    }

    /// Hashes the 3 bytes at each position. The highest `less` bits of the hash values will be 0, so that only a part of the table is
    /// used.
    #[inline(always)]
    fn hash(&mut self, from: usize, size: usize, less: u32) {
        let [even, odd] = &mut self.keys;
        let keys = even.as_chunks_mut::<LANES>().0.iter_mut().zip(odd.as_chunks_mut::<LANES>().0);
        let start = (self.base + from) as i16;
        let mut at = Lanes([0, 2, 4, 6, 8, 10, 12, 14]).add(Lanes::all(start));
        for (row, (even, odd)) in keys.enumerate().take(size.div_ceil(2 * LANES)) {
            let text: &[u8; 2 * LANES + 3] = self.text[BEFORE + from + 2 * LANES * row..].first_chunk().unwrap();
            let pairs = |at: usize| Lanes(each(|l| load16(text, at + 2 * l) as i16));
            let keys = |a: Lanes, b: Lanes, at: Lanes| -> [u32; LANES] {
                let b = b.and(Lanes::all(0xff));
                let hash = a.times(Lanes::all(0x9e37_u16 as i16)).add(b.times(Lanes::all(0x79b1))).row();
                let hash = each(|l| hash[l] >> less);
                each(|l| (hash[l] as u32) << 16 | at.0[l] as u16 as u32)
            };
            *even = keys(pairs(0), pairs(2), at);
            *odd = keys(pairs(1), pairs(3), at.add(Lanes::all(1)));
            at = at.add(Lanes::all(2 * LANES as i16));
        }
    }

    #[inline(always)]
    fn lookup(&mut self, size: usize) {
        let table = &mut self.table;
        let mut look = |key: u32| {
            let last = core::mem::replace(&mut table[(key >> (32 - HASH_BITS)) as usize], key);
            key.wrapping_sub(last) as u64
        };
        let keys = self.keys[0][..size.div_ceil(2)].iter().zip(&self.keys[1]);
        for ((&even, &odd), back) in keys.zip(&mut self.back) {
            // In one number, because most CPUs can't write several ones at a time.
            *back = (look(even) | look(odd) << 32).to_le_bytes();
        }
    }

    #[inline(always)]
    fn hits(&mut self, from: usize, size: usize) {
        let mut at = Lanes([0, 1, 2, 3, 4, 5, 6, 7]).add(Lanes::all(from as i16));
        let back = self.back.as_flattened().as_chunks::<4>().0.as_chunks::<LANES>().0;
        let hits = self.hits.as_chunks_mut::<LANES>().0;
        for row in 0..size.div_ceil(LANES) {
            no_unrolling();
            // Distances have 15 bits, everything else becomes too large or negative.
            let back = each(|l| i32::from_le_bytes(back[row][l]).clamp(i16::MIN as i32, i16::MAX as i32) as i16);
            let back = Lanes(back);
            hits[row] = back.above(at).pick(Lanes::all(0), back.max(Lanes::all(0))).row();
            at = at.add(Lanes::all(LANES as i16));
        }
        self.hits[size..][..32].fill(0);
    }

    /// Fills `last`, and returns how many there are. Hits at the same distance and at most 3 bytes apart belong together, because
    /// their 3 bytes leave no gap.
    #[inline(always)]
    fn last_hits(&mut self, constants: &Constants, size: usize) -> usize {
        let Finder { hits, last, .. } = self;
        // The next ones, up to 3 bytes behind. If the compiler knew how far these are, it would load them together, and take the
        // vectors apart.
        let next = black_box([0, 1, 2, 3]);
        let [h, a, b, c] = next.map(|by| hits[by % 16..].as_chunks::<16>().0.iter());
        let (mut count, mut at) = (0, 0);
        for (((h, a), b), c) in h.zip(a).zip(b).zip(c).take(size.div_ceil(16)) {
            no_unrolling();
            let bit = |i: usize| (((h[i] != 0) & (h[i] != a[i]) & (h[i] != b[i]) & (h[i] != c[i])) as u16) << i;
            let four = |i: usize| bit(i) | bit(i + 1) | bit(i + 2) | bit(i + 3);
            // Compilers know that x86 has an instruction for this, as long as it is one number.
            for mask in black_box(four(0) | four(4) | four(8) | four(12)).to_le_bytes() {
                let bits = &constants.bits[mask as usize];
                *last[count % LIST..].first_chunk_mut::<LANES>().unwrap() = each(|l| bits[l] as u16 + at);
                count += constants.bit_counts[mask as usize] as usize;
                at += LANES as u16;
            }
        }
        count
    }

    /// Fills `matches` with those around the first `count` hits in `last`.
    ///
    /// This compares all bytes, also those of the hit. So whatever the hash table says, a match is always a real one. Only what is
    /// behind `from` counts.
    #[inline(always)]
    fn measure(&mut self, chunk: usize, count: usize, from: usize) {
        for (to, &hit) in self.matches.iter_mut().zip(&self.last).take(count) {
            let hit = hit as usize % LIST;
            let offset = self.hits[hit];
            let here = (chunk + hit) % (2 * LIMIT);
            let there = here.wrapping_sub(offset as usize) % (2 * LIMIT);
            let differs = |at: usize| load64(&self.text, here + at) ^ load64(&self.text, there + at);
            let after = differs(BEFORE);
            let after = if unlikely(after == 0) {
                // Longer matches often have several rows of hits, because some of their bytes also stand at a nearer place.
                // So the last hit can be far from the end.
                let most = FURTHER.min(self.len.saturating_sub(here));
                all_behind(&self.text, BEFORE + here, offset as usize, 8, most)
            } else {
                after.trailing_zeros() as usize / 8
            };
            let before = differs(0);
            let before = if unlikely(before == 0) {
                all_before(&self.text, here, offset as usize)
            } else {
                before.leading_zeros() as usize / 8
            };
            // There is nothing in front of the text or behind it, and nothing to do in front of `from`.
            let (start, end) = (here.saturating_sub(before).max(from), (here + after).min(self.len));
            *to = [(start as u16).max(offset), end as u16, offset, 0];
        }
    }

    /// Finds the way that saves the most bits, and returns the number of its first match.
    ///
    /// This is as if each literal took 8 bits, and each match about what static codes need: 12 bits and the extra ones of the
    /// offset. Those of the length hardly matter.
    ///
    /// The way from each match on is the best one of three: that from the next match on, and the two that were the best before that one.
    /// If a way begins before the match ends, then its first match gets shorter, and that many literals are lost.
    #[inline(always)]
    fn choose(&mut self, count: usize) -> usize {
        // For each of them: how many bits it saves compared to literals alone, and the same plus what those cost up to its start. Both
        // are multiples of LIST, plus the number of its first match. At first, that's nothing, wherever a match ends.
        const ONE: i32 = LIST as i32;
        let pack = |[saved, sum]: [i32; 2]| saved as u32 as u64 | (sum as u64) << 32;
        let mut new = [END as i32, i32::MAX];
        let (mut a, mut b) = (pack(new), pack(new));
        for number in (0..count % LIST).rev() {
            let [start, end, offset, next] = &mut self.matches[number];
            let (begin, finish) = (8 * ONE * *start as i32, 8 * ONE * *end as i32);
            let cost = ONE * (11 + (offset.wrapping_sub(1) as u32 | 2).ilog2() as i32);
            let gain = |saved: i32, sum: i32| saved.min(sum - finish);
            // Each step has to wait for the last one, so what depends on that comes last.
            let best = gain(a as i32, (a >> 32) as i32).max(gain(b as i32, (b >> 32) as i32)).max(gain(new[0], new[1]));
            *next = best as u16 % LIST as u16;
            let better = new[0] > a as i32;
            (a, b) = (pick(better, pack(new), a), pick(better, a, b));
            let (best, sum) = (best & -ONE, finish - cost + number as i32);
            new = [best + (sum - begin), best + sum];
        }
        new[0].max(a as i32) as usize % LIST
    }

    /// Goes from match to match, `at` being the end of the last one. Returns the new end.
    #[inline(always)]
    fn walk(&mut self, first: usize, mut at: usize) -> usize {
        let mut number = first % LIST;
        while number != END {
            let [start, end, offset, next] = self.matches[number];
            let (start, end) = ((start as usize).max(at), end as usize);
            let real = end >= start + MIN_MATCH;
            self.way.add(start, end, offset as usize, real);
            at = pick(real, end, at);
            number = next as usize % LIST;
        }
        at
    }
}

/// How many bytes from a place in the text on are the same as `offset` earlier, if that is true for `n` of them. It looks at
/// `most` bytes, or some more.
#[cold]
#[inline(never)]
pub(super) fn all_behind(text: &Text, at: usize, offset: usize, mut n: usize, most: usize) -> usize {
    while n < most {
        no_unrolling();
        let here = (at + n) % (2 * LIMIT);
        let differs = load64(text, here) ^ load64(text, here.wrapping_sub(offset) % (2 * LIMIT));
        n += differs.trailing_zeros() as usize / 8;
        if differs != 0 {
            break;
        }
    }
    n
}

/// How many bytes before `at` are the same as `offset` earlier, if that is true for 8 of them. The match begins where the
/// text does, or later.
#[cold]
#[inline(never)]
fn all_before(text: &Text, at: usize, offset: usize) -> usize {
    let most = at.saturating_sub(offset);
    let mut n = 8;
    while n < most {
        let here = BEFORE + at - n - 8;
        let differs = load64(text, here) ^ load64(text, here.saturating_sub(offset));
        if differs != 0 {
            n += differs.leading_zeros() as usize / 8;
            break;
        }
        n += 8;
    }
    n.min(most)
}
