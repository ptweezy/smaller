//! The compressed data as a stream of bits
use super::header::HEADER_MAX;
use crate::common::load64;

/// Up to so many of the input's last bytes are decoded from a copy with zeros behind it, so that nothing ever has to be read
/// byte by byte. Small inputs are copied as a whole right away.
pub(super) const TAIL_MAX: usize = 1024;
/// So many zeros that whoever stops at the end of `data` has used some of them
pub(super) const TAIL_PAD: usize = 32;

pub(super) struct Input<'a> {
    pub(super) data: &'a [u8],
    /// The next bit of `data`
    pub(super) pos: u64,
    /// The number of bits. `data` can have more, which are 0.
    pub(super) end: u64,
    /// Bytes of the original input in front of `data`
    pub(super) skipped: usize,
    /// Space for the last bytes, as long as they aren't there yet
    tail: Option<&'a mut [u8]>,
}

impl<'a> Input<'a> {
    /// `tail` is the space for the copy, with room for [`TAIL_PAD`] zeros. If the input is larger, that has to be at least
    /// [`HEADER_MAX`] + 8 bytes, because a header is only read from the input itself if it can't end behind it.
    pub(super) fn new(data: &'a [u8], tail: &'a mut [u8]) -> Input<'a> {
        let mut s = Input { data, pos: 0, end: data.len() as u64 * 8, skipped: 0, tail: Some(tail) };
        s.enter_tail();
        s
    }

    /// The bytes from the next bit's on
    pub(super) fn bytes_left(&self) -> usize {
        ((self.end >> 3) - (self.pos >> 3)) as usize
    }

    /// The bytes of the original input up to the next bit, which doesn't have to start a byte
    pub(super) fn used(&self) -> usize {
        self.skipped + self.pos.div_ceil(8) as usize
    }

    /// Makes sure that a header can be read from here.
    pub(super) fn prepare_header(&mut self) {
        if self.bytes_left() < HEADER_MAX + 8 {
            self.enter_tail();
        }
    }

    /// Whether there may be less than 16 bytes left to load
    pub(super) fn is_near_end(&self) -> bool {
        (self.pos >> 3) + 16 > self.data.len() as u64
    }

    /// The next 57 bits or more. This works as long as `pos` isn't past the end and `is_near_end` is false, and always in
    /// the copy.
    #[inline(always)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub(super) fn peek(&self) -> u64 {
        load64(self.data, (self.pos >> 3) as usize) >> (self.pos & 7)
    }

    /// Goes on in the copy if there are only a few bytes left. Returns false if there are more, or if it is there already.
    pub(super) fn enter_tail(&mut self) -> bool {
        let (at, left) = ((self.pos >> 3) as usize, self.bytes_left());
        let Some(tail) = self.tail.take_if(|tail| left + TAIL_PAD <= tail.len()) else { return false };
        tail[..left].copy_from_slice(&self.data[at..at + left]);
        tail[left..left + TAIL_PAD].fill(0);
        self.data = &tail[..left + TAIL_PAD];
        self.pos &= 7;
        self.end = left as u64 * 8;
        self.skipped += at;
        true
    }
}
