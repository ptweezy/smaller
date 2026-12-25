//! What the fast match finders have around their passes. They get the input in batches, with a window around each, and add
//! their matches to a list. The rest happens here: windows at the end of the input, matches that go on behind their batch,
//! and blocks.
use super::NoSpace;
use super::block::{BLOCK_MAX, HISTORY, Matches, Segment, Stream};
use crate::common::*;

/// The part of the input that the passes see. Places in it have 16 bits, so accesses don't need a check.
pub(super) type Window = [u8; (1 << 16) + 192];
/// So many bytes of a window are in use at most: nothing that gets added to a place may make it too large for 16 bits.
/// Behind the end of the input, there are zeros.
pub(super) const REACH: usize = (1 << 16) - (2 << 10);
/// With so many zeros behind it, a segment never has to be copied.
pub(super) const PADDING: usize = size_of::<Window>() - REACH;
/// No batch starts earlier in the stream. So the passes can always compare this many bytes in front of a place.
pub(super) const FRONT: usize = HISTORY - WINDOW_SIZE;

/// The encoder gets the matches as soon as they are from so many bytes: that's one batch of 16 KB, or a few smaller ones.
pub(super) const PIECE: usize = 12 << 10;
/// Room for the matches of a piece
pub(super) const MATCHES: usize = 8 << 10;

/// Where a batch starts, and what is around it. All places are in the window.
pub(super) struct Batch<'a> {
    /// It has [`HISTORY`] bytes in front of the batch, or else all that there are.
    pub(super) window: &'a Window,
    /// The position of the window in the stream
    pub(super) base: usize,
    pub(super) from: usize,
    /// The end of the segment, or of the window. Matches end here at the latest.
    pub(super) limit: usize,
    /// What has to be added to a place to get a position in the piece
    pub(super) shift: u32,
}

zeroable! {
    /// The matches of a piece, with positions that count from its start. The first entry stands for what is in front of the
    /// piece, so that there always is a last match.
    pub(super) struct Found {
        /// How many there are, and so the number of the last one
        pub(super) count: usize,
        pub(super) start: [u32; MATCHES],
        pub(super) end: [u32; MATCHES],
        pub(super) offset: [u32; MATCHES],
    }
}
zeroable! {
    /// Memory for [`compress`]
    pub(super) struct Space {
        found: Found,
        /// The offset of a match that has ended where the last segment did, or 0
        cut: u32,
        /// A copy of the end of a segment that has nothing behind it, and how long it is. Everything behind it is 0.
        copy: Window,
        len: usize,
    }
}

/// Compresses a segment in batches.
///
/// `passes` goes through one batch of up to `size` bytes, 16 KB at most, and returns where it ends. It adds its matches to the
/// list, in order, and none may start before the last one ends that is there already. If the last one ends where the batch
/// does, or behind it, then it is continued here.
#[inline(never)]
pub(super) fn compress(
    stream: &mut Stream,
    space: &mut Space,
    size: usize,
    passes: &mut dyn FnMut(&Batch, &mut Found) -> usize,
) -> Result<(), NoSpace> {
    debug_assert!(size <= 1 << 14);
    stream.quick = true;
    let Segment { input, padded, from, base: input_base, .. } = stream.segment;
    let most = (size + FRONT) / 3 + 1; // matches per batch
    let Space { found, cut, copy, len } = space;
    let mut copied = usize::MAX; // where the part of the input in `copy` starts
    // The last window with zeros at its end that aren't a copy
    let last = padded.len().checked_sub(size_of::<Window>()).filter(|_| padded.len() - input.len() >= PADDING);
    let (mut at, mut piece) = (from, from);
    // The match that was cut goes on. The passes might not find it, because they don't know what is inside of long ones.
    (found.start[1], found.end[1], found.offset[1]) = (0, 0, *cut);
    found.count = (from > 0 && *cut != 0) as usize;
    loop {
        let (count, done) = (found.count, piece + found.end[found.count] as usize);
        if count > 0 && done >= at {
            // The next batch starts where this match ends.
            let end = input.len().min(piece + BLOCK_MAX);
            at = done + equal(&input[..end], done, found.offset[count] as usize);
            found.end[count] = (at - piece) as u32;
            if at - piece < MIN_MATCH {
                (at, found.count) = (from, 0);
            }
        }
        at = at.max(FRONT).min(input.len());
        if at == input.len() || at - piece >= PIECE || found.count + most + Matches::SLACK >= MATCHES {
            let Found { count, start, end, offset } = found;
            let matches =
                Matches { base: piece, count: *count, start: &start[1..], end: &end[1..], offset: &offset[1..] };
            let done = piece + end[*count] as usize;
            // The next match may start a bit in front of its batch.
            let to = if at == input.len() { at } else { done.max(at - FRONT) };
            prof!(encode, stream.add(to, &matches))?;
            if at == input.len() {
                *cut = if done == at { offset[*count] } else { 0 };
                return Ok(());
            }
            (*count, start[0], end[0], offset[0]) = (0, 0, 0, 0);
            piece = to;
        }
        let mut base = at.saturating_sub(HISTORY).min(last.unwrap_or(usize::MAX));
        let window = match padded[base..].first_chunk() {
            Some(window) => window,
            None => {
                if copied > base || at + size > copied + REACH {
                    copied = base;
                    let part = &input[base..input.len().min(base + copy.len())];
                    copy[..part.len()].copy_from_slice(part);
                    if let Some(old) = copy.get_mut(part.len()..*len) {
                        old.fill(0);
                    }
                    *len = part.len();
                }
                base = copied;
                &*copy
            }
        };
        let limit = REACH.min(input.len() - base);
        let shift = base.wrapping_sub(piece) as u32;
        at = base + passes(&Batch { window, base: input_base + base, from: at - base, limit, shift }, found);
    }
}

/// How many bytes from `at` on are the same as those that begin `offset` bytes earlier
#[inline(never)]
pub(super) fn equal(input: &[u8], at: usize, offset: usize) -> usize {
    let (a, b) = (&input[at..], &input[at - offset..]);
    let mut len = 0;
    for (a, b) in a.as_chunks::<16>().0.iter().zip(b.as_chunks().0) {
        let differs = u128::from_le_bytes(*a) ^ u128::from_le_bytes(*b);
        if differs != 0 {
            return len + differs.trailing_zeros() as usize / 8;
        }
        len += 16;
    }
    len + a[len..].iter().zip(&b[len..]).take_while(|(a, b)| a == b).count()
}
