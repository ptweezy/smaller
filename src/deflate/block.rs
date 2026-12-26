//! From matches to compressed blocks: what the match finders of all levels hand over, and what becomes of it.
//!
//! A match finder goes through the input from start to end. Whenever it has the matches of a piece, about 16 KB, it calls
//! [`Stream::add`] with the end of this piece and with the list of its [`Matches`]. All other bytes of the piece are
//! literals, which are read from the input, so a match finder never has to touch them.
//!
//! The matches become tokens right away, and those get counted. A block consists of one or more pieces: neighbours are
//! joined as long as that makes the output smaller, which can be told well enough from their counts.
use super::NoSpace;
use super::bits::BitWriter;
use super::codes::{Code, Runs};
use super::counts::*;
use super::header::Header;
#[cfg(test)]
use super::table::CONSTANTS;
use super::table::{self, Constants, Table};
use super::tables::SYMBOLS;
use super::tokens::*;
use super::write::write;
use crate::common::*;
use crate::mem::Reused;
#[cfg(test)]
use crate::mem::{Junk, spoil};
use core::hint::black_box;
use core::ops::Range;

/// The matches of one piece of the input, in its order, which don't overlap.
///
/// Match i says that the bytes from `base + start[i]` to `base + end[i]` are the same as those that begin `offset[i]`
/// bytes earlier. That it's true is up to the match finder. If it isn't, then the output is wrong, but nothing else
/// happens. A match has at least 3 bytes but can be as long as the piece: it gets split here.
///
/// The three lists are apart, because that suits SIMD on both sides: `vpcompressd` can write 16 entries at a time,
/// which needs some room behind the last one. In return, the encoder may read there, too, so the lists have to be
/// [`SLACK`](Matches::SLACK) longer than `count`. What is in there doesn't matter.
#[derive(Clone, Copy)]
pub(crate) struct Matches<'a> {
    /// Where in the input position 0 is. It can be before the piece, which saves match finders a subtraction.
    pub(crate) base: usize,
    pub(crate) count: usize,
    pub(crate) start: &'a [u32],
    pub(crate) end: &'a [u32],
    /// From 1 to 32768
    pub(crate) offset: &'a [u32],
}

impl Matches<'_> {
    pub(crate) const SLACK: usize = BATCH;

    /// Whether they are in their order, inside of this piece, and true, and none leads to a place in front of the stream. This is for
    /// debug assertions.
    pub(super) fn are_right(&self, input: &[u8], [mut at, end]: [usize; 2]) -> bool {
        (0..self.count).all(|i| {
            let [from, to, offset] = [self.start, self.end, self.offset].map(|list| list[i] as usize);
            let (from, to) = (self.base + from, self.base + to);
            let fits =
                at <= from && from + MIN_MATCH <= to && to <= end && (1..=from.min(WINDOW_SIZE)).contains(&offset);
            at = to;
            fits && input[from..to] == input[from - offset..to - offset]
        })
    }

    #[cfg(test)]
    pub(crate) const NONE: Matches<'static> = Matches {
        base: 0,
        count: 0,
        start: &[0; Matches::SLACK],
        end: &[0; Matches::SLACK],
        offset: &[0; Matches::SLACK],
    };
}

/// One more than the pieces that wait at most until it's decided which of them become a block together
const PIECES: usize = 16;

/// Memory for what a stream is working on
#[derive(Default)]
pub(crate) struct Memory {
    /// The match finder for small inputs has a shorter list.
    pub(super) tokens: Option<Reused<Tokens>>,
    pub(super) work: Option<Reused<Work>>,
}

zeroable! {
    pub(super) struct Tokens {
        /// Those of all pieces that wait
        pub(super) list: [[u8; 4]; list_len(CAPACITY)],
    }
}
zeroable! {
    pub(super) struct Work {
        pieces: [Piece; PIECES],
        scratch: Scratch,
    }
}
zeroable! {
    struct Scratch {
        counter: Counter,
        runs: Runs,
        litlen: Code,
        offset: Code,
        /// The latest symbols, for the levels that want to know what they cost. Behind them is how many bytes they are from.
        recent: Counts,
        /// The result of [`Stream::lengths`]
        typical: Lengths,
        /// The counts of an empty piece
        nothing: Counts,
        /// How long the codewords are after [`Scratch::size`], from [`PRECODE`](super::tables::PRECODE) on those in the header
        lens: [u8; 512],
        header: Header,
        table: Table,
    }
}

