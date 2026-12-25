//! Writes bits to a buffer, the lowest one first.
use super::NoSpace;
use crate::common::*;

pub(crate) struct BitWriter<'a> {
    out: &'a mut [u8],
    /// Whole bytes written
    at: usize,
    /// The bits after them, always fewer than 8
    bits: u64,
    count: u32,
}

impl<'a> BitWriter<'a> {
    pub(crate) fn new(out: &'a mut [u8]) -> BitWriter<'a> {
        BitWriter { out, at: 0, bits: 0, count: 0 }
    }

    /// How many bits there are so far
    pub(crate) fn position(&self) -> u64 {
        self.at as u64 * 8 + self.count as u64
    }

    /// Fails if there is no room for this many bits after those that are already there.
    pub(crate) fn reserve(&self, bits: u64) -> Result<(), NoSpace> {
        let end = (self.position() + bits).div_ceil(8);
        if end <= self.out.len() as u64 { Ok(()) } else { Err(NoSpace) }
    }

    /// Appends the lowest `count` bits (at most 56), for which there has to be room. The others have to be zeros.
    #[inline(always)]
    pub(crate) fn put(&mut self, bits: u64, count: u32) {
        debug_assert!(count <= 56 && bits >> count == 0);
        let all = self.bits | bits << self.count;
        let count = self.count + count;
        if likely(self.out.len() - self.at >= 8) {
            put(self.out, self.at, all.to_le_bytes());
        } else {
            self.put_at_end(all, count);
        }
        self.at += count as usize / 8;
        self.bits = all >> (count & !7);
        self.count = count % 8;
    }

    #[cold]
    #[inline(never)]
    fn put_at_end(&mut self, all: u64, count: u32) {
        let whole = count as usize / 8;
        self.out[self.at..][..whole].copy_from_slice(&all.to_le_bytes()[..whole]);
    }

    /// Goes on to the next whole byte and appends these.
    pub(crate) fn put_bytes(&mut self, bytes: &[u8]) {
        self.align();
        self.out[self.at..][..bytes.len()].copy_from_slice(bytes);
        self.at += bytes.len();
    }

    /// Fills the last byte with zeros.
    pub(crate) fn align(&mut self) {
        if self.count > 0 {
            self.out[self.at] = self.bits as u8;
            (self.at, self.bits, self.count) = (self.at + 1, 0, 0);
        }
    }

    /// Fills the last byte with zeros and returns the size of it all in bytes.
    pub(crate) fn finish(mut self) -> usize {
        self.align();
        self.at
    }
}
