//! The compressed data as a stream of bits
use super::header::HEADER_MAX;
use crate::common::load64;

/// The last bytes of the input are decoded from a copy with zeros behind it, so that nothing ever has to be read byte by
/// byte.
const TAIL_MAX: usize = HEADER_MAX + 64;
/// Enough for a header that is cut off right at its start
const TAIL_PAD: usize = HEADER_MAX + 8;
pub(super) type Tail = [u8; TAIL_MAX + TAIL_PAD];

pub(super) struct Input<'a> {
    pub(super) data: &'a [u8],
    /// The next bit of `data`
    pub(super) pos: u64,
    /// The number of bits. `data` can have more, which are 0.
    pub(super) end: u64,
    /// Bytes of the original input in front of `data`
    pub(super) skipped: usize,
    /// Space for the last bytes, as long as they aren't there yet
    tail: Option<&'a mut Tail>,
}

impl<'a> Input<'a> {
    pub(super) fn new(data: &'a [u8], tail: &'a mut Tail) -> Input<'a> {
        Input { data, pos: 0, end: data.len() as u64 * 8, skipped: 0, tail: Some(tail) }
    }

    /// The bytes from the next bit's on
    pub(super) fn bytes_left(&self) -> usize {
        ((self.end >> 3) - (self.pos >> 3)) as usize
    }

    /// Whether [`peek`](Self::peek) works
    #[inline(always)]
    pub(super) fn can_peek(&self) -> bool {
        (self.pos >> 3) + 8 <= self.data.len() as u64
    }

    /// The next 57 bits or more
    #[inline(always)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub(super) fn peek(&self) -> u64 {
        load64(self.data, (self.pos >> 3) as usize) >> (self.pos & 7)
    }

    /// Goes on in the copy if there are only a few bytes left. Returns false if there are more, or if it is there already.
    #[cold]
    #[inline(never)]
    pub(super) fn enter_tail(&mut self) -> bool {
        let (at, left) = ((self.pos >> 3) as usize, self.bytes_left());
        if left > TAIL_MAX {
            return false;
        }
        let Some(tail) = self.tail.take() else { return false };
        tail[..left].copy_from_slice(&self.data[at..at + left]);
        tail[left..].fill(0);
        self.data = &tail[..left + TAIL_PAD];
        self.pos &= 7;
        self.end = left as u64 * 8;
        self.skipped += at;
        true
    }
}