#[cfg(test)]
impl Memory {
    /// Gets all memory that there can be, and puts junk into what an earlier stream may have changed.
    pub(super) fn spoil(&mut self, junk: &mut Junk) {
        spoil(Reused::get(&mut self.tokens).unwrap(), junk);
        let Work { pieces, scratch } = Reused::get(&mut self.work).unwrap();
        let Scratch { counter, runs, litlen, offset, recent, typical, nothing, header, table, lens } = scratch;
        assert!(counter.is_empty() && nothing.iter().all(|&n| n == 0));
        spoil(pieces, junk);
        spoil(runs, junk);
        runs.sums[NUM_LITLEN + 1..].fill(0); // Nobody writes there.
        spoil(litlen, junk);
        spoil(offset, junk);
        spoil(recent, junk);
        spoil(typical, junk);
        header.spoil(junk);
        spoil(table, junk);
        spoil(lens, junk);
    }
}

impl Scratch {
    /// Makes the codes for a block, and returns the size of all codewords together. If it's `smooth`, a shorter header is worth longer
    /// codewords.
    #[inline(never)]
    fn make_codes(&mut self, counts: &Counts, smooth: bool) -> u64 {
        self.litlen.make(&mut self.runs, &counts[..=OFFSETS], [0, LITLEN_LIMIT], smooth)
            + self.offset.make(&mut self.runs, &counts[OFFSETS..=SYMBOLS], [OFFSETS as u32, MAX_CODELEN as u32], smooth)
    }

    /// How many bits a block with these symbols takes, with a header, if its codes are made for other counts
    #[inline(never)]
    fn size(&mut self, counts: &Counts, model: &Counts) -> u64 {
        // A model is made for as few bits as possible. With other counts, a shorter header may be worth it.
        let size = self.make_codes(model, core::ptr::eq(counts, model));
        let Scratch { litlen, offset, header, runs, lens, .. } = self;
        let size = size + header.make(runs, litlen, offset);
        set_bytes(lens, 0);
        litlen.lengths(lens);
        offset.lengths(lens);
        header.code.lengths(lens);
        size - bits(model, lens) + bits(counts, lens) + extra_size(counts)
    }

    /// Makes codes for a piece with so many words. Returns the size of the block's tokens with them, with a header, and that with
    /// the static codes. There is no header if these are most likely better.
    fn choose_codes(&mut self, counts: &mut Counts, words: usize) -> [u64; 2] {
        counts[EOB] = 1;
        // If there are many tokens, a shorter header isn't worth longer codewords.
        let mut size = self.make_codes(counts, words < 8192);
        let Scratch { litlen, offset, header, runs, .. } = self;
        // How many symbols there are in front of this one. Those of the offsets have taken the place of the first 32.
        let sum = |symbol: usize| runs.sums[symbol];
        // Every second offset has one extra bit more than those before it, and so has every fourth length, except for the last one. Nothing
        // is behind that.
        let mut extra = 13 * sum(32) + 6 * sum(285);
        for i in 0..black_box(13) {
            no_unrolling();
            extra -= sum(4 + 2 * i) + sum(265 + 4 * i);
        }
        // Static codewords of literals and lengths have 8 bits, except for those of 9 and 7. The others have 5.
        let fixed = (extra + 5 * sum(32) + 8 * sum(288) + 2 * sum(256) - sum(144) - sum(280)) as u64;
        size += extra as u64;
        // This is about how long a header is. It takes longer than the codes, and half of the messages with 256 bytes don't need it.
        let parts = litlen.parts().len() + offset.parts().len();
        if size + 90 + 6 * parts as u64 >= fixed {
            return [u64::MAX, fixed];
        }
        [size + header.make(runs, litlen, offset), fixed]
    }
}

zeroable! {
    /// How long the codeword of each symbol is, with 0 for unused ones
    pub(crate) struct Lengths {
        pub(crate) litlen: [u8; NUM_LITLEN],
        pub(crate) offset: [u8; NUM_OFFSET],
    }
}

