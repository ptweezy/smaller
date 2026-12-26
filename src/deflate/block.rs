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
#[cfg(test)]
use crate::mem::{Junk, Zeroable, spoil};
use crate::mem::{get, grow};
use alloc::boxed::Box;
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
    /// The tokens of all pieces that wait, with 4 bytes each. This is only as long as the largest segment so far has needed: new memory
    /// has to be cleared, and all of it would take longer than a small input.
    pub(super) list: Box<[u8]>,
    pub(super) work: Option<Box<Work>>,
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
        /// The counts of an empty piece
        nothing: Counts,
        /// How long the codewords are after [`Stream::size`], from [`PRECODE`] on those in the header
        lens: [u8; 512],
        header: Header,
        table: Table,
    }
}

#[cfg(test)]
impl Memory {
    /// Gets all memory that there can be, and puts junk into what an earlier stream may have changed.
    pub(super) fn spoil(&mut self, junk: &mut Junk) {
        Zeroable::spoil(grow(&mut self.list, 4 * list_len(CAPACITY)).unwrap(), junk);
        let Work { pieces, scratch } = get(&mut self.work).unwrap();
        let Scratch { counter, runs, litlen, offset, recent, nothing, header, table, lens } = scratch;
        assert!(counter.is_empty() && nothing.iter().all(|&n| n == 0));
        spoil(pieces, junk);
        spoil(runs, junk);
        spoil(litlen, junk);
        spoil(offset, junk);
        spoil(recent, junk);
        header.spoil(junk);
        spoil(table, junk);
        spoil(lens, junk);
    }
}

/// Codes are only made if they seem to be worth it. In messages of 256 bytes, half of the blocks get smaller with them, and they
/// take longer than everything else. The header has about so many bits, and 2 for each symbol.
const HEADER: u32 = 215;

impl Scratch {
    /// Makes the codes and the header for a piece, and returns its size without the 3 bits at the start of a block and
    /// extra bits.
    #[inline(never)]
    fn make_codes(&mut self, counts: &Counts, smooth: bool) -> u64 {
        self.litlen.make(&mut self.runs, &counts[..OFFSETS], [0, LITLEN_LIMIT], smooth)
            + self.offset.make(&mut self.runs, &counts[OFFSETS..SYMBOLS], [OFFSETS as u32, MAX_CODELEN as u32], smooth)
            + self.header.make(&mut self.runs, &self.litlen, &self.offset)
    }

    /// How many bits a block with these symbols takes, with a header, if its codes are made for other counts
    #[inline(never)]
    fn size(&mut self, counts: &Counts, model: &Counts) -> u64 {
        // A model is made for as few bits as possible. With other counts, a shorter header may be worth it.
        let size = self.make_codes(model, core::ptr::eq(counts, model));
        let Scratch { litlen, offset, header, lens, .. } = self;
        lens.fill(0);
        litlen.lengths(lens);
        offset.lengths(lens);
        header.code.lengths(lens);
        size - bits(model, lens) + bits(counts, lens) + extra_size(counts)
    }

    /// Chooses codes for a piece with so many words. Returns the size of the block's tokens with them, with a header, and that with
    /// the static codes. If the first one seems to be at least `least` without the extra bits, and that isn't below the other one,
    /// then there are no codes.
    fn choose_codes(&mut self, counts: &mut Counts, words: usize, least: u32) -> [u64; 2] {
        counts[EOB] = 1;
        let extra = extra_size(counts);
        let fixed = extra + static_size(counts);
        if extra + least as u64 >= fixed {
            return [u64::MAX, fixed];
        }
        // If there are many tokens, a shorter header isn't worth longer codewords.
        [extra + self.make_codes(counts, words < 8192), fixed]
    }
}

/// How long the codeword of each symbol is, with 0 for unused ones
pub(crate) struct Lengths {
    pub(crate) litlen: [u8; NUM_LITLEN],
    pub(crate) offset: [u8; NUM_OFFSET],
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
        /// [`UNKNOWN`] as long as that hasn't been calculated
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
        Segment { input, padded: input, from: 0, base: 0, last: true, known: false }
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
    /// If this isn't 0, the next batch may be from a table of numbers: 1 if the last one was, and 2 if the last piece has many tokens.
    pub(crate) table: u8,
    /// The segment begins behind so many bits of the output.
    start: u64,
    /// How much of the input is in blocks that are written. What is between this and the first piece is going to be stored,
    /// in blocks as large as possible.
    written: usize,
    /// So many pieces wait, in the order of the input. The next one starts where they end.
    waiting: usize,
    pieces: &'a mut [Piece; PIECES],
}

