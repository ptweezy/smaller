//! From matches to compressed blocks: what the match finders of all levels hand over, and what becomes of it.
//!
//! A match finder goes through the input from start to end. Whenever it has the matches of a piece, about 16 KB, it calls
//! [`Stream::add`] with the end of this piece and with the list of its [`Matches`]. All other bytes of the piece are
//! literals, which are read from the input, so a match finder never has to touch them.
//!
//! The matches become tokens right away, and those get counted. A block consists of one or more pieces: neighbours are
//! joined as long as that makes the output smaller, which can be told well enough from their counts.
use super::NoSpace;
use super::bits::{BitWriter, Window};
use super::codes::Code;
use super::counts::*;
use super::header::Header;
use super::table;
use super::tables::SYMBOLS;
use super::tokens::*;
use super::write::write;
use crate::common::*;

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

    /// Whether so many bytes have at most `most` tokens with these matches
    fn few(&self, bytes: usize, most: usize) -> bool {
        let (mut tokens, count) = (bytes + self.count, self.count);
        if bytes > 4096 || count > most {
            return false;
        }
        for (end, start) in self.end[..count].iter().zip(&self.start[..count]) {
            no_unrolling();
            tokens -= (end - start) as usize;
        }
        tokens <= most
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

zeroable! {
    /// Memory for what a stream is working on
    pub(crate) struct Scratch {
        /// The tokens of all pieces that wait
        list: List,
        /// The counts of a piece are at its number.
        counts: [Counts; PIECES],
        batch: Batch,
        counter: Counter,
        litlen: Code,
        offset: Code,
        /// The latest symbols, for the levels that want to know what they cost. Behind them is how many bytes they are from.
        recent: Counts,
        header: Header,
        table: table::Table,
        /// The table of the static codes, once a block has needed it
        static_table: table::Table,
        has_static: bool,
        spare: Window,
    }
}

/// For up to so many words, codes are only made if they seem to be worth it, because this takes longer than everything else. In
/// messages of 256 bytes, half of the blocks get smaller with them. Their header has about so many bits, and 2 for each symbol.
const FEW_WORDS: usize = 400;
const HEADER: u32 = 215;

impl Scratch {
    /// Makes the codes and the header for a piece, and returns its size without the 3 bits at the start of a block and
    /// extra bits.
    #[inline(never)]
    fn make_codes(&mut self, piece: usize, smooth: [u32; 2]) -> u64 {
        let counts = &self.counts[piece % PIECES];
        // The last 32 symbols are the columns of offsets.
        self.litlen.make(counts, 0..SYMBOLS / 64, !0 >> 32, LITLEN_LIMIT, smooth[0])
            + self.offset.make(counts, OFFSETS / 64..SYMBOLS / 64, OFFSET_COLUMNS, MAX_CODELEN as u32, smooth[1])
            + self.header.make(&self.litlen, &self.offset)
    }

    /// Chooses codes for a piece with so many words. Returns the size of the block's tokens with them, with a header, and
    /// that with the static codes. If it's `quick`, there may be no others for a small piece.
    fn choose_codes(&mut self, piece: usize, words: usize, all: bool, quick: bool) -> (u64, u64) {
        let counts = &mut self.counts[piece % PIECES];
        counts[EOB] = 1;
        let [litlens, offsets] = [0..OFFSETS, OFFSETS..SYMBOLS].map(|symbols| sum(&counts[symbols]));
        let extra = extra_size(counts);
        let fixed = extra + static_size(counts, litlens, offsets);
        if quick && words < FEW_WORDS && extra + (size(counts, HEADER) / 256) as u64 >= fixed {
            return (u64::MAX, fixed);
        }
        // If there are many tokens, a shorter header isn't worth longer codewords.
        let mut best = if all || words < 8192 { [16; 2] } else { [0; 2] };
        let (mut now, mut dynamic) = (best, self.make_codes(piece, best));
        for i in 0..if all { 6 } else { 0 } {
            // First for literals and lengths, then for offsets
            now = best;
            now[i / 3] = [0, 8, 32][i % 3];
            let bits = self.make_codes(piece, now);
            if bits < dynamic {
                (dynamic, best) = (bits, now);
            }
        }
        if now != best {
            self.make_codes(piece, best);
        }
        (extra + dynamic, fixed)
    }

    /// Makes the table of the static codes.
    fn set_static(&mut self) {
        let Scratch { litlen, offset, static_table, has_static, .. } = self;
        if !*has_static {
            litlen.set(&[[0, 144, 8, 0], [144, 256, 9, 0], [256, 280, 7, 0], [280, 288, 8, 0]]);
            let [first, nothing, end] = [OFFSETS, NOTHING, SYMBOLS].map(|symbol| symbol as u16);
            offset.set(&[[first, nothing, 5, 0], [nothing + 1, end, 5, 0]]);
            table::fill(static_table, litlen, offset, !0);
            *has_static = true;
        }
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

/// A part of the input whose tokens are in the list. It becomes a block, or a part of one.
#[derive(Clone, Copy)]
struct Piece {
    /// Where it starts in the input, and its first word in the list. It ends where the next one starts.
    at: usize,
    word: usize,
    number: usize,
    /// A bit for each row of matches that it needs in the table
    rows: u32,
    /// About how many bits it takes as a block, times 256, and how many less if it is joined with the next one. The number 0
    /// and [`UNKNOWN`] stand for what hasn't been calculated yet.
    size: u32,
    gain: u32,
}
const UNKNOWN: u32 = !0;

/// The part of a stream that gets compressed in one go. If all of it is there from the start, that's the only one.
#[derive(Clone, Copy)]
pub(crate) struct Segment<'a> {
    /// The bytes to compress are those from `from` on. Matches can refer to the ones in front of them, too: that's either the
    /// last [`HISTORY`] bytes of the stream so far, or more, or else all that there are.
    pub(crate) input: &'a [u8],
    /// The same bytes, and then as many zeros as there are for sure behind them in memory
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

/// More than the largest offset, so that match finders can also compare some bytes in front of a match
pub(crate) const HISTORY: usize = WINDOW_SIZE + 16;

/// A segment on its way into the output
pub(crate) struct Stream<'a, 'o> {
    pub(crate) segment: Segment<'a>,
    pub(crate) out: BitWriter<'o>,
    scratch: &'a mut Scratch,
    /// Whether to try several codes for each block, which takes some ten thousand cycles more. It makes blocks of 1 KB
    /// 0.2% smaller, those of 4 KB 0.1%, and those of 64 KB 0.02%.
    pub(crate) best: bool,
    /// Whether small segments may get the static codes without a look at others: with few tokens right away, and otherwise if
    /// an estimate says that others aren't worth their header
    pub(crate) quick: bool,
    /// How many tokens are few, at most 1024. With 64, the header of other codes would nearly always take more than they save. 192 is
    /// for speed: messages of 128 to 512 bytes take 20 to 60% less time, but get 2 to 4% larger.
    pub(crate) few: usize,
    /// Whether [`lengths`](Self::lengths) has to know the symbols
    pub(crate) learns: bool,
    /// What one more block costs in bits, except for the 2 for each symbol in its header. For the fast levels, half of this
    /// stands for the time that it takes, because more matches can be found in the same time.
    pub(crate) price: u32,
    /// The segment begins behind so many bits of the output.
    start: u64,
    /// How much of the input is in blocks that are written. What is between this and the first piece is going to be stored,
    /// in blocks as large as possible.
    written: usize,
    /// So many pieces wait, in the order of the input. The next one starts where they end.
    waiting: usize,
    pieces: [Piece; PIECES],
}

impl<'a, 'o> Stream<'a, 'o> {
    /// A stream with a single segment
    #[cfg(test)]
    pub(crate) fn new(input: &'a [u8], out: &'o mut [u8], scratch: &'a mut Scratch) -> Stream<'a, 'o> {
        Stream::go_on(Segment::whole(input), BitWriter::new(out), scratch)
    }

    pub(crate) fn go_on(segment: Segment<'a>, out: BitWriter<'o>, scratch: &'a mut Scratch) -> Stream<'a, 'o> {
        let (at, start) = (segment.from, out.position());
        let pieces = core::array::from_fn(|number| Piece { at, word: 0, number, rows: 0, size: 0, gain: UNKNOWN });
        let (best, quick, few, learns, price) = (false, false, 64, false, 900);
        Stream { segment, out, scratch, best, quick, few, learns, price, start, written: at, waiting: 0, pieces }
    }

    /// Goes on with the next piece, which is everything up to `end`. Pieces of 16 KB are best, and [`BLOCK_MAX`] is the most.
    /// The last one ends where the input does: with it, everything gets written.
    ///
    /// The output never gets larger than if the whole segment were stored, however the pieces are cut.
    pub(crate) fn add(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        let alone = self.waiting == 0 && end == self.segment.input.len() && !self.segment.known;
        if self.quick && alone && matches.few(end - self.written, self.few) {
            return self.write_few(matches);
        }
        let at = self.pieces[self.waiting % PIECES].at;
        debug_assert!(end - at <= BLOCK_MAX);
        let mut maker = Maker::new(&self.segment.input[..end], at, matches);
        loop {
            if self.waiting == PIECES - 1
                || self.pieces[self.waiting % PIECES].word + most_words(end - maker.at) > CAPACITY
            {
                self.write(false)?;
            }
            // In a dictionary, only the symbols can be of interest.
            let known = self.segment.known;
            let done = known && !self.learns || self.take(&mut maker);
            if known {
                (self.pieces[0].at, self.written) = (end, end);
                return Ok(());
            }
            self.waiting += 1;
            if done {
                return if end == self.segment.input.len() { self.write(true) } else { Ok(()) };
            }
        }
    }

    /// Writes the rest of the input as a block with the static codes, straight from the matches. In messages of 64 bytes, this takes
    /// a third of the time of a list whose tokens get counted.
    #[inline(never)]
    fn write_few(&mut self, matches: &Matches) -> Result<(), NoSpace> {
        self.scratch.set_static();
        let Scratch { static_table: table, spare, .. } = &mut *self.scratch;
        let (input, last, mut tail) = (self.segment.input, self.segment.last, self.out.tail(spare));
        let (mut at, mut i) = (self.written, 0);
        let (mut word, mut bits) = ((last as u64 | (BLOCK_STATIC as u64) << 1) << 61, 3);
        loop {
            no_unrolling();
            tail.append(word, bits);
            if at > input.len() {
                break;
            }
            if i < matches.count && at >= matches.base + matches.start[i] as usize {
                let (rest, offset) = (matches.base + matches.end[i] as usize - at, matches.offset[i]);
                let len = next_len(rest);
                (word, bits) = match_entry(table, len, offset);
                (at, i) = (at + len, i + (len == rest) as usize);
            } else {
                word = table[input.get(at).map_or(EOB, |&byte| byte as usize)];
                bits = word;
                at += 1;
            }
        }
        let state = tail.state();
        let bits = self.out.appended(state);
        if bits >= self.stored_size(input.len(), last) {
            return self.store(input.len(), last);
        }
        self.out.reserve(bits)?;
        self.out.advance(state, &self.scratch.spare);
        self.written = input.len();
        Ok(())
    }

    /// The same as [`add`](Self::add), but the block ends there, too.
    #[allow(dead_code)] // for the high levels
    pub(crate) fn block(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        self.add(end, matches)?;
        self.write(true)
    }

    /// Makes one more piece, as large as there is room for in the list, but doesn't add it to the others yet. Returns whether
    /// this was all.
    fn take(&mut self, maker: &mut Maker) -> bool {
        let Scratch { list, counts, batch, counter, recent, .. } = &mut *self.scratch;
        let Piece { at, word, number, .. } = self.pieces[self.waiting % PIECES];
        let (next, done) = maker.fill(list, word, batch);
        let (words, block) = (&list[word..next], &self.segment.input[at..maker.at]);
        let counts = &mut counts[number % PIECES];
        self.pieces[self.waiting % PIECES].rows = counter.count(words, block, at, maker.direct, counts);
        if self.learns {
            learn(recent, counts, block.len());
        }
        let after = &mut self.pieces[(self.waiting + 1) % PIECES];
        *after = Piece { at: maker.at, word: next, size: 0, gain: UNKNOWN, ..*after };
        done
    }

    /// Joins neighbours as long as this makes the output smaller, those first that gain the most.
    fn join(&mut self) {
        let price = self.price;
        while self.waiting > 1 {
            let (pieces, counts) = (&mut self.pieces, &mut self.scratch.counts);
            let (mut best, mut most) = (0, 0);
            for i in 0..self.waiting {
                let counts = |piece: &Piece| &counts[piece.number % PIECES];
                let piece = &mut pieces[i % PIECES];
                if piece.size == 0 {
                    piece.size = size(counts(piece), price);
                }
                let Some([a, b, next]) = pieces.get_mut(i.wrapping_sub(1)..).and_then(|rest| rest.first_chunk_mut())
                else {
                    continue;
                };
                if a.gain == UNKNOWN {
                    let apart = a.size.saturating_add(b.size);
                    let long = next.at - a.at > JOINED_MAX || apart > JOINED_SIZE;
                    a.gain = if long { 0 } else { apart.saturating_sub(size_together(counts(a), counts(b), price)) };
                }
                if a.gain > most {
                    (best, most) = (i, a.gain);
                }
            }
            let Some([a, b]) = pieces.get_mut(best.wrapping_sub(1)..).and_then(|rest| rest.first_chunk_mut()) else {
                return;
            };
            if let Ok([to, more]) = counts.get_disjoint_mut([a.number, b.number]) {
                add_all(to, more);
            }
            (a.rows, a.size, a.gain) = (a.rows | b.rows, a.size + b.size - most, UNKNOWN);
            if let Some(before) = pieces.get_mut(best.wrapping_sub(2)) {
                before.gain = UNKNOWN;
            }
            self.remove(best);
        }
    }

    /// Removes a piece from those that wait. Its number is free again.
    #[inline(never)]
    fn remove(&mut self, i: usize) {
        let piece = self.pieces[i % PIECES];
        self.pieces.copy_within(i % PIECES + 1.., i % PIECES);
        self.pieces[PIECES - 1] = piece;
        self.waiting -= 1;
    }

    /// Writes all blocks, except for the last one if it may go on in the next piece.
    #[inline(never)]
    fn write(&mut self, all: bool) -> Result<(), NoSpace> {
        self.join();
        while self.waiting > 1 || self.waiting == 1 && (all || self.pieces[1].word - self.pieces[0].word > CAPACITY / 2)
        {
            self.write_block()?;
            self.remove(0);
        }
        // The tokens that are left move to the front.
        let pieces = &mut self.pieces[..=self.waiting % PIECES];
        let (first, end) = (pieces[0].word, pieces[pieces.len() - 1].word);
        self.scratch.list.copy_within(first..end, 0);
        for piece in pieces {
            piece.word -= first;
        }
        Ok(())
    }

    /// Writes the first piece as a block.
    fn write_block(&mut self) -> Result<(), NoSpace> {
        let [Piece { at: from, word, number, rows, .. }, Piece { at: end, word: next, .. }, ..] = self.pieces;
        let done = end == self.segment.input.len();
        let last = done && self.segment.last;
        let (dynamic, fixed) = self.scratch.choose_codes(number, next - word, self.best, self.quick);
        let bits = 3 + dynamic.min(fixed);
        let start = self.out.position();
        let coded = start + self.stored_size(from, false) + bits;
        let stored = start + self.stored_size(end, last);
        // Even if everything after this block gets stored, it all has to stay below the limit.
        let limit = self.start + (end - self.segment.from) as u64 * 8;
        if coded >= stored || coded > limit && !done {
            return if done { self.store(end, last) } else { Ok(()) };
        }
        self.store(from, false)?;
        self.out.reserve(bits)?;
        let kind = if dynamic < fixed { BLOCK_DYNAMIC } else { BLOCK_STATIC };
        self.out.put(last as u64 | (kind as u64) << 1, 3);
        let Scratch { litlen, offset, header, table, spare, .. } = &mut *self.scratch;
        if dynamic < fixed {
            header.write(table, &mut self.out, spare);
            table::fill(table, litlen, offset, rows);
        } else {
            self.scratch.set_static();
        }
        let Scratch { list, table, static_table, spare, .. } = &mut *self.scratch;
        let table = if dynamic < fixed { table } else { static_table };
        write(table, &list[word..next], &self.segment.input[from..end], from, &mut self.out, spare);
        let entry = table[EOB];
        self.out.put(entry >> (entry.wrapping_neg() & 63), entry as u32 & 63);
        debug_assert_eq!(self.out.position(), coded);
        self.written = end;
        Ok(())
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
        used
    }

    /// How long the codewords of the latest symbols would be, how many bits a byte takes with them on average, and how many 16ths
    /// of a bit a literal
    ///
    /// Matches make literals more expensive, and then even more matches seem to be worth it. If all bytes would take less as
    /// literals, that has gone too far, and this only tells about literals. In hexadecimal numbers, it saves a tenth.
    pub(crate) fn lengths(&self) -> (Lengths, u32, u32) {
        let recent = &self.scratch.recent;
        let bytes = recent[SYMBOLS].max(1) as u64;
        let mut lens = lengths(recent);
        let mut size = bits(&recent[..SYMBOLS], &lens) + extra_size(recent);
        let mut literals = *recent;
        literals[EOB..].fill(0);
        let (alone, count) = (lengths(&literals), literals.iter().sum::<u32>() as u64);
        let alone_bits = bits(&literals[..SYMBOLS], &alone);
        let size_alone = alone_bits * bytes / count.max(1);
        if count > 0 && size_alone < size {
            (lens, size) = (alone, size_alone);
        }
        let (litlen, columns) = lens.split_first_chunk().unwrap();
        let offset = core::array::from_fn(|symbol| columns[symbol + (symbol >= 2) as usize]);
        let average = ((size + bytes / 2) / bytes) as u32;
        (Lengths { litlen: *litlen, offset }, average, (16 * alone_bits / count.max(1)) as u32)
    }

    /// The size in bits of what isn't written yet up to `end`, if that is stored
    fn stored_size(&self, end: usize, last: bool) -> u64 {
        stored_size(self.out.position(), end - self.written, last)
    }

    /// Stores what isn't written yet up to `end`.
    pub(crate) fn store(&mut self, end: usize, last: bool) -> Result<(), NoSpace> {
        let bytes = &self.segment.input[self.written..end];
        self.written = end;
        store(bytes, last, &mut self.out)
    }

    /// The size of the output in bytes
    #[cfg(test)]
    pub(crate) fn finish(self) -> usize {
        self.out.bits().bytes()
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
pub(super) fn store(mut bytes: &[u8], last: bool, out: &mut BitWriter) -> Result<(), NoSpace> {
    out.reserve(stored_size(out.position(), bytes.len(), last))?;
    let mut done = bytes.is_empty() && !last;
    while !done {
        let (now, rest) = bytes.split_at(bytes.len().min(STORED_MAX));
        (bytes, done) = (rest, rest.is_empty());
        out.put((last & done) as u64 | (BLOCK_STORED as u64) << 1, 3);
        let n = now.len() as u16;
        out.put_bytes(&(n as u32 | (!n as u32) << 16).to_le_bytes());
        out.put_bytes(now);
    }
    Ok(())
}