/// The largest stored block
pub(crate) const STORED_MAX: usize = 65535;
/// The largest piece. Even a match that is as long as this fits into the list behind the half of it that may still be in use.
pub(crate) const BLOCK_MAX: usize = 1 << 21;
const _: () = assert!(CAPACITY / 2 + most_words(BLOCK_MAX) <= CAPACITY);
/// The largest block of several pieces, and how large it may get in the output, in 256ths of a bit: 512 KB. Then more blocks
/// hardly cost anything, and larger numbers wouldn't fit everywhere, such as in the mantissa of a float.
const JOINED_MAX: usize = 1 << 23;
const JOINED_SIZE: u32 = 1 << 30;

zeroable! {
    /// A part of the input whose tokens are in the list. It becomes a block, or a part of one.
    #[derive(Clone, Copy)]
    struct Piece {
        /// Where it starts in the input, and its first word in the list. It ends where the next one starts.
        at: usize,
        word: u32,
        /// A bit for each row of matches that it needs in the table
        rows: u32,
        /// About how many bits it takes as a block, times 256, and how many less if it is joined with the next one, or
        /// [`UNKNOWN`] as long as that hasn't been calculated. A piece that is the whole segment has neither.
        size: u32,
        gain: u32,
        counts: Counts,
    }
}
const UNKNOWN: u32 = !0;

/// The part of a stream that gets compressed in one go. If all of it is there from the start, that's the only one.
#[derive(Clone, Copy)]
pub(crate) struct Segment<'a> {
    /// The bytes to compress are those from `from` on. Matches can refer to the ones in front of them, too: that's either the
    /// last [`HISTORY`] bytes of the stream so far, or more, or else all that there are.
    pub(crate) input: &'a [u8],
    /// The same bytes, and then either nothing, or [`PADDING`] zeros or more
    pub(crate) padded: &'a [u8],
    /// If this is 0, then nothing may be left of what a match finder knows. Otherwise, it has seen everything before.
    pub(crate) from: usize,
    /// So many bytes in front of that aren't in the output yet, because they are going to be stored.
    pub(crate) unwritten: usize,
    /// The position of `input` in the stream. Tables have positions in the stream, so that they stay right when the input
    /// comes from somewhere else in the next segment.
    pub(crate) base: usize,
    /// Whether the stream ends here
    pub(crate) last: bool,
    /// Whoever decompresses the stream has these bytes already: they only have to get known to the match finder.
    pub(crate) known: bool,
}

impl<'a> Segment<'a> {
    /// A stream that is there from the start to the end
    pub(crate) fn whole(input: &'a [u8]) -> Segment<'a> {
        Segment { input, padded: input, from: 0, unwritten: 0, base: 0, last: true, known: false }
    }
}

/// So many zeros behind the input are enough for all match finders.
pub(crate) const PADDING: usize = 2240;
/// More than the largest offset, so that match finders can also compare some bytes in front of a match
pub(crate) const HISTORY: usize = WINDOW_SIZE + 16;

/// A segment on its way into the output
pub(crate) struct Stream<'a, 'o> {
    pub(crate) segment: Segment<'a>,
    pub(crate) out: &'a mut BitWriter<'o>,
    list: &'a mut List,
    scratch: &'a mut Scratch,
    pub(crate) constants: &'a Constants,
    /// Whether [`lengths`](Self::lengths) has to know the symbols
    pub(crate) learns: bool,
    /// Whether the last piece and the one before are better as two blocks. Then the data has changed.
    pub(crate) changed: bool,
    /// What one more block costs in bits, except for the 2 for each symbol in its header. For the fast levels, half of this
    /// stands for the time that it takes, because more matches can be found in the same time.
    pub(crate) price: u32,
    /// Whether the match finder is the one for long matches, or has to be that from the next piece on
    pub(crate) long: bool,
    /// How many bytes a token has to stand for on average before that one takes over, or goes on
    pub(crate) least: u32,
    /// If this isn't 0, the next batch may be from a table of numbers: 3 at the start of a segment, and 2 after a piece that hardly gets
    /// smaller. It stays like this until one isn't.
    pub(crate) table: u8,
    /// The segment begins behind so many bits of the output.
    start: u64,
    /// How much of the input is in blocks that are written. What is between this and the first piece is going to be stored,
    /// in blocks as large as possible.
    pub(crate) written: usize,
    /// So many pieces wait, in the order of the input. The next one starts where they end.
    waiting: usize,
    pieces: &'a mut [Piece; PIECES],
}

impl<'a, 'o> Stream<'a, 'o> {
    /// A stream with a single segment
    #[cfg(test)]
    pub(crate) fn new(input: &'a [u8], out: &'a mut BitWriter<'o>, memory: &'a mut Memory) -> Stream<'a, 'o> {
        let segment = Segment::whole(input);
        let list = &mut Reused::get(&mut memory.tokens).unwrap().list;
        Stream::go_on(segment, CONSTANTS.for_ever(), out, list, &mut memory.work).unwrap()
    }

