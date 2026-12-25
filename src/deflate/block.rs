//! From matches to compressed blocks: what the match finders of all levels hand over, and what becomes of it.
//!
//! A match finder goes through the input from start to end. Whenever it has enough for a block, it calls
//! [`Stream::block`] with the end of the block and with the list of its [`Matches`]. All other bytes of the block are
//! literals, which are read from the input, so a match finder never has to touch them.
use super::NoSpace;
use super::bits::BitWriter;
use super::codes::{codewords, optimal_lengths};
use super::header::Header;
use super::tables::*;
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

    /// Start and end in the input and offset - 1 of each match
    fn iter(&self) -> impl Iterator<Item = (usize, usize, u32)> {
        let ends = self.end.iter().zip(self.offset);
        self.start.iter().zip(ends).take(self.count).map(|(&s, (&e, &o))| {
            (self.base + s as usize, self.base + e as usize, o.wrapping_sub(1) % WINDOW_SIZE as u32)
        })
    }
}

/// Splits the length of a match into the parts that DEFLATE can code: so many of 258 bytes, and up to two others.
fn split(len: usize) -> (usize, [usize; 2]) {
    match (len / MAX_MATCH, len % MAX_MATCH) {
        (full, 0) => (full, [0, 0]),
        (full @ 1.., rest @ 1..MIN_MATCH) => (full - 1, [MAX_MATCH + rest - MIN_MATCH, MIN_MATCH]),
        (full, rest) => (full, [rest, 0]),
    }
}

/// How often a block uses each symbol
struct Counts {
    litlen: [u32; NUM_LITLEN],
    offset: [u32; NUM_OFFSET],
}

impl Counts {
    fn new(input: &[u8], from: usize, to: usize, matches: &Matches) -> Counts {
        let mut c = Counts { litlen: [0; NUM_LITLEN], offset: [0; NUM_OFFSET] };
        let mut at = from;
        for (start, end, offset) in matches.iter() {
            c.literals(&input[at..start]);
            let (full, rest) = split(end - start);
            let mut parts = full;
            c.litlen[NUM_LITLEN_USED - 1] += full as u32;
            for len in rest {
                if len != 0 {
                    c.litlen[EOB + 1 + LENGTH_SLOT[len - MIN_MATCH] as usize] += 1;
                    parts += 1;
                }
            }
            c.offset[offset_symbol(offset)] += parts as u32;
            at = end;
        }
        c.literals(&input[at..to]);
        c.litlen[EOB] = 1;
        c
    }

    fn literals(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.litlen[b as usize] += 1;
        }
    }

    /// The size of everything between the header and the next block in bits
    fn size(&self, lens: &Lengths) -> u64 {
        let sum =
            |counts: &[u32], lens: &[u8]| counts.iter().zip(lens).map(|(&c, &l)| c as u64 * l as u64).sum::<u64>();
        let extra = |i: usize| offset_extra(i) as u64 * self.offset[i] as u64;
        sum(&self.litlen, &lens.litlen)
            + sum(&self.offset, &lens.offset)
            + sum(&self.litlen[EOB + 1..], &LENGTH_EXTRA)
            + (0..NUM_OFFSET_USED).map(extra).sum::<u64>()
    }
}

/// The length of each symbol's codeword
struct Lengths {
    litlen: [u8; NUM_LITLEN],
    offset: [u8; NUM_OFFSET],
}

/// Those of static blocks
static STATIC_LENGTHS: Lengths = {
    let (mut litlen, mut i) = ([8; NUM_LITLEN], 144);
    while i < 280 {
        litlen[i] = if i < 256 { 9 } else { 7 };
        i += 1;
    }
    Lengths { litlen, offset: [5; NUM_OFFSET] }
};

struct Codes<'a> {
    lens: &'a Lengths,
    litlen: [u16; NUM_LITLEN],
    offset: [u16; NUM_OFFSET],
}

impl Codes<'_> {
    fn new(lens: &Lengths) -> Codes<'_> {
        let mut c = Codes { lens, litlen: [0; NUM_LITLEN], offset: [0; NUM_OFFSET] };
        codewords(&lens.litlen, &mut c.litlen);
        codewords(&lens.offset, &mut c.offset);
        c
    }

    fn write(&self, out: &mut BitWriter, input: &[u8], from: usize, to: usize, matches: &Matches) {
        let mut at = from;
        for (start, end, offset) in matches.iter() {
            self.literals(out, &input[at..start]);
            let (full, rest) = split(end - start);
            for _ in 0..full {
                self.matched(out, MAX_MATCH, offset);
            }
            for len in rest {
                if len != 0 {
                    self.matched(out, len, offset);
                }
            }
            at = end;
        }
        self.literals(out, &input[at..to]);
        self.symbol(out, EOB);
    }

    #[inline(always)]
    fn symbol(&self, out: &mut BitWriter, symbol: usize) {
        out.put(self.litlen[symbol] as u64, self.lens.litlen[symbol] as u32);
    }

    fn literals(&self, out: &mut BitWriter, bytes: &[u8]) {
        for &b in bytes {
            self.symbol(out, b as usize);
        }
    }

    fn matched(&self, out: &mut BitWriter, len: usize, offset: u32) {
        let len = (len - MIN_MATCH) & 0xff;
        let slot = LENGTH_SLOT[len] as usize;
        self.symbol(out, EOB + 1 + slot);
        let extra = LENGTH_EXTRA[slot] as u32;
        out.put(len as u64 & ((1 << extra) - 1), extra); // The first length of each symbol, minus 3, ends in zeros.
        let symbol = offset_symbol(offset);
        let (len, extra) = (self.lens.offset[symbol] as u32, offset_extra(symbol));
        let low = offset as u64 & ((1 << extra) - 1);
        out.put(self.offset[symbol] as u64 | low << len, len + extra);
    }
}

