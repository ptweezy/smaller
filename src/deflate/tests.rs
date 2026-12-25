//! Random inputs with random matches, cut into random blocks. `SEEDS=100000 cargo test deflate` runs more of them.
//!
//! Miri is about a thousand times slower, so it gets less work.
use super::block::{Matches, STORED_MAX, Scratch, Stream};
use super::*;
use crate::Decompressor;
use crate::cpu::limit_cpu_features;
use crate::mem::zeroed;
use std::format;

/// Runs `f` with all that the CPU can do, and as if it were the simplest one of its kind.
fn simd_and_plain(mut f: impl FnMut()) {
    for features in [!0, 0] {
        limit_cpu_features(features);
        f();
    }
    limit_cpu_features(!0);
}

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }
    fn below(&mut self, n: usize) -> usize {
        self.next() as usize % n
    }
    /// All magnitudes up to n are about as likely.
    fn size(&mut self, n: usize) -> usize {
        let bits = self.below(n.ilog2() as usize + 1) as u32;
        (self.below(2 << bits)).min(n)
    }
}

/// An input, and its matches with where each block ends
struct Case {
    input: Vec<u8>,
    best: bool,
    blocks: Vec<(usize, Vec<[usize; 3]>)>,
}

fn random_case(seed: u64) -> Case {
    let mut r = Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
    for _ in 0..4 {
        r.next();
    }
    let (mut input, mut blocks) = (Vec::new(), Vec::new());
    let size = r.size(200_000);
    let (longest_run, longest_match, block_size) = (r.size(3000) + 1, r.size(2000) + 3, r.size(150_000) + 1);
    let (alphabet, first, skew) = (r.size(255) + 1, r.below(256), r.below(4));
    let few_offsets = r.below(3) == 0;
    while input.len() < size {
        let (from, mut matches) = (input.len(), Vec::new());
        while input.len() < size && input.len() - from < block_size {
            for _ in 0..r.size(longest_run) {
                let mut b = r.below(alphabet);
                for _ in 0..skew {
                    b = b.min(r.below(alphabet));
                }
                input.push((first + b) as u8);
            }
            let at = input.len();
            if at > 0 {
                let len = (r.size(longest_match)).max(3);
                let offset = if few_offsets { 1 + r.below(2) } else { 1 + r.size(WINDOW_SIZE - 1) }.min(at);
                (0..len).for_each(|_| input.push(input[input.len() - offset]));
                matches.push([at, at + len, offset]);
            }
        }
        blocks.push((input.len(), matches));
    }
    Case { input, best: r.below(2) == 0, blocks }
}

impl Case {
    fn encode(&self, scratch: &mut Scratch, out: &mut [u8]) -> Result<usize, NoSpace> {
        let (mut stream, mut from) = (Stream::new(&self.input, out, scratch), 0usize);
        stream.best = self.best;
        for (end, matches) in &self.blocks {
            let base = from.saturating_sub(4096);
            let list = |f: fn(&[usize; 3], usize) -> usize| {
                let entries = matches.iter().map(|m| f(m, base) as u32);
                entries.chain([0x5555_5555; Matches::SLACK]).collect::<Vec<u32>>()
            };
            let (start, end_, offset) = (list(|m, base| m[0] - base), list(|m, base| m[1] - base), list(|m, _| m[2]));
            stream.block(*end, &Matches { base, count: matches.len(), start: &start, end: &end_, offset: &offset })?;
            from = *end;
        }
        Ok(stream.finish())
    }
}

fn check(packed: &[u8], content: &[u8], what: &str) {
    let mut out = vec![0; content.len()];
    let done = Decompressor::new().decompress(Format::Raw, packed, &mut out);
    let done = done.unwrap_or_else(|e| panic!("{what}: {e:?}"));
    assert_eq!((done.read, done.written), (packed.len(), content.len()), "{what}");
    assert!(out == content, "{what}: wrong output");
}