    /// Returns `None` if there isn't enough memory.
    #[inline(always)]
    pub(crate) fn go_on(
        segment: Segment<'a>,
        constants: &'a Constants,
        out: &'a mut BitWriter<'o>,
        list: &'a mut List,
        work: &'a mut Option<Reused<Work>>,
    ) -> Option<Stream<'a, 'o>> {
        let Work { pieces, scratch } = Reused::get(work)?;
        let (learns, price) = (false, 900);
        let (start, written) = (out.position(), segment.from - segment.unwritten);
        (pieces[0].at, pieces[0].word) = (segment.from, 0);
        Some(Stream {
            segment,
            out,
            list,
            scratch,
            constants,
            learns,
            changed: false,
            price,
            long: false,
            least: u32::MAX,
            table: 3,
            start,
            written,
            waiting: 0,
            pieces,
        })
    }

    /// Goes on with the next piece, which is everything up to `end`. Pieces of 16 KB are best. [`BLOCK_MAX`] is the most, of
    /// which up to 190,000 bytes may be literals: their counts have 16 bits. The last one ends where the input does: with it,
    /// everything gets written.
    ///
    /// The output never gets larger than if the whole segment were stored, however the pieces are cut.
    pub(crate) fn add(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        let at = self.pieces[self.waiting % PIECES].at;
        debug_assert!(end - at <= BLOCK_MAX);
        debug_assert!(self.segment.known || matches.are_right(self.segment.input, [at, end]), "a match that isn't one");
        let mut maker = Maker::new(self.segment.padded, [at, end], matches);
        loop {
            if by_chance(4) {
                self.write(true);
            }
            if self.waiting == PIECES - 1
                || self.pieces[self.waiting % PIECES].word as usize + most_words(end - maker.at) > CAPACITY
            {
                self.write(false);
                self.out.fits()?;
            }
            // In a dictionary, only the symbols can be of interest.
            let known = self.segment.known;
            let [done, long] = if known && !self.learns { [true; 2] } else { self.take(&mut maker) };
            let long = long ^ by_chance(4);
            if known {
                (self.pieces[0].at, self.written) = (end, end);
                break;
            }
            // Another match finder takes over if it is the better one for data like this, and if enough is left to pay for the change.
            // It does the same piece again.
            if long != self.long && self.segment.input.len() - end > 1 << 14 {
                if !long {
                    // For this one, the segment ends here. What is going to be stored is left to the next one.
                    self.write(true);
                    (self.segment.input, self.segment.last) = (&self.segment.input[..self.at()], false);
                }
                self.long = long;
                break;
            }
            self.changed = self.waiting > 0 && self.gain(self.waiting - 1) == 0;
            self.waiting += 1;
            if done {
                if end == self.segment.input.len() {
                    self.write(true);
                }
                break;
            }
        }
        self.out.fits()
    }

    /// Where the next piece begins
    pub(crate) fn at(&self) -> usize {
        self.pieces[self.waiting % PIECES].at
    }

    /// Writes everything up to `end` as a block of its own, with codes for the counts of a model. Only what [`add`](Self::add) gets is
    /// joined with other pieces, and the two don't mix. This is for the levels with the smallest output, which come next. Until then, only
    /// tests use it.
    #[cfg_attr(not(test), expect(dead_code))]
    pub(crate) fn block(
        &mut self,
        end: usize,
        matches: &Matches,
        counts: &Counts,
        model: &Counts,
    ) -> Result<(), NoSpace> {
        let from = self.pieces[0].at;
        let sizes = [self.scratch.size(counts, model), size_with(counts, &self.constants.table)];
        debug_assert!(matches.are_right(self.segment.input, [from, end]), "a match that isn't one");
        let maker = &mut Maker::new(self.segment.padded, [from, end], matches);
        self.write_as([from, end], !0, sizes, 0..0, Some(maker));
        self.pieces[0].at = end;
        self.out.fits()
    }

