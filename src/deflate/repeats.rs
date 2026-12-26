//! A match finder for data that consists of long matches, for all levels
//!
//! In logs, tables, XML and the like, most bytes are in matches of some hundred bytes. It would be a waste of time to look each
//! of them up. This finder only does it in the gaps between matches, and at the end of each one, where another one may go on
//! farther. So the time that it takes depends on the number of matches, and hardly on the number of bytes. [`Stream::add`]
//! decides where it takes over, and where it stops.
use super::NoSpace;
use super::batches::equal;
use super::block::{Matches, Segment, Stream};
use crate::common::*;
#[cfg(test)]
use crate::mem::{Junk, spoil};

/// The size of a piece. It gets larger if the last match goes on.
const PART: usize = 16 << 10;
/// More than the shortest matches that fit into a piece
const LIST: usize = 8 << 10;
const _: () = assert!(PART / MIN_MATCH + 1 + Matches::SLACK <= LIST);
const BITS: u32 = 13;
/// So many bytes of a position get looked up.
const LONG: usize = 16;

zeroable! {
    pub(super) struct Repeats {
        /// The last position with each hash value of 16 bytes, and with each one of 5 bytes, modulo 2^16
        last: [[u16; 1 << BITS]; 2],
        /// For each position, the one before with the same hash value of 16 bytes
        before: [u16; WINDOW_SIZE],
        /// The matches of a piece. While it is being made, some of them end behind the start of the next one.
        start: [u32; LIST],
        end: [u32; LIST],
        offset: [u32; LIST],
    }
}

#[cfg(test)]
impl Repeats {
    /// Puts junk into all that an earlier stream may have changed.
    pub(super) fn spoil(&mut self, junk: &mut Junk) {
        let first =
            |r: &mut Repeats| [&mut r.start, &mut r.end, &mut r.offset].map(|list| &mut list[0]).map(core::mem::take);
        assert_eq!(first(self), [0; 3]);
        spoil(self, junk);
        first(self);
    }
}

impl Repeats {
    /// Puts a position with these bytes into the tables, and returns how far away the last ones with the same hash values are.
    #[inline(always)]
    fn remember(&mut self, bytes: &[u8; LONG + 4], position: usize) -> [usize; 2] {
        let [first, second] = [0, 8].map(|i| load64(bytes, i));
        let sum = first.wrapping_mul(0x9e37_79b1_85eb_ca87);
        // The lower half of a product knows nothing of the higher bytes, so this is a hash value of 5 bytes.
        let hashes = [sum.wrapping_add(second.wrapping_mul(0xc2b2_ae3d_27d4_eb4f)) >> (64 - BITS), sum >> (40 - BITS)];
        let position = position as u16;
        let [long, short] = &mut self.last;
        let [long, short] = [(long, hashes[0]), (short, hashes[1])]
            .map(|(table, hash)| core::mem::replace(&mut table[hash as usize % (1 << BITS)], position));
        self.before[position as usize % WINDOW_SIZE] = long;
        [long, short].map(|last| position.wrapping_sub(last) as usize)
    }