#[test]
fn random_matches() {
    let seeds = std::env::var("SEEDS").map_or(if cfg!(miri) { 3 } else { 300 }, |s| s.parse().unwrap());
    let mut scratch = zeroed::<Scratch>().unwrap();
    simd_and_plain(|| {
        for seed in 1..=seeds {
            let case = random_case(seed);
            if case.input.is_empty() {
                continue;
            }
            let bound = compress_bound(Format::Raw, case.input.len());
            let mut out = vec![0xa5; bound + 100];
            let size =
                case.encode(&mut scratch, &mut out[..bound]).unwrap_or_else(|_| panic!("seed {seed}: over the limit"));
            assert!(out[bound..].iter().all(|&b| b == 0xa5));
            check(&out[..size], &case.input, &format!("seed {seed}"));
            // The size doesn't depend on the room, and one byte less is an error.
            let mut tight = vec![0; size];
            assert_eq!(case.encode(&mut scratch, &mut tight), Ok(size), "seed {seed}");
            assert!(tight == out[..size], "seed {seed}");
            for less in [1, 2, 9, size / 2, size] {
                let less = case.encode(&mut scratch, &mut tight[..size.saturating_sub(less)]);
                assert_eq!(less, Err(NoSpace), "seed {seed}");
            }
        }
    });
}

/// The matches that take the most room in the list of tokens, with as many literals between them as fit in there, and
/// some more
#[test]
fn full_lists() {
    if cfg!(miri) {
        return;
    }
    let mut scratch = zeroed::<Scratch>().unwrap();
    for literals in [0, 1, 7, 8, 9, 31, 32, 33, 61, 62, 63, 64, 65, 200] {
        for len in [34, 35, 257, 258, 259, 260, 261, 515, 516, 517, 518, 519, 775, 1000] {
            let (mut input, mut matches) = (vec![7u8], Vec::new());
            for i in 0..1500 {
                (0..literals).for_each(|k| input.push((i * 7 + k * k) as u8));
                let (at, offset) = (input.len(), 1 + i % input.len().min(1000));
                (0..len).for_each(|_| input.push(input[input.len() - offset]));
                matches.push([at, at + len, offset]);
            }
            let case = Case { blocks: vec![(input.len(), matches)], input, best: false };
            let mut out = vec![0; compress_bound(Format::Raw, case.input.len())];
            simd_and_plain(|| {
                let size = case.encode(&mut scratch, &mut out).unwrap();
                check(&out[..size], &case.input, &format!("{literals} literals, matches of {len}"));
            });
        }
    }
}

/// Blocks of random bytes and blocks that are only a bit smaller when compressed
#[test]
fn never_larger_than_stored() {
    let (mut r, mut scratch) = (Random(77), zeroed::<Scratch>().unwrap());
    let sizes = [1, 2, 100, STORED_MAX - 1, STORED_MAX, STORED_MAX + 1, 200_000];
    for &size in &sizes[..if cfg!(miri) { 3 } else { 7 }] {
        for block in [1, 7, 100, 5000, 40_000, 65_535, 65_536, 200_000] {
            for range in [256, 250, 200] {
                let input: Vec<u8> =
                    (0..size).map(|i| r.below(if i / block % 2 == 0 { 256 } else { range }) as u8).collect();
                let mut out = vec![0; compress_bound(Format::Raw, size)];
                let mut stream = Stream::new(&input, &mut out, &mut scratch);
                for end in (block..size).step_by(block).chain([size]) {
                    stream.block(end, &Matches::NONE).unwrap();
                }
                let n = stream.finish();
                check(&out[..n], &input, &format!("size {size}, blocks of {block}, {range} values"));
            }
        }
    }
}

#[test]
fn all_small_sizes() {
    let mut r = Random(5);
    let noise: Vec<u8> = (0..300).map(|_| r.next() as u8).collect();
    let words =
        b"the quick brown fox jumps over the lazy dog and the other quick fox jumps over the brown dog; ".repeat(4);
    let mut out = [0; 400];
    for data in [&noise[..], &words[..300], &[0; 300], &b"abc".repeat(100)] {
        for len in (0..=300).step_by(if cfg!(miri) { 100 } else { 1 }) {
            for level in MIN_LEVEL..=MAX_LEVEL {
                let mut c = Compressor::new(level).unwrap();
                for format in [Format::Raw, Format::Zlib, Format::Gzip] {
                    let packed = c.compress_to_vec(format, &data[..len]);
                    assert!(!packed.is_empty() && packed.len() <= compress_bound(format, len));
                    let done = Decompressor::new().decompress(format, &packed, &mut out[..len]).unwrap();
                    assert_eq!((done.read, done.written, &out[..len]), (packed.len(), len, &data[..len]));
                    for room in 0..packed.len() {
                        assert_eq!(c.compress(format, &data[..len], &mut out[..room]), Err(NoSpace));
                    }
                }
            }
        }
    }
}