    /// Makes one more piece, as large as there is room for in the list, but doesn't add it to the others yet. Returns whether
    /// this was all, and whether its tokens are so long that the match finder for long matches is the better one. That one isn't
    /// as fast as the others where a match goes on and on.
    fn take(&mut self, maker: &mut Maker) -> [bool; 2] {
        let Scratch { counter, recent, nothing, .. } = &mut *self.scratch;
        let rest = self.pieces.get_mut(self.waiting..);
        let Some([piece, after]) = rest.and_then(|pieces| pieces.first_chunk_mut()) else { return [true; 2] };
        let word = piece.word as usize;
        let (next, done) = prof!(list, maker.fill(self.list, word));
        count!(tokens, next - word);
        count!(matches, maker.matches.count);
        count!(starts, 1);
        let (words, input) = (&self.list[word..next], self.segment.input);
        piece.rows = prof!(count, counter.count(words, input, maker.direct, &mut piece.counts));
        if self.learns {
            learn(recent, &piece.counts, maker.at - piece.at);
        }
        piece.gain = UNKNOWN;
        (after.at, after.word) = (maker.at, next as u32);
        let (bytes, tokens) = (maker.at - piece.at, next - word + maker.direct);
        if self.waiting != 0 || maker.at != input.len() {
            piece.size = estimate(&piece.counts, nothing, self.price);
            // Looking for tables of numbers takes time, so that's only after about every second piece whose codewords have more than 3.5
            // bits for each byte, and never after the first one, which has no matches at its start. `price` is in the size of tiny ones,
            // too. The place in the stream decides, not the one in `input`: the output doesn't depend on how much of the stream that has.
            let end = self.segment.base.wrapping_add(maker.at);
            if end & 0x4000 != 0 && piece.size as usize > bytes * 900 + (1 << 18) {
                self.table = 2;
            }
        }
        [done, (if maker.matches.count <= 1 { 0 } else { bytes as u64 }) >= tokens as u64 * self.least as u64]
    }

    /// How much smaller the output gets if a piece is joined with the next one, which is there, too
    #[inline(never)]
    fn gain(&mut self, i: usize) -> u32 {
        let Some([a, b, next]) = self.pieces.get_mut(i..).and_then(|rest| rest.first_chunk_mut()) else { return 0 };
        if a.gain == UNKNOWN {
            let apart = a.size + b.size;
            let long = next.at - a.at > JOINED_MAX || apart > JOINED_SIZE;
            a.gain = if long { 0 } else { apart.saturating_sub(estimate(&a.counts, &b.counts, self.price)) };
        }
        a.gain
    }

    /// Joins neighbours as long as this makes the output smaller, those first that gain the most.
    fn join(&mut self) {
        while self.waiting > 1 {
            let (mut best, mut most) = (0, 0);
            for i in 1..self.waiting {
                let gain = self.gain(i - 1);
                if gain > most {
                    (best, most) = (i, gain);
                }
            }
            let pieces = &mut self.pieces;
            let Some([a, b]) = pieces.get_mut(best.wrapping_sub(1)..).and_then(|rest| rest.first_chunk_mut()) else {
                return;
            };
            add_all(&mut a.counts, &b.counts);
            (a.rows, a.size, a.gain) = (a.rows | b.rows, a.size + b.size - most, UNKNOWN);
            if let Some(before) = pieces.get_mut(best.wrapping_sub(2)) {
                before.gain = UNKNOWN;
            }
            self.remove(best);
        }
    }

    /// Removes a piece from those that wait.
    #[inline(never)]
    fn remove(&mut self, i: usize) {
        if i < self.waiting && self.waiting < PIECES {
            self.pieces.copy_within(i + 1..self.waiting + 1, i);
            self.waiting -= 1;
        }
    }

    /// Writes all blocks, except for the last one if it may go on in the next piece.
    #[inline(never)]
    fn write(&mut self, all: bool) {
        prof!(join, self.join());
        while self.waiting > 1
            || self.waiting == 1 && (all || self.pieces[1].word - self.pieces[0].word > CAPACITY as u32 / 2)
        {
            self.write_block();
            self.remove(0);
        }
        // The tokens that are left move to the front.
        let pieces = &mut self.pieces[..=self.waiting % PIECES];
        let (first, end) = (pieces[0].word, pieces[pieces.len() - 1].word);
        let words = first as usize..end as usize;
        // This is always so, but the compiler doesn't know that.
        if words.start <= words.end && words.end <= self.list.len() {
            self.list.copy_within(words, 0);
        }
        for piece in pieces {
            piece.word -= first;
        }
    }

