//! From matches to compressed blocks: what the match finders of all levels hand over, and what becomes of it.
//!
//! A match finder goes through the input from start to end. Whenever it has enough for a block, it calls
//! [`Stream::block`] with the end of the block and with the list of its [`Matches`]. All other bytes of the block are
//! literals, which are read from the input, so a match finder never has to touch them.
use super::NoSpace;
use super::bits::{BitWriter, Window};
use super::codes::Code;
use super::counts::Counts;
use super::header::Header;
use super::simd::Batch;
use super::table;
use super::tables::SYMBOLS;
use super::tokens::{List, Maker, NOTHING, OFFSET_COLUMNS, OFFSETS};
use super::write::write;
use crate::common::*;

/// The matches of one block, in the order of the input, which don't overlap.
///
/// Match i says that the bytes from `base + start[i]` to `base + end[i]` are the same as those that begin `offset[i]`
/// bytes earlier. That it's true is up to the match finder. If it isn't, then the output is wrong, but nothing else
/// happens. A match has at least 3 bytes but can be as long as the block: it gets split here.
///
/// The three lists are apart, because that suits SIMD on both sides: `vpcompressd` can write 16 entries at a time,
/// which needs [`SLACK`](Matches::SLACK) entries of room behind the last one. In return, the encoder may read those,
/// too, so the lists have to be that much longer than `count`. What is in there doesn't matter.
#[derive(Clone, Copy)]
pub(crate) struct Matches<'a> {
    /// Where in the input position 0 is. It can be before the block, which saves match finders a subtraction.
    pub(crate) base: usize,
    pub(crate) count: usize,
    pub(crate) start: &'a [u32],
    pub(crate) end: &'a [u32],
    /// From 1 to 32768
    pub(crate) offset: &'a [u32],
}

impl Matches<'_> {
    pub(crate) const SLACK: usize = 16;
    #[cfg(test)]
    pub(crate) const NONE: Matches<'static> = Matches {
        base: 0,
        count: 0,
        start: &[0; Matches::SLACK],
        end: &[0; Matches::SLACK],
        offset: &[0; Matches::SLACK],
    };
}

/// Splits the length of a match into the parts that DEFLATE can code: so many of 258 bytes, and up to two others.
pub(super) fn split(len: usize) -> (usize, [usize; 2]) {
    match (len / MAX_MATCH, len % MAX_MATCH) {
        (full, 0) => (full, [0, 0]),
        (full @ 1.., rest @ 1..MIN_MATCH) => (full - 1, [MAX_MATCH + rest - MIN_MATCH, MIN_MATCH]),
        (full, rest) => (full, [rest, 0]),
    }
}

zeroable! {
    /// Memory for the block that a stream is working on
    pub(crate) struct Scratch {
        list: List,
        batch: Batch,
        counts: Counts,
        litlen: Code,
        offset: Code,
        header: Header,
        table: table::Table,
        spare: Window,
    }
}

impl Scratch {
    /// Makes the codes and the header, and returns the size of the block without the 3 bits at its start and extra bits.
    #[inline(never)]
    fn make_codes(&mut self, smooth: [u32; 2]) -> u64 {
        let (counts, limit) = (&self.counts.symbols, MAX_CODELEN as u32);
        // The last 32 symbols are the columns of offsets.
        self.litlen.make(counts, 0..SYMBOLS / 64, !0 >> 32, limit, smooth[0])
            + self.offset.make(counts, OFFSETS / 64..SYMBOLS / 64, OFFSET_COLUMNS, limit, smooth[1])
            + self.header.make(&self.litlen, &self.offset)
    }
}

/// The largest stored block
pub(crate) const STORED_MAX: usize = 65535;
/// The largest block, so that all counts fit in the mantissa of a float. More blocks hardly cost anything at this size.
pub(crate) const BLOCK_MAX: usize = 1 << 24;

/// The part of a stream that gets compressed in one go. If all of it is there from the start, that's the only one.
#[derive(Clone, Copy)]
pub(crate) struct Segment<'a> {
    /// The bytes to compress are those from `from` on. Matches can refer to the ones in front of them, too: that's either the
    /// last [`HISTORY`] bytes of the stream so far, or more, or else all that there are.
    pub(crate) input: &'a [u8],
    /// The same bytes, and then as many zeros as there are for sure behind them in memory. This is for the match finders of the
    /// fast levels, which aren't in here yet.
    #[allow(dead_code)]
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
    /// 0.2% smaller, those of 4 KB 0.1%, and those of 64 KB 0.01%.
    pub(crate) best: bool,
    /// The segment begins behind so many bits of the output.
    start: u64,
    /// How much of the input is in blocks that are written
    written: usize,
    /// How much has been handed over. What is between the two is going to be stored, in blocks as large as possible.
    seen: usize,
}

