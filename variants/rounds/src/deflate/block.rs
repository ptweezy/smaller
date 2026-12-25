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
use super::codes::Code;
use super::counts::*;
use super::header::Header;
#[cfg(test)]
use super::table::CONSTANTS;
use super::table::{self, Constants, Table};
use super::tables::SYMBOLS;
use super::tokens::*;
use super::write::{write, write_each};
use crate::common::*;
use crate::mem::{get, grow};
use alloc::boxed::Box;
use core::mem::replace;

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

    /// Where a match starts, its length and its offset. Behind the last one, there is one without a length at the `end`.
    #[inline(never)]
    pub(crate) fn get(&self, i: usize, end: usize) -> (usize, [u32; 2]) {
        match (self.start.get(i), self.end.get(i), self.offset.get(i)) {
            (Some(from), Some(to), Some(&offset)) if i < self.count => {
                (self.base + *from as usize, [to - from, offset])
            }
            _ => (end, [0; 2]),
        }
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
    /// The tokens of all pieces that wait, with 4 bytes each. This is only as long as the largest segment so far has needed: new memory
    /// has to be cleared, and all of it would take longer than a small input.
    list: Box<[u8]>,
    work: Option<Box<Work>>,
}
/// Up to so many bytes get a shorter list.
const FEW_BYTES: usize = 4096;