    /// Writes the first piece as a block.
    fn write_block(&mut self) {
        let [Piece { at: from, word, rows, .. }, Piece { at: end, word: next, .. }, ..] = *self.pieces;
        let (word, next) = (word as usize, next as usize);
        let counts = &mut self.pieces[0].counts;
        let sizes = prof!(codes, self.scratch.choose_codes(counts, next - word));
        self.write_as([from, end], rows, sizes, word..next, None);
    }

    /// Writes a block that takes so many bits with the codes in memory and with the static ones, or stores it. Its tokens are some
    /// words of the list, and those that a maker still has to make.
    fn write_as(
        &mut self,
        [from, end]: [usize; 2],
        rows: u32,
        [dynamic, fixed]: [u64; 2],
        mut words: Range<usize>,
        mut maker: Option<&mut Maker>,
    ) {
        let done = end == self.segment.input.len();
        let last = done && self.segment.last;
        count!(blocks, 1);
        let bits = 3 + dynamic.min(fixed);
        let start = self.out.position();
        let coded = start + self.stored_size(from, false) + bits;
        let stored = start + self.stored_size(end, last);
        // Even if everything after this block gets stored, it all has to stay below the limit. Stored, the bytes up to here would take
        // so many bits at least.
        let bytes = end - self.segment.from + self.segment.unwritten;
        let limit = self.start + bytes as u64 * 8 + (bytes / STORED_MAX) as u64 * 40;
        // A decoder copies stored bytes about 20 times as fast as it decodes others, so codes have to save more than a 512th. Only where the
        // size is all that matters, and blocks come with a maker, this takes what it can get.
        let least = if maker.is_none() { (end - from) as u64 / 64 } else { 0 };
        let coded_is_less = coded + least < stored && (coded <= limit || done);
        if coded_is_less || done {
            // Everything in front of this block, or this one, too
            let end = if coded_is_less { from } else { end };
            store(&self.segment.input[self.written..end], last && !coded_is_less, self.out);
        }
        if !coded_is_less {
            return;
        }
        let kind = if dynamic < fixed { BLOCK_DYNAMIC } else { BLOCK_STATIC };
        self.out.put(last as u64 | (kind as u64) << 1, 3);
        let Scratch { litlen, offset, header, table, .. } = &mut *self.scratch;
        let table = if dynamic < fixed {
            prof!(header, header.write(table, &self.constants.reversed, self.out));
            prof!(tables, table::fill(table, &self.constants.reversed, litlen, offset, rows));
            table
        } else {
            &self.constants.table
        };
        loop {
            prof!(write, write(table, self.list.get(words).unwrap_or_default(), self.segment.input, self.out));
            // The list may not have room for all that a maker makes.
            let Some(maker) = maker.as_mut().filter(|maker| !maker.is_done()) else { break };
            words = 0..maker.fill(self.list, 0).0;
        }
        self.out.append(table[EOB]);
        debug_assert_eq!(self.out.position(), coded);
        self.written = end;
    }

    /// Forgets the symbols of earlier streams. Whoever asks for [`lengths`](Self::lengths) has to do this when a stream begins.
    pub(crate) fn forget(&mut self) {
        self.scratch.recent.fill(0);
    }

    /// Takes about 1024 of the first bytes for the latest symbols, and returns how many different ones there are.
    fn sample(&mut self) -> u32 {
        let (recent, bytes) = (&mut self.scratch.recent, self.segment.input);
        let (bytes, mut used) = (&bytes[..bytes.len().min(8192)], 0);
        recent.fill(0);
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let count = &mut recent[byte as usize];
            used += (*count == 0) as u32;
            *count += 1;
            // The distance changes, because in many files, bytes with the same distance are of the same kind.
            at += 1 + bytes.len() / 1200 + at / 64 % 4;
        }
        recent[SYMBOLS] = 4096;
        used
    }

