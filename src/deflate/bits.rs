//! Writes bits to a buffer, the lowest one of each byte first.
use super::NoSpace;
use crate::common::no_unrolling;

pub(crate) struct BitWriter<'a> {
    out: &'a mut [u8],
    /// How many bits there are. The last byte is already in `out`, even if it isn't complete.
    size: u64,
    /// The last 64 of them, the latest one at the top
    last: u64,
}

/// What is known about an output, and what the next one has to know if the stream goes on there
#[derive(Clone, Copy, Default)]
pub(crate) struct Bits {
    /// How many there are
    pub(crate) size: u64,
    /// The last 64 of them, the latest one at the top
    last: u64,
}

impl Bits {
    /// How many bytes they take. If the last one isn't complete, the rest of it are zeros.
    pub(crate) fn bytes(self) -> usize {
        self.size.div_ceil(8) as usize
    }
}

/// A piece of the output that is as long as this can be written without checks, because all positions in it are
/// 16-bit numbers of bits, and up to 64 bytes are written at once.
pub(crate) type Window = [u8; 8192 + 64];

/// The end of the output during a batch: it begins in the ninth byte of the window.
pub(crate) struct Tail<'a> {
    window: &'a mut Window,
    /// Where the 8 bytes with the last bits start, in bits. Only the lowest 16 bits count.
    at: u64,
    last: u64,
    /// The number 7, but the compiler doesn't know that. Otherwise it wouldn't use the instruction for "and not".
    seven: u64,
}

impl<'a> Tail<'a> {
    /// How many bits can be appended at least to a new one
    pub(crate) const BITS: usize = (1 << 16) - 15;
    /// How many can be appended now
    pub(crate) fn room(&self) -> usize {
        !self.at as u16 as usize
    }
    /// How many can be appended at once: a byte of a word may already have 7 others.
    pub(crate) const MOST: u64 = 57;

    /// Appends the highest n bits of a word, where n is the lowest 6 bits of `bits` and at most 57. The lowest 6 bits
    /// of the word can be anything; those between have to be zeros, as well as bits 6 to 15 of `bits`.
    #[inline(always)]
    pub(crate) fn append(&mut self, word: u64, bits: u64) {
        self.last = self.last.wrapping_shr(bits as u32) | word & !63;
        self.at = self.at.wrapping_add(bits);
        let at = (self.at as u16 >> 3) as usize;
        *self.window[at..].first_chunk_mut().unwrap() = (self.last >> (!self.at & self.seven & 7)).to_le_bytes();
    }

    /// The same end of the output, for a loop that keeps it in registers. [`set`](Self::set) takes over its new state.
    #[inline(always)]
    pub(crate) fn copy(&mut self) -> Tail<'_> {
        Tail { window: self.window, ..*self }
    }
    #[inline(always)]
    pub(crate) fn set(&mut self, state: (u64, u64)) {
        (self.at, self.last) = state;
    }

    /// What the writer has to know
    #[inline(always)]
    pub(crate) fn state(&self) -> (u64, u64) {
        (self.at, self.last)
    }

    /// Appends the codewords of a few entries of the table, together if they fit in one word. `fit` says that they do.
    #[inline(always)]
    pub(crate) fn append_all<const N: usize>(&mut self, entries: [u64; N], fit: bool) {
        let (mut word, mut bits) = (entries[0], entries[0]);
        for &e in &entries[1..] {
            word = word.wrapping_shr(e as u32) | e;
            bits = bits.wrapping_add(e);
        }
        if fit || bits as u8 <= Tail::MOST as u8 {
            self.append(word, bits);
        } else {
            // Only the copy has to be in memory, and it isn't made in the usual case.
            let (state, copy) = (self.state(), entries);
            (self.at, self.last) = append_each(self.window, state, &copy);
        }
    }
}

/// Appends the codewords of some entries one after the other, and returns the new state.
#[cold]
#[inline(never)]
fn append_each(window: &mut Window, (at, last): (u64, u64), entries: &[u64]) -> (u64, u64) {
    let mut tail = Tail { window, at, last, seven: 7 };
    // The compiler knows that there are always 3, and would write this down as often.
    for &e in core::hint::black_box(entries) {
        tail.append(e, e);
    }
    tail.state()
}