impl<'a, 'o> Stream<'a, 'o> {
    /// A stream with a single segment
    #[cfg(test)]
    pub(crate) fn new(input: &'a [u8], out: &'a mut BitWriter<'o>, memory: &'a mut Memory) -> Stream<'a, 'o> {
        let segment = Segment::whole(input);
        let list = list_for(&segment, &mut memory.list).unwrap();
        Stream::go_on(segment, CONSTANTS.for_ever(), out, list, &mut memory.work).unwrap()
    }

    /// Returns `None` if there isn't enough memory.
    #[inline(always)]
    pub(crate) fn go_on(
        segment: Segment<'a>,
        constants: &'a Constants,
        out: &'a mut BitWriter<'o>,
        list: &'a mut List,
        work: &'a mut Option<Box<Work>>,
    ) -> Option<Stream<'a, 'o>> {
        let Work { pieces, scratch } = get(work)?;
        let (learns, price) = (false, 900);
        let (start, written) = (out.position(), segment.from);
        (pieces[0].at, pieces[0].word) = (written, 0);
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
            table: 1,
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
        let mut maker = Maker::new(self.segment.padded, [at, end], matches);
        loop {
            if self.waiting == PIECES - 1
                || self.pieces[self.waiting % PIECES].word as usize + most_words(end - maker.at) > CAPACITY
            {
                self.write(false);
                self.out.fits()?;
            }
            // In a dictionary, only the symbols can be of interest.
            let known = self.segment.known;
            let [done, long] = if known && !self.learns { [true; 2] } else { self.take(&mut maker) };
            if known {
                (self.pieces[0].at, self.written) = (end, end);
                break;
            }
            // Another match finder takes over if it is the better one for data like this, and if enough is left to pay for the change.
            // It does the same piece again.
            if long != self.long && self.segment.input.len() - end > 1 << 14 {
                if !long {
                    // For this one, the segment ends here.
                    (self.segment.input, self.segment.last) = (&self.segment.input[..self.at()], false);
                    self.write(true);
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
    /// joined with other pieces, and the two don't mix.
    pub(crate) fn block(
        &mut self,
        end: usize,
        matches: &Matches,
        counts: &Counts,
        model: &Counts,
    ) -> Result<(), NoSpace> {
        let from = self.pieces[0].at;
        let sizes = [self.scratch.size(counts, model), extra_size(counts) + static_size(counts)];
        self.write_as([from, end], !0, sizes, 0..0, Some(Maker::new(self.segment.padded, [from, end], matches)));
        self.pieces[0].at = end;
        self.out.fits()
    }

    /// See [`Scratch::size`].
    pub(crate) fn size(&mut self, counts: &Counts, model: &Counts) -> u64 {
        self.scratch.size(counts, model)
    }

    /// How long each codeword is after that
    pub(crate) fn lens(&self) -> &[u8; 512] {
        &self.scratch.lens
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
        (piece.size, piece.gain) = (estimate(&piece.counts, nothing, self.price), UNKNOWN);
        (after.at, after.word) = (maker.at, next as u32);
        let (bytes, tokens) = (maker.at - piece.at, next - word + maker.direct);
        if tokens * 2 > bytes {
            self.table = 2;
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
        let [Piece { at: from, word, rows, size, .. }, Piece { at: end, word: next, .. }, ..] = *self.pieces;
        // An estimate is enough to save time, but with few different symbols, a header is much shorter.
        let least = if self.learns { 0 } else { (size / 256 + HEADER).saturating_sub(self.price) };
        let (word, next) = (word as usize, next as usize);
        let counts = &mut self.pieces[0].counts;
        let sizes = prof!(codes, self.scratch.choose_codes(counts, next - word, least));
        self.write_as([from, end], rows, sizes, word..next, None);
    }

    /// Writes a block that takes so many bits with the codes in memory and with the static ones, or stores it. Its tokens are some
    /// words of the list, and those that a maker still has to make.
    fn write_as(
        &mut self,
        [from, end]: [usize; 2],
        rows: u32,
        [dynamic, fixed]: [u64; 2],
        words: Range<usize>,
        maker: Option<Maker>,
    ) {
        let done = end == self.segment.input.len();
        let last = done && self.segment.last;
        count!(blocks, 1);
        let bits = 3 + dynamic.min(fixed);
        let start = self.out.position();
        let coded = start + self.stored_size(from, false) + bits;
        let stored = start + self.stored_size(end, last);
        // Even if everything after this block gets stored, it all has to stay below the limit.
        let limit = self.start + (end - self.segment.from) as u64 * 8;
        let coded_is_less = coded < stored && (coded <= limit || done);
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
            prof!(header, header.write(table, self.out));
            prof!(tables, table::fill(table, litlen.parts(), offset.parts(), rows));
            table
        } else {
            &self.constants.table
        };
        prof!(write, write(table, &self.list[words], self.segment.input, self.out));
        if let Some(mut maker) = maker {
            // They are more than the list has room for.
            let mut done = false;
            while !done {
                let words;
                (words, done) = maker.fill(self.list, 0);
                write(table, self.list.get(..words).unwrap_or_default(), self.segment.input, self.out);
            }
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
    pub(crate) fn lengths(&mut self) -> (Lengths, u32, u32) {
        let new = self.scratch.recent[SYMBOLS] == 0;
        let used = if new { self.sample() } else { 0 };
        let recent = &self.scratch.recent;
        let bytes = recent[SYMBOLS].max(1);
        let mut lens = lengths(recent);
        // At most some million bytes are known, so 32 bits are enough.
        let size = (bits(&recent[..SYMBOLS], &lens) + extra_size(recent)) as u32;
        let mut literals = *recent;
        literals[EOB..].fill(0);
        let (alone, count) = (lengths(&literals), sum(&literals));
        let alone_bits = bits(&literals[..SYMBOLS], &alone) as u32;
        let mut average = (size + bytes / 2) / bytes;
        let mut literals = 16 * alone_bits / count.max(1);
        if new {
            self.forget();
            // The logarithm, rounded, but at least 1
            let len = (used * used | 2).ilog2().div_ceil(2) as u8;
            for (symbol, to) in lens.iter_mut().enumerate() {
                no_unrolling();
                *to = if symbol < EOB { len } else { 0 };
            }
            average = 4;
            literals += 12; // That's what they take without matches. With them, it becomes a bit more.
        }
        let mut all = Lengths { litlen: [0; OFFSETS], offset: [0; 32] };
        all.litlen.copy_from_slice(&lens[..OFFSETS]);
        all.offset.copy_from_slice(&lens[OFFSETS..][..32]);
        (all, average, literals)
    }

    /// What a match with only 3 bytes would gain, in 16ths of a bit, if it cost as much as the latest matches do on average. These are
    /// the results of [`lengths`](Self::lengths).
    #[allow(dead_code)] // for the match finder without SIMD instructions
    pub(crate) fn short(&self, lens: &Lengths) -> i32 {
        let recent = &self.scratch.recent;
        let (literals, matches) = recent[..OFFSETS].split_at(EOB);
        let each = |bits: u64, counts| (16 * bits as u32 / sum(counts).max(1)) as i32;
        let offsets = bits(&recent[OFFSETS..], &lens.offset) + extra_size(recent);
        3 * each(bits(literals, &lens.litlen), literals) - each(bits(matches, &lens.litlen[EOB..]) + offsets, matches)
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

/// The list for a segment, in steps of 1 KB, so that inputs that get a bit larger each time don't need new memory each time
#[inline(always)]
pub(super) fn list_for<'a>(segment: &Segment, memory: &'a mut Box<[u8]>) -> Option<&'a mut List> {
    Some(grow(memory, 4 * list_len((segment.input.len() - segment.from) | 1023))?.as_chunks_mut().0)
}

/// Writes a segment as a single block with the static codes, or stores it if that isn't larger. Without a look at how often there is
/// what, messages of 64 bytes take half as many instructions.
#[inline(always)]
pub(crate) fn write_few(segment: &Segment, matches: &Matches, table: &Table, list: &mut List, out: &mut BitWriter) {
    let Segment { input, padded, from, last, .. } = *segment;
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