    /// How long the codewords of the latest symbols would be, how many bits a byte takes with them on average, and how many 16ths
    /// of a bit a literal
    ///
    /// Before anything is known, literals have typical lengths, which depend on how many different bytes there are, and the
    /// others have none. How often each byte comes would be misleading, because matches take away what is common.
    pub(crate) fn lengths(&mut self) -> (&Lengths, u32, u32) {
        let new = self.scratch.recent[SYMBOLS] == 0;
        let used = if new { self.sample() } else { 0 };
        let Scratch { recent, typical: lens, .. } = &mut *self.scratch;
        let bytes = recent[SYMBOLS].max(1);
        // The literals alone, as if there were no matches. What this writes gets replaced.
        let literals = &recent[..EOB];
        let mut literals = 16 * lengths(literals, &mut lens.litlen) / sum(literals).max(1);
        let size = lengths(&recent[..OFFSETS], &mut lens.litlen)
            + lengths(&recent[OFFSETS..SYMBOLS], &mut lens.offset)
            + extra_size(recent) as u32;
        let mut average = (size + bytes / 2) / bytes;
        if new {
            recent.fill(0);
            // The logarithm, rounded, but at least 1. The sample has nothing but literals, so all others have 0 already.
            let len = (used * used | 2).ilog2().div_ceil(2) as u8;
            set_bytes(&mut lens.litlen[..EOB], len);
            average = 4;
            literals += 12; // That's what they take without matches. With them, it becomes a bit more.
        }
        (lens, average, literals)
    }

    /// The size in bits of what isn't written yet up to `end`, if that is stored
    fn stored_size(&self, end: usize, last: bool) -> u64 {
        stored_size(self.out.position(), end - self.written, last)
    }

    /// The size of the output in bytes
    #[cfg(test)]
    pub(crate) fn finish(self) -> usize {
        self.out.bits().bytes()
    }
}

/// Writes a segment as a single block with the static codes, or stores it if that isn't larger. Without a look at how often there is
/// what, messages of 64 bytes take half as many instructions.
#[inline(always)]
pub(crate) fn write_few(segment: &Segment, matches: &Matches, table: &Table, list: &mut List, out: &mut BitWriter) {
    let Segment { input, padded, from, last, .. } = *segment;
    debug_assert!(matches.are_right(input, [from, input.len()]), "a match that isn't one");
    let words = Maker::new(padded, [from, input.len()], matches).fill(list, 0).0;
    let before = out.bits();
    out.put(last as u64 | (BLOCK_STATIC as u64) << 1, 3);
    write(table, list.get(..words).unwrap_or_default(), input, out);
    out.append(table[EOB]);
    let bytes = input.get(from..).unwrap_or_default();
    if out.position() >= before.size + stored_size(before.size, bytes.len(), last) {
        out.back(before);
        store(bytes, last, out);
    }
}

/// The size in bits of `len` stored bytes after `position` bits. The last block of a stream exists even if it is empty.
#[inline(never)]
fn stored_size(position: u64, len: usize, last: bool) -> u64 {
    let blocks = (len as u64).div_ceil(STORED_MAX as u64).max(last as u64);
    let to_whole_byte = (position + 3).wrapping_neg() % 8;
    len as u64 * 8 + if blocks == 0 { 0 } else { 3 + to_whole_byte + 32 + (blocks - 1) * 40 }
}

#[cfg(test)]
std::thread_local! {
    /// A random number if blocks have to end, and match finders to take turns, at random places. With 0, they don't.
    pub(crate) static CHANCE: core::cell::Cell<u64> = const { core::cell::Cell::new(0) };
}

/// This is true for one of `n` calls in unit tests that have set `CHANCE`, and otherwise never.
#[inline(always)]
#[allow(unused_variables)]
fn by_chance(n: u64) -> bool {
    #[cfg(test)]
    if CHANCE.get() != 0 {
        CHANCE.set(CHANCE.get().wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1) | 1 << 63);
        return CHANCE.get() >> 33 & 0x3fff_ffff < 0x4000_0000 / n;
    }
    false
}

/// Appends stored blocks.
pub(super) fn store(mut bytes: &[u8], last: bool, out: &mut BitWriter) {
    let mut done = bytes.is_empty() && !last;
    while !done {
        let (now, rest) = bytes.split_at(bytes.len().min(STORED_MAX));
        (bytes, done) = (rest, rest.is_empty());
        out.put_stored(last & done, now.len());
        out.put_bytes(now);
    }
}