/// The largest stored block
pub(crate) const STORED_MAX: usize = 65535;

/// One input on its way into one output
pub(crate) struct Stream<'a> {
    input: &'a [u8],
    out: BitWriter<'a>,
    /// How much of the input is in blocks that are written
    written: usize,
    /// How much has been handed over. What is between the two is going to be stored, in blocks as large as possible.
    seen: usize,
}

impl<'a> Stream<'a> {
    pub(crate) fn new(input: &'a [u8], out: &'a mut [u8]) -> Stream<'a> {
        Stream { input, out: BitWriter::new(out), written: 0, seen: 0 }
    }

    /// Goes on with the next block, which is everything up to `end`. It can have any size, but it takes some hundred
    /// matches to make up for its header.
    ///
    /// The stream never gets larger than if the whole input were stored, however the blocks are cut.
    pub(crate) fn block(&mut self, end: usize, matches: &Matches) -> Result<(), NoSpace> {
        let (from, last) = (self.seen, end == self.input.len());
        self.seen = end;
        let counts = Counts::new(self.input, from, end, matches);
        let mut lens = Lengths { litlen: [0; NUM_LITLEN], offset: [0; NUM_OFFSET] };
        optimal_lengths(&counts.litlen, MAX_CODELEN, &mut lens.litlen);
        optimal_lengths(&counts.offset, MAX_CODELEN, &mut lens.offset);
        let header = Header::new(&lens.litlen, &lens.offset);

        let dynamic = 3 + header.size as u64 + counts.size(&lens);
        let fixed = 3 + counts.size(&STATIC_LENGTHS);
        let start = self.out.position();
        let coded = start + self.stored_size(from, false) + dynamic.min(fixed);
        let stored = start + self.stored_size(end, last);
        // Even if everything after this block gets stored, it all has to stay below the limit.
        if coded >= stored || coded > end as u64 * 8 && !last {
            return if last { self.store(end, true) } else { Ok(()) };
        }
        self.store(from, false)?;
        self.out.reserve(dynamic.min(fixed))?;
        let kind = if dynamic < fixed { BLOCK_DYNAMIC } else { BLOCK_STATIC };
        self.out.put(last as u64 | (kind as u64) << 1, 3);
        if dynamic < fixed {
            header.write(&mut self.out);
            Codes::new(&lens).write(&mut self.out, self.input, from, end, matches);
        } else {
            Codes::new(&STATIC_LENGTHS).write(&mut self.out, self.input, from, end, matches);
        }
        debug_assert_eq!(self.out.position(), coded);
        self.written = end;
        Ok(())
    }

    /// The size in bits of what isn't written yet up to `end`, if that is stored. The last block exists even if it is empty.
    fn stored_size(&self, end: usize, last: bool) -> u64 {
        let len = (end - self.written) as u64;
        let blocks = len.div_ceil(STORED_MAX as u64).max(last as u64);
        let to_whole_byte = (self.out.position() + 3).wrapping_neg() % 8;
        len * 8 + if blocks == 0 { 0 } else { 3 + to_whole_byte + 32 + (blocks - 1) * 40 }
    }

    /// Stores what isn't written yet up to `end`.
    pub(crate) fn store(&mut self, end: usize, last: bool) -> Result<(), NoSpace> {
        self.out.reserve(self.stored_size(end, last))?;
        let mut left = &self.input[self.written..end];
        self.written = end;
        while !left.is_empty() || last {
            let (now, rest) = left.split_at(left.len().min(STORED_MAX));
            let n = now.len() as u16;
            self.out.put((last && rest.is_empty()) as u64 | (BLOCK_STORED as u64) << 1, 3);
            self.out.put_bytes(&n.to_le_bytes());
            self.out.put_bytes(&(!n).to_le_bytes());
            self.out.put_bytes(now);
            left = rest;
            if rest.is_empty() {
                break;
            }
        }
        Ok(())
    }

    /// The size of the output in bytes
    pub(crate) fn finish(self) -> usize {
        self.out.finish()
    }
}
