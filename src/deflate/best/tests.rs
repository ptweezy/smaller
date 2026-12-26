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
            let to = best.search(&input, from);
            for at in from..to {
                if !at.is_multiple_of(97) && (cfg!(miri) || at + 300 < input.len()) {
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

/// One region that is as long as possible, and one with as many matches as there is room for. What the first one ends with comes
/// again at the start of the next one.
#[test]
fn regions() {
    if cfg!(miri) {
        return;
    }
    const COPIED: usize = 20_000;
    let mut random = Random::new(3);
    let mut some = |n: usize, symbols: usize| -> Vec<u8> { (0..n).map(|_| random.below(symbols) as u8).collect() };
    let mut input = some(REGION, 64);
    input.extend_from_within(REGION - COPIED..);
    input.extend(some(700_000, 2));
    let mut best = Best::new().unwrap();
    best.trees.position = WINDOW_SIZE as u32;
    assert_eq!(best.search(&input, 0), REGION);
    let end = best.search(&input, REGION);
    assert!(end < input.len() && best.way.first[end - REGION] as usize > way::FOUND - MAX_MATCH);
    let mut out = vec![0; compress_bound(Format::Raw, input.len())];
    let mut size = |input: &[u8]| {
        let n = Compressor::new(BEST).unwrap().compress(Format::Raw, input, &mut out).unwrap();
        check(&out[..n], input, "regions");
        n
    };
    let [all, first, others] = [&input[..], &input[..REGION], &input[REGION + COPIED..]].map(&mut size);
    assert!(all < first + others + COPIED / 50, "{all} bytes instead of {first} + {others}");
}