impl<'a, 'o> Stream<'a, 'o> {
    pub(crate) fn go_on(segment: Segment<'a>, out: BitWriter<'o>, scratch: &'a mut Scratch) -> Stream<'a, 'o> {
        let (start, from) = (out.position(), segment.from);
        Stream { segment, out, scratch, best: false, start, written: from, seen: from }
    }

    /// Goes on with the next block, which is everything up to `end`. It can have up to [`BLOCK_MAX`] bytes, but it takes
    /// some hundred matches to make up for its header. The last one ends where the input does.
    ///
    /// The output never gets larger than if the whole segment were stored, however the blocks are cut.
    pub(crate) fn block(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        let (from, done) = (self.seen, end == self.segment.input.len());
        let last = done && self.segment.last;
        debug_assert!(end - from <= BLOCK_MAX);
        self.seen = end;
        if self.segment.known {
            self.written = end;
            return Ok(());
        }
        let Scratch { list, batch, counts, .. } = &mut *self.scratch;
        let input = &self.segment.input[..end];
        counts.clear();
        let (mut maker, mut pieces) = (Maker::new(input, from, matches), 0);
        let words = loop {
            let (words, done) = maker.fill(list, batch);
            counts.add(list, words, &input[from..]);
            pieces += 1;
            if done {
                break words;
            }
        };
        // If there are many tokens, a shorter header isn't worth longer codewords. `words` only has those of the last piece, but
        // more than one piece is always many.
        let (mut best, others): (_, &[u32]) = match words {
            _ if self.best => ([16; 2], &[0, 8, 32]),
            ..8192 if pieces == 1 => ([16; 2], &[]),
            _ => ([0; 2], &[]),
        };
        let (mut now, mut dynamic) = (best, self.scratch.make_codes(best));
        // First for literals and lengths, then for offsets
        for i in 0..2 {
            for &smooth in others {
                now = best;
                now[i] = smooth;
                let bits = self.scratch.make_codes(now);
                (dynamic, best) = if bits < dynamic { (bits, now) } else { (dynamic, best) };
            }
        }
        if now != best {
            self.scratch.make_codes(best);
        }
        let Scratch { counts, litlen, offset, .. } = &*self.scratch;
        let (extra, fixed) = counts.sizes(litlen.total, offset.total);
        let bits = 3 + extra + dynamic.min(fixed);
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
        let Scratch { list, batch, counts, litlen, offset, header, table, spare, .. } = &mut *self.scratch;
        if dynamic < fixed {
            header.write(table, &mut self.out, spare);
        } else {
            litlen.set(&[[0, 144, 8, 0], [144, 256, 9, 0], [256, 280, 7, 0], [280, 288, 8, 0]]);
            let [first, nothing, end] = [OFFSETS, NOTHING, SYMBOLS].map(|symbol| symbol as u16);
            offset.set(&[[first, nothing, 5, 0], [nothing + 1, end, 5, 0]]);
        }
        table::fill(table, litlen, offset, &counts.rows);
        let mut maker = Maker::new(input, from, matches);
        loop {
            // If the block was a single piece, then that is still there.
            let (words, done) = if pieces == 1 { (words, true) } else { maker.fill(list, batch) };
            write(table, list, words, &input[from..], &mut self.out, spare);
            if done {
                break;
            }
        }
        debug_assert_eq!(self.out.position(), coded);
        self.written = end;
        Ok(())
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
    while !bytes.is_empty() || last {
        let (now, rest) = bytes.split_at(bytes.len().min(STORED_MAX));
        let n = now.len() as u16;
        out.put((last && rest.is_empty()) as u64 | (BLOCK_STORED as u64) << 1, 3);
        out.put_bytes(&(n as u32 | (!n as u32) << 16).to_le_bytes());
        out.put_bytes(now);
        bytes = rest;
        if rest.is_empty() {
            break;
        }
    }
    Ok(())
}