zeroable! {
    struct Work {
        pieces: [Piece; PIECES],
        scratch: Scratch,
    }
}
zeroable! {
    struct Scratch {
        batch: Batch,
        counter: Counter,
        litlen: Code,
        offset: Code,
        /// The latest symbols, for the levels that want to know what they cost. Behind them is how many bytes they are from.
        recent: Counts,
        /// The counts of an empty piece
        nothing: Counts,
        header: Header,
        table: Table,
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
        self.litlen.make(&counts[..OFFSETS], 0, LITLEN_LIMIT, smooth)
            + self.offset.make(&counts[OFFSETS..SYMBOLS], OFFSETS, MAX_CODELEN as u32, smooth)
            + self.header.make(&self.litlen, &self.offset)
    }

    /// Chooses codes for a piece with so many words. Returns the size of the block's tokens with them, with a header, and that with
    /// the static codes. If the first one seems to be at least `least` without the extra bits, and that isn't below the other one,
    /// then there are no codes.
    fn choose_codes(&mut self, counts: &mut Counts, words: usize, least: u32) -> (u64, u64) {
        counts[EOB] = 1;
        let [litlens, offsets] = [0..OFFSETS, OFFSETS..SYMBOLS].map(|symbols| sum(&counts[symbols]));
        let extra = extra_size(counts);
        let fixed = extra + static_size(counts, litlens, offsets);
        if extra + least as u64 >= fixed {
            return (u64::MAX, fixed);
        }
        // If there are many tokens, a shorter header isn't worth longer codewords.
        (extra + self.make_codes(counts, words < 8192), fixed)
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
    /// The same bytes, and then either nothing, or [`PADDING`] zeros and anything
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
    constants: &'a Constants,
    /// Whether [`lengths`](Self::lengths) has to know the symbols
    pub(crate) learns: bool,
    /// Whether the last piece and the one before are better as two blocks. Then the data has changed.
    pub(crate) changed: bool,
    /// What one more block costs in bits, except for the 2 for each symbol in its header. For the fast levels, half of this
    /// stands for the time that it takes, because more matches can be found in the same time.
    pub(crate) price: u32,
    /// Blocks can also begin where so many bytes have come together, but only in front of every few matches.
    pub(crate) most: usize,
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
        Stream::go_on(Segment::whole(input), CONSTANTS.wait(), out, memory).unwrap()
    }

    /// Returns `None` if there isn't enough memory.
    #[inline(always)]
    pub(crate) fn go_on(
        segment: Segment<'a>,
        constants: &'a Constants,
        out: &'a mut BitWriter<'o>,
        memory: &'a mut Memory,
    ) -> Option<Stream<'a, 'o>> {
        let bytes = segment.input.len() - segment.from;
        let list = grow(&mut memory.list, 4 * list_len(if bytes <= FEW_BYTES { FEW_BYTES } else { CAPACITY }))?;
        let (list, Work { pieces, scratch }) = (list.as_chunks_mut().0, get(&mut memory.work)?);
        let (learns, price, most) = (false, 900, usize::MAX);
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
            most,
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
        let mut maker = Maker::new(&self.segment.input[..end], at, matches);
        maker.most = self.most;
        loop {
            self.make_room(end - maker.at)?;
            // In a dictionary, only the symbols can be of interest.
            let known = self.segment.known;
            let done = known && !self.learns || self.take(&mut maker);
            if known {
                (self.pieces[0].at, self.written) = (end, end);
                return Ok(());
            }
            self.changed = self.waiting > 0 && self.gain(self.waiting - 1) == 0;
            self.waiting += 1;
            if done {
                if end == self.segment.input.len() {
                    self.write(true);
                }
                return self.out.fits();
            }
        }
    }

    /// Makes sure that there is room for the next piece, which has up to so many bytes.
    #[inline(never)]
    fn make_room(&mut self, bytes: usize) -> Result<(), NoSpace> {
        if self.waiting == PIECES - 1 || self.pieces[self.waiting].word as usize + most_words(bytes) > CAPACITY {
            self.write(false);
        }
        self.out.fits()
    }

    /// Calls `f` as if the latest symbols were only those of the next piece with these matches, which isn't added.
    pub(crate) fn preview(&mut self, end: usize, matches: &Matches, f: impl FnOnce(&Self)) -> Result<(), NoSpace> {
        let at = self.pieces[self.waiting % PIECES].at;
        self.make_room(end - at)?;
        let before = replace(&mut self.scratch.recent, [0; SYMBOLS + 8]);
        let mut maker = Maker::new(&self.segment.input[..end], at, matches);
        while !self.take(&mut maker) {}
        f(self);
        self.scratch.recent = before;
        Ok(())
    }

    /// The same as [`add`](Self::add), but the block ends there, too.
    #[allow(dead_code)] // for the high levels
    pub(crate) fn block(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        self.add(end, matches)?;
        self.write(true);
        self.out.fits()
    }

    /// Makes one more piece, as large as there is room for in the list, but doesn't add it to the others yet. Returns whether
    /// this was all.
    fn take(&mut self, maker: &mut Maker) -> bool {
        let Scratch { batch, counter, recent, nothing, .. } = &mut *self.scratch;
        let rest = self.pieces.get_mut(self.waiting..);
        let Some([piece, after]) = rest.and_then(|pieces| pieces.first_chunk_mut()) else { return true };
        let word = piece.word as usize;
        let (next, done) = prof!(list, maker.fill(self.list, word, batch));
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
        done
    }

    /// How much smaller the output gets if a piece is joined with the next one, which is there, too
    #[inline(never)]
    fn gain(&mut self, i: usize) -> u32 {
        let Some([a, b, next]) = self.pieces.get_mut(i..).and_then(|rest| rest.first_chunk_mut()) else { return 0 };
        if a.gain == UNKNOWN {
            let apart = a.size.saturating_add(b.size);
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
        let done = end == self.segment.input.len();
        let last = done && self.segment.last;
        // An estimate is enough to save time, but with few different symbols, a header is much shorter.
        let least = if self.learns { 0 } else { (size / 256 + HEADER).saturating_sub(self.price) };
        let (word, next) = (word as usize, next as usize);
        let counts = &mut self.pieces[0].counts;
        let (dynamic, fixed) = prof!(codes, self.scratch.choose_codes(counts, next - word, least));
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
        prof!(write, write(table, &self.list[word..next], self.segment.input, self.out));
        self.out.append(table[EOB]);
        debug_assert_eq!(self.out.position(), coded);
        self.written = end;
    }

    /// Forgets the symbols of earlier streams. Whoever asks for [`lengths`](Self::lengths) has to do this when a stream begins.
    pub(crate) fn forget(&mut self) {
        self.scratch.recent.fill(0);
    }

    /// Takes about 1024 of the first bytes for the latest symbols, and returns how many different ones there are.
    pub(crate) fn sample(&mut self) -> u32 {
        let (recent, bytes) = (&mut self.scratch.recent, self.segment.input);
        let (bytes, mut used) = (&bytes[..bytes.len().min(8192)], 0);
        recent.fill(0);
        // The distance is odd, because many files have records of 2, 4 or 8 bytes.
        for &byte in bytes.iter().step_by(bytes.len() / 1024 | 1) {
            no_unrolling();
            let count = &mut recent[byte as usize];
            used += (*count == 0) as u32;
            *count += 1;
        }
        recent[SYMBOLS] = 4096;
        used
    }

    /// How long the codewords of the latest symbols would be, how many bits a byte takes with them on average, and how many 16ths
    /// of a bit a literal
    pub(crate) fn lengths(&self) -> (Lengths, u32, u32) {
        let recent = &self.scratch.recent;
        let bytes = recent[SYMBOLS].max(1) as u64;
        let lens = lengths(recent);
        let size = bits(&recent[..SYMBOLS], &lens) + extra_size(recent);
        let mut literals = *recent;
        literals[EOB..].fill(0);
        let (alone, count) = (lengths(&literals), literals.iter().sum::<u32>() as u64);
        let alone_bits = bits(&literals[..SYMBOLS], &alone);
        let (litlen, offset) = lens.split_first_chunk().unwrap();
        let average = ((size + bytes / 2) / bytes) as u32;
        let offset = *offset.first_chunk().unwrap();
        (Lengths { litlen: *litlen, offset }, average, (16 * alone_bits / count.max(1)) as u32)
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

/// Writes a segment as a single block with the static codes, straight from the matches. With messages of 64 bytes, this takes a third
/// of the time of a list whose tokens get counted, and it needs no memory for that. It isn't for more than some KB.
#[inline(never)]
pub(crate) fn write_few(segment: &Segment, matches: &Matches, table: &Table, out: &mut BitWriter) {
    let Segment { input, from, last, .. } = *segment;
    let start = out.bits();
    out.put(last as u64 | (BLOCK_STATIC as u64) << 1, 3);
    let mut at = from;
    for i in 0..=matches.count {
        let (next, [mut left, offset]) = matches.get(i, input.len());
        for &byte in input.get(at..next).unwrap_or_default() {
            no_unrolling();
            out.append(table[byte as usize]);
        }
        at = next + left as usize;
        while left != 0 {
            write_each(table, &[next_length(&mut left), lone_offset(offset)], out);
        }
    }
    out.append(table[EOB]);
    let bytes = input.get(from..).unwrap_or_default();
    if out.position() >= start.size + stored_size(start.size, bytes.len(), last) {
        out.back(start);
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