impl<'a> BitWriter<'a> {
    #[cfg(test)]
    pub(crate) fn new(out: &'a mut [u8]) -> BitWriter<'a> {
        BitWriter::after(out, Bits::default())
    }

    /// Goes on behind the last output. If that ended with a byte that isn't complete, it is the first one here.
    pub(crate) fn after(out: &'a mut [u8], bits: Bits) -> BitWriter<'a> {
        BitWriter { out, size: bits.size % 8, last: bits.last }
    }

    /// How many bits there are so far
    pub(crate) fn position(&self) -> u64 {
        self.size
    }

    /// Fails if there is no room for this many bits after those that are already there.
    pub(crate) fn reserve(&self, bits: u64) -> Result<(), NoSpace> {
        let end = (self.size + bits).div_ceil(8);
        if end <= self.out.len() as u64 { Ok(()) } else { Err(NoSpace) }
    }

    /// Appends the lowest `count` bits (1 to 57), for which there has to be room. The others have to be zeros.
    #[inline(never)]
    pub(crate) fn put(&mut self, bits: u64, count: u32) {
        debug_assert!((1..=57).contains(&count) && bits >> count == 0);
        let from = self.size / 8;
        self.last = self.last >> (count & 63) | bits << (count.wrapping_neg() & 63);
        self.size += count as u64;
        // All bits from the first byte on that changes
        let mut now = self.last >> ((8 * from).wrapping_sub(self.size) & 63);
        for to in &mut self.out[from as usize..self.size.div_ceil(8) as usize] {
            no_unrolling();
            *to = now as u8;
            now >>= 8;
        }
    }

    /// The end of the output, where up to [`Tail::BITS`] bits can be appended, for which there has to be room. At the
    /// ends of the output the window has to be somewhere else: that is `spare`. Pass the result of [`Tail::state`] to
    /// [`advance`](BitWriter::advance) then.
    #[inline(never)]
    pub(crate) fn tail<'b>(&'b mut self, spare: &'b mut Window) -> Tail<'b> {
        let (at, last) = (self.size % 8 + 7, self.last);
        // What is in front of the window's first byte. That's right there already, if it is a part of the output.
        *spare.first_chunk_mut().unwrap() = (last << (self.size % 8)).to_le_bytes();
        Tail { window: self.window().unwrap_or(spare), at, last, seven: core::hint::black_box(7) }
    }

    /// The window that begins 8 bytes before the last incomplete byte
    #[inline(always)]
    fn window(&mut self) -> Option<&mut Window> {
        let start = (self.size / 8).checked_sub(8)?;
        self.out.get_mut(start as usize..)?.first_chunk_mut()
    }

    /// How many bits have been appended.
    pub(crate) fn appended(&self, (at, _): (u64, u64)) -> u64 {
        at as u16 as u64 - (self.size % 8 + 7)
    }

    /// Takes over what has been appended.
    #[inline(never)]
    pub(crate) fn advance(&mut self, (at, last): (u64, u64), spare: &Window) {
        if self.window().is_none() {
            let (from, bytes) = ((self.size / 8) as usize, at as u16 as usize / 8);
            self.out[from..from + bytes].copy_from_slice(&spare[8..][..bytes]);
        }
        self.size += self.appended((at, last));
        self.last = last;
    }

    /// Goes on to the next whole byte and appends these.
    #[inline(never)]
    pub(crate) fn put_bytes(&mut self, bytes: &[u8]) {
        let missing = self.size.wrapping_neg() as u32 % 8;
        if missing != 0 {
            self.put(0, missing);
        }
        let start = (self.size / 8) as usize;
        let end = start + bytes.len();
        self.out[start..end].copy_from_slice(bytes);
        self.size = end as u64 * 8;
        // Bits in complete bytes only matter if there are 8 of them.
        self.last = self.out[..end].last_chunk().map_or(0, |last| u64::from_le_bytes(*last));
    }

    pub(crate) fn bits(self) -> Bits {
        Bits { size: self.size, last: self.last }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::vec;
    use std::vec::Vec;

    /// Words of all sizes at all positions in a byte. The first of these batches begins where the output does, and the last
    /// one near its end. All others are far enough from both to be written right there.
    #[test]
    fn append() {
        let mut spare = [0xaa; size_of::<Window>()];
        let mut random = 1u64;
        let (batches, words, step) = if cfg!(miri) { (3, 50, 5) } else { (20, 100, 1) };
        for n in (0..=Tail::MOST).step_by(step) {
            for start in (0..8).step_by(step) {
                let room = size_of::<Window>() + (2 * batches - 3) * words * n as usize / 16;
                let (mut out, mut want) = (vec![0x55; room], Vec::new());
                let mut w = BitWriter::new(&mut out);
                let mut add = |bits: u64, n: u64| want.extend((0..n).map(|i| (bits >> i & 1) as u8));
                if start != 0 {
                    w.put(0x55 >> (8 - start), start);
                    add(0x55 >> (8 - start), start as u64);
                }
                for batch in 0..batches {
                    assert!(n < 2 || w.window().is_some() == (1..batches - 1).contains(&batch));
                    let mut tail = w.tail(&mut spare);
                    for _ in 0..words {
                        random = random.wrapping_mul(0x5851_f42d_4c95_7f2d).wrapping_add(1);
                        let word = random & !(!0 >> n);
                        tail.append(word | random >> 58, random << 16 | n);
                        add(word.rotate_left(n as u32), n);
                    }
                    let state = tail.state();
                    w.advance(state, &spare);
                }
                let size = w.position() as usize;
                assert_eq!(size, want.len());
                let got = |i: usize| if i < size { out[i / 8] >> (i % 8) & 1 } else { 0 };
                assert!(want.iter().enumerate().all(|(i, &b)| got(i) == b), "{n} bits after {start}");
            }
        }
    }
}
