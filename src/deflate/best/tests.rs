//! Compares the search with a simple version of it.
use super::*;
use crate::deflate::tests::{Random, check, random_case};
use crate::deflate::{BEST, Compressor, Format, compress_bound};
use crate::mem::{Junk, spoil};
use std::vec;
use std::vec::Vec;

impl Best {
    /// Puts junk into all that an earlier stream may have changed. Some entries always stay 0: the empty block in front of the
    /// first one with its counts, the last block, which there never is, the first row of lengths, and what is behind the
    /// symbols of all counts.
    pub(crate) fn spoil(&mut self, junk: &mut Junk) {
        assert_eq!((self.blocks[0], self.blocks[PIECES - 1], self.lens.rows[0]), ([0; 4], [0; 4], [0; 17]));
        assert!(self.counts[0].iter().all(|&n| n == 0));
        assert!(self.counts.iter().all(|counts| counts[SYMBOLS..] == [0; 8]));
        spoil(self, junk);
        (self.blocks[0], self.blocks[PIECES - 1], self.lens.rows[0]) = ([0; 4], [0; 4], [0; 17]);
        self.counts[0].fill(0);
        self.counts.iter_mut().for_each(|counts| counts[SYMBOLS..].fill(0));
    }
}

fn cases() -> impl Iterator<Item = (u64, Vec<u8>)> {
    (1..=if cfg!(miri) { 2 } else { 60 }).map(|seed| (seed, random_case(seed).input)).filter(|c| !c.1.is_empty())
}

fn same(input: &[u8], at: usize, offset: usize) -> usize {
    (at..input.len().min(at + MAX_MATCH)).take_while(|&i| input[i] == input[i - offset]).count()
}

/// Every position gets the nearest match of every length.
#[test]
fn nearest_matches() {
    let mut best = Best::new().unwrap();
    for (seed, input) in cases() {
        best.trees.roots.fill(0);
        best.trees.position = WINDOW_SIZE as u32;
        let mut from = 0;
        while from < input.len() {
            let to = best.search(&input, from, REGION);
            for at in from..to {
                if !at.is_multiple_of(97) && at + 300 < input.len() {
                    continue;
                }
                let [start, end] = [0, 1].map(|i| best.way.first[at - from + i] as usize);
                let (mut wanted, mut longest) = (Vec::new(), 2);
                for offset in 1..=at.min(WINDOW_SIZE - 1) {
                    let len = same(&input, at, offset);
                    if len > longest {
                        wanted.push(trees::encode(len, offset));
                        longest = len;
                    }
                }
                assert_eq!(best.way.found[start..end], wanted, "seed {seed}, position {at} of {}", input.len());
            }
            from = to;
        }
    }
}

/// All that is found with look-ups are matches with the symbol that they should have, in a stream of several segments, too.
#[test]
fn matches_from_tables() {
    let Some(cpu) = Cpu::get() else { return };
    let mut best = Best::new().unwrap();
    for (seed, input) in cases() {
        best.rows.start();
        let (mut from, mut many) = (0, 0);
        while from < input.len() {
            let to = input.len().min(from + if seed % 3 == 0 { 5000 * seed as usize } else { middle::REGION });
            let Way { short, long, .. } = &mut best.way;
            best.rows.find(cpu, &input, [from, to], 0, Spread { short, long });
            for i in 0..to - from {
                let (at, long) = (from + i, best.way.long[i]);
                let (len, offset) = (long as usize >> 20, long as usize % WINDOW_SIZE + 1);
                assert!(
                    long == 0
                        || len > 18 && offset <= at && same(&input, at, offset) >= len && long == encode(len, offset),
                    "seed {seed}, {len} bytes, offset {offset} at {at} of {}",
                    input.len()
                );
                for (len, symbol) in (3..).zip(best.way.short[i]) {
                    if symbol < 30 && at + len <= to {
                        let is_long = long != 0 && long >> 15 & 31 == symbol as u32;
                        let found = best.rows.offset(&input, at, len, symbol as u32);
                        let right = found.is_some_and(|offset| {
                            offset_symbol(offset) == symbol as usize && same(&input, at, offset as usize + 1) >= len
                        });
                        assert!(is_long || right, "seed {seed}, {len} bytes at {at} of {}", input.len());
                        many += 1;
                    }
                }
            }
            from = to;
        }
        assert!(many > 0 || input.len() < 1000 || seed != 1);
    }
}

/// A megabyte with hardly any matches in which small bytes are more common: that's one block, with more literals than the
/// encoder can count at once.
#[test]
fn many_literals() {
    let (mut random, size) = (Random::new(5), if cfg!(miri) { 300 } else { 1 << 20 });
    let input: Vec<u8> = (0..size).map(|_| (random.below(256) * random.below(256) >> 8) as u8).collect();
    let mut out = vec![0; compress_bound(Format::Raw, size)];
    let n = Compressor::new(BEST).unwrap().compress(Format::Raw, &input, &mut out).unwrap();
    check(&out[..n], &input, "literals");
    assert!(cfg!(miri) || n < size / 16 * 15, "{n} bytes");
}