    /// Goes on with the next piece of a stream. If the finder is `new`, it doesn't know yet what is in front of that. It looks at
    /// so many earlier places to replace a match.
    #[inline(never)]
    pub(super) fn compress(&mut self, new: bool, tries: u32, stream: &mut Stream) -> Result<(), NoSpace> {
        let Segment { input, base, .. } = stream.segment;
        // Where this one is at work, it stays for a bit longer than it would need to take over. The first piece is never given back:
        // the other finder could do that again.
        let least = stream.least * 3 / 4;
        (stream.price, stream.least) = (500, if new { 0 } else { least });
        // So many positions at the end of a match get looked up.
        let last = if tries < 8 { 4 } else { 16 };
        let step = (32 / tries.max(1)) as usize;
        // If the text has a period, such as records of the same size that are nearly the same, then this is it, and offsets are
        // multiples of it.
        let mut period = WINDOW_SIZE as u32;
        // Where the last match ends, and how many there are
        let mut from = stream.at();
        let (mut at, mut covered, mut count) = (from, from, 0);
        if new {
            self.last.as_flattened_mut().fill(0);
            self.before.fill(0);
            (at, covered) = (from.saturating_sub(WINDOW_SIZE), from + last);
        }
        loop {
            let own = input.get(at..).and_then(|rest| rest.first_chunk::<{ LONG + 4 }>());
            let Some(own) = own.filter(|_| at < covered.max(from + PART)) else {
                if at + LONG + 4 > input.len() {
                    at = input.len();
                }
                for i in 1..=count % LIST {
                    no_unrolling();
                    self.end[i - 1] = self.end[i - 1].min(self.start[i]);
                }
                let (start, end, offset) = (&self.start[1..], &self.end[1..], &self.offset[1..]);
                stream.add(at, &Matches { base: from, count, start, end, offset })?;
                if at == stream.segment.input.len() || !stream.long {
                    return Ok(());
                }
                stream.least = least;
                (from, covered, count) = (at, at, 0);
                continue;
            };
            let here = at;
            let [mut offset, short] = self.remember(own, base + here);
            if here + last < covered {
                // Only some positions inside of a match get into the tables.
                at = (covered - last).min(here + step);
                continue;
            }
            at += 1;
            // One that begins near the end of the last match has to cover that and go on farther. And if the last one repeats a few
            // bytes, a large offset would cost too much. Elsewhere, the first one that fits is good enough.
            let inside = here < covered;
            let (mut through, mut most, mut left) = (here, WINDOW_SIZE, 2);
            if inside {
                let i = count % LIST;
                (through, most) =
                    (from + self.start[i] as usize + MIN_MATCH - 1, most.min(1024 * self.offset[i] as usize));
                left = if (covered - here).is_multiple_of(4) { tries } else { 1 };
            } else if load64(own, 0) == load64(own, 1) {
                // In a run, one more literal and the offset 1 are better than an earlier run.
                (offset, left) = (1, 1);
            }
            // No piece gets much larger, so that a finder that is faster for endless repeats can take over.
            let limit = from + 4 * PART;
            let (mut found, mut end) = (0, if inside { covered } else { here });
            while left > 0 {
                if offset.wrapping_sub(1) < most.min(through) {
                    let to = through + equal(input, limit, through, offset);
                    if to >= end + MIN_MATCH {
                        (found, end) = (offset, to);
                        if !inside {
                            break;
                        }
                    }
                }
                let before = self.before[(base + here).wrapping_sub(offset) % WINDOW_SIZE];
                offset = if inside { ((base + here) as u16).wrapping_sub(before) as usize } else { short };
                left -= 1;
            }
            if found == 0 {
                continue;
            }
            let mut start = through;
            while start > from
                && let [Some(a), Some(b)] =
                    [0, found].map(|back| input.get(..start.wrapping_sub(back)).and_then(|text| text.last_chunk::<8>()))
            {
                let differs = u64::from_le_bytes(*a) ^ u64::from_le_bytes(*b);
                start -= differs.leading_zeros() as usize / 8;
                if differs != 0 {
                    break;
                }
            }
            let (mut start, end, found) = (start.saturating_sub(from) as u32, (end - from) as u32, found as u32);
            const LONGEST: u32 = MAX_MATCH as u32;
            while count > 0 {
                let [first, last] = [&self.start, &self.end].map(|list| list[count % LIST]);
                // One that is as long as possible stays. The end of a token is the best place to change the offset.
                if last - first == LONGEST {
                    start = start.max(last);
                    break;
                }
                // It isn't needed if this one covers it, or nearly, or if the one before goes on nearly up to this one.
                if first + 4 <= start && self.end[(count - 1) % LIST] + 3 < start {
                    break;
                }
                count -= 1;
            }
            debug_assert!(start + MIN_MATCH as u32 <= end && count + Matches::SLACK < LIST);
            // A match gets cut into tokens here. If the text has a period, but for single bytes that are different, that is the best
            // offset, as one that comes again and again has a short code. Only behind such a byte, the source has that one in it,
            // too, so the token there needs a larger one. A few tokens in a row without the period are the end of it.
            let mut smallest = if found.is_multiple_of(period.max(1)) { period } else { found };
            let mut failed = 0;
            while start + MIN_MATCH as u32 <= end {
                let (mut offset, to) = (smallest, end.min(start + LONGEST));
                while offset < found
                    && equal(input, from + to as usize, from + start as usize, offset as usize) < (to - start) as usize
                {
                    offset *= 2;
                }
                offset = offset.min(found);
                failed = failed << 1 | (offset == found) as u32;
                if failed % 8 == 7 {
                    (smallest, period) = (found, found);
                }
                count += 1;
                for (list, x) in [(&mut self.start, start), (&mut self.end, to), (&mut self.offset, offset)] {
                    list[count % LIST] = x;
                }
                start = to;
            }
            covered = from + start as usize;
        }
    }
}
