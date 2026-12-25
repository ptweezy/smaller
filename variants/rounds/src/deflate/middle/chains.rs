//! The middle levels for CPUs without SIMD instructions that they could use
//!
//! For each position, this goes back through a chain of others with the same 4 bytes, and tries as many as the level says. A
//! match is only taken if the next position has none that is better.
use super::*;
use core::ops::Range;

const BITS: u32 = 15;
/// If a match has so many bytes, it's taken at once.
const ENOUGH: usize = 64;
/// More aren't compared, so that a piece can't get too long.
const MOST: usize = 1 << 20;

/// A match with so many bytes, where a byte is worth 4 bits and a larger offset costs more
#[derive(Clone, Copy)]
struct Match {
    score: i32,
    len: usize,
    offset: usize,
}

zeroable! {
    pub(crate) struct Chains {
        /// The last position with each hash value of 3 bytes, and with each one of 4 bytes, modulo 2^16
        last: [[u16; 1 << BITS]; 2],
        /// The one in front of each position that has the same hash value of 4 bytes
        before: [u16; WINDOW_SIZE],
        lists: Lists,
    }
}

impl Chains {
    pub(crate) fn new() -> Option<Box<Chains>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, tries: usize, stream: &mut Stream) -> Result<(), NoSpace> {
        let segment = stream.segment;
        let Segment { input, mut from, known, .. } = segment;
        if from == 0 {
            self.last.as_flattened_mut().fill(0);
            // Empty entries point to the first position, which may never get into the tables itself.
            self.before[0] = 0;
        }
        stream.price = 500; // The time for a block matters less here.
        self.lists.count = 0;
        let mut at = from;
        if known {
            self.remember_all(&segment, from..input.len());
            return Ok(());
        }
        loop {
            // 8 bytes are read from each position on.
            let done = at + 9 > input.len();
            if done {
                at = input.len();
            } else {
                let mut best = self.look_up(&segment, at, tries, MIN_MATCH);
                if best.score < 0 {
                    at += 1;
                } else {
                    while best.len < ENOUGH && at + 10 <= input.len() {
                        let next = self.look_up(&segment, at + 1, tries, best.len);
                        if next.score <= best.score + 2 {
                            break;
                        }
                        (best, at) = (next, at + 1);
                    }
                    self.lists.push(at - from, at + best.len - from, best.offset);
                    self.remember_all(&segment, at + 2..at + best.len);
                    at += best.len;
                }
            }
            // The last piece may only come once.
            if done || at >= from + PART && at < input.len() {
                stream.add(at, &self.lists.matches(from))?;
                (from, self.lists.count) = (at, 0);
            }
            if done {
                return Ok(());
            }
        }
    }

    #[inline(never)]
    fn remember_all(&mut self, segment: &Segment, range: Range<usize>) {
        for at in range.start..range.end.min(segment.input.len().saturating_sub(3)) {
            no_unrolling();
            self.remember(segment, at);
        }
    }

    /// Puts a position into the tables, and returns its first 4 bytes, and the last ones with the same 3 and with the same 4.
    #[inline(always)]
    fn remember(&mut self, segment: &Segment, at: usize) -> (u32, [u16; 2]) {
        let (position, bytes) = ((segment.base + at) as u16, load32(segment.input, at));
        let hash = |x: u32| (x.wrapping_mul(0x9e37_79b1) >> (32 - BITS)) as usize;
        let near = core::mem::replace(&mut self.last[0][hash(bytes << 8)], position);
        let next = core::mem::replace(&mut self.last[1][hash(bytes)], position);
        self.before[position as usize % WINDOW_SIZE] = next;
        (bytes, [near, next])
    }

    /// Remembers a position, and finds the longest match from there on that has at least `len` bytes. If there is none, or if it
    /// isn't worth it, the score is negative.
    #[inline(never)]
    fn look_up(&mut self, segment: &Segment, at: usize, tries: usize, len: usize) -> Match {
        let (mut bytes, [near, mut next]) = self.remember(segment, at);
        let Segment { input, base, .. } = *segment;
        let back = |to: u16| ((base + at) as u16).wrapping_sub(to) as usize;
        let (mut best, most) = (Match { score: -1, len: len - 1, offset: 1 }, WINDOW_SIZE.min(at));
        // A longer match has these 3 or 4 bytes, too, up to the first one behind the best so far. Few others do.
        let (mut from, mut mask) = (at, 0xff_ffff);
        if len > 3 {
            if at + len > input.len() {
                return best;
            }
            (from, mask) = (at + len - 4, u32::MAX);
            bytes = load32(input, from);
        }
        let (mut offset, mut last) = (back(near), 0);
        for _ in 0..=tries {
            // Whatever is there, it is only a match if the bytes are the same.
            if (1..=most).contains(&offset) && (load32(input, from - offset) ^ bytes) & mask == 0 {
                let len = same(input, at, offset);
                if len > best.len {
                    best = Match { score: 4 * len as i32 - offset.ilog2() as i32, len, offset };
                    // Others could only be a little better, and comparing them takes long.
                    if len >= MAX_MATCH || at + len >= input.len() {
                        break;
                    }
                    (from, mask) = (at + len - 3, u32::MAX);
                    bytes = load32(input, from);
                }
            }
            offset = back(next);
            // The chain ends where it doesn't go back any more.
            if offset <= last || offset > most {
                break;
            }
            last = offset;
            next = self.before[next as usize % WINDOW_SIZE];
        }
        best
    }
}

/// How many bytes are the same at a position and `offset` bytes in front of it. The last ones of the input may be left out.
#[inline(always)]
fn same(input: &[u8], at: usize, offset: usize) -> usize {
    let mut len = 0;
    while len < MOST && at + len + 8 <= input.len() {
        let differs = load64(input, at + len) ^ load64(input, at + len - offset);
        if differs != 0 {
            return len + differs.trailing_zeros() as usize / 8;
        }
        len += 8;
    }
    len
}
