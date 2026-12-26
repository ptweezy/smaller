//! The compressed data as a stream of bits
use super::DecompressError::{self, Truncated};
use core::mem::take;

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
    /// Space for the last bytes, and the byte from which on they are decoded from there
    tail: &'a mut [u8],
    tail_from: u64,
    /// This is a piece, and another one may follow. Then nobody goes past the end: whatever isn't there as a whole has to wait.
    pub(super) more: bool,
    /// How far [`load_behind`](Self::load_behind) goes: to the end of a piece, but nowhere if there is no other one
    goes_to: u64,
    /// As long as everything is in the first so many bytes of `data`, nobody has to ask for the end.
    pub(super) near: usize,
    /// The last place that wasn't past the end, in the output and in `data`
    pub(super) before: (usize, u64),
    /// A piece can end after the first of two symbols that are in the same entry of a table, or the second one can be wrong. The first
    /// one is a literal. It is in the output already, but the next piece has to start with both of them.
    pub(super) half: bool,
}
/// `next` is the byte of the input behind those that are in a buffer, of which `left` bits are left.
#[inline(always)]
pub(super) fn position(next: usize, left: u32) -> u64 {
    8 * next as u64 - (left & 63) as u64
}

impl<'a> Input<'a> {
    /// `tail` is the space for the copy. [`TAIL_MAX`] has to be more than the most bytes that a header can have, 320, because one that
    /// could end behind the input is only read from the copy.
    pub(super) fn new(mut data: &'a [u8], tail: &'a mut [u8; TAIL_MAX + TAIL_PAD]) -> Input<'a> {
        let end = data.len() as u64 * 8;
        let mut tail_from = data.len().wrapping_sub(TAIL_MAX) as u64;
        let mut tail = &mut tail[..];
        if data.len() <= TAIL_MAX {
            let copy = &mut take(&mut tail)[..data.len() + TAIL_PAD];
            copy[..data.len()].copy_from_slice(data);
            copy[data.len()..].fill(0);
            (data, tail_from) = (copy, u64::MAX);
        }
        Input {
            data,
            pos: 0,
            end,
            skipped: 0,
            tail,
            tail_from,
            more: false,
            goes_to: 0,
            near: data.len(),
            before: (0, 0),
            half: false,
        }
    }

    /// A piece from bit `pos` on, which has [`TAIL_PAD`] zeros behind it
    pub(super) fn piece(data: &'a [u8], pos: u64) -> Input<'a> {
        let len = data.len() - TAIL_PAD;
        let end = len as u64 * 8;
        Input {
            data,
            pos,
            end,
            skipped: 0,
            tail: &mut [],
            tail_from: u64::MAX,
            more: true,
            goes_to: end,
            // The loops load 8 bytes at a time, and then only use bits from 7 of them.
            near: (len + 1).max(8),
            before: (0, 0),
            half: false,
        }
    }

    /// The 8 bytes at `next`, if they aren't all in front of the end, for a loop that has decoded up to `at` in the output. At the
    /// end of a piece, it goes on with the zeros behind it, until it is past the end. It then has to go back to `before`.
    ///
    /// On 64-bit ARM, the loop has registers left for this. On x86-64, small streams would take 2% more time without the call.
    #[cfg_attr(target_arch = "aarch64", inline(always))]
    #[cfg_attr(not(target_arch = "aarch64"), cold, inline(never))]
    pub(super) fn load_behind(&mut self, at: usize, next: usize, left: u32) -> Option<u64> {
        let pos = position(next, left);
        if pos > self.goes_to {
            return None;
        }
        self.before = (at, pos);
        self.load(next)
    }
    #[inline(always)]
    fn load(&self, next: usize) -> Option<u64> {
        self.data.get(next..)?.first_chunk().map(|bytes| u64::from_le_bytes(*bytes))
    }

    /// The bytes from the next bit's on
    pub(super) fn bytes_left(&self) -> usize {
        ((self.end >> 3) - (self.pos >> 3)) as usize
    }

    /// The next bit of the original input
    pub(super) fn position(&self) -> u64 {
        self.skipped as u64 * 8 + self.pos
    }

    /// The bytes of the original input up to the next bit, which doesn't have to start a byte
    pub(super) fn used(&self) -> usize {
        self.skipped + self.pos.div_ceil(8) as usize
    }

    /// The whole bytes from the next bit on
    #[inline(never)]
    pub(super) fn bytes(&self) -> &'a [u8] {
        self.data.get(self.pos.div_ceil(8) as usize..(self.end >> 3) as usize).unwrap_or_default()
    }

    /// Takes the next `N` of them.
    pub(super) fn take<const N: usize>(&mut self) -> Result<[u8; N], DecompressError> {
        let bytes = self.bytes().first_chunk().ok_or(Truncated)?;
        self.pos = self.pos.next_multiple_of(8) + 8 * N as u64;
        Ok(*bytes)
    }

    /// The next 57 bits or more. If there are only a few bytes left, this goes on in the copy of them.
    #[inline(never)]
    #[cfg_attr(debug_assertions, track_caller)]
    pub(super) fn peek(&mut self) -> u64 {
        if self.pos >> 3 >= self.tail_from {
            self.enter_tail();
        }
        self.load((self.pos >> 3) as usize).unwrap_or_default() >> (self.pos & 7)
    }

    #[cold]
    #[inline(never)]
    fn enter_tail(&mut self) {
        let at = (self.pos >> 3) as usize;
        let rest = &self.data[at..];
        let all = &mut take(&mut self.tail)[..rest.len() + TAIL_PAD];
        let (copy, zeros) = all.split_at_mut(rest.len());
        copy.copy_from_slice(rest);
        zeros.fill(0);
        (self.pos, self.end) = (self.pos & 7, 8 * rest.len() as u64);
        self.skipped += at;
        self.near = all.len();
        self.data = all;
        self.tail_from = u64::MAX;
    }
}
