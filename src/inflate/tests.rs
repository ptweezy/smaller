//! Whole streams of all kinds, which the tests in `tests` make
#[path = "../../tests/util/data.rs"]
#[allow(dead_code)]
mod data;
#[path = "../../tests/util/random.rs"]
#[allow(dead_code)]
mod random;
#[path = "../../tests/util/reference.rs"]
#[allow(dead_code)]
mod reference;
#[path = "../../tests/util/rng.rs"]
#[allow(dead_code)]
mod rng;
#[path = "../../tests/util/stream.rs"]
#[allow(dead_code)]
mod stream;
mod harness {
    pub fn small() -> bool {
        cfg!(miri)
    }
}

use super::*;
use crate::deflate::tests::{Random, junk};
use crate::mem::{Junk, spoil, zeroed};
use rng::Rng;
use std::format;
use std::vec;

impl Engine {
    /// Gets all memory that there can be, and puts junk into what earlier streams may have changed.
    pub(super) fn spoil(&mut self, junk: &mut Junk) {
        let Engine { small, large, lanes, static_tables: _ } = self;
        let small = get(small).unwrap();
        spoil(small, junk);
        // These were made when they were needed for the first time.
        small.codes.constants = *zeroed().unwrap();
        small.codes.constants.make();
        let large = get(large).unwrap();
        spoil(large, junk);
        large.step_bits.spoil(junk);
        spoil(get(lanes).unwrap(), junk);
    }
}
impl Decompressor {
    fn spoil(&mut self, junk: &mut Junk) {
        let Decompressor { engine, buffer } = self;
        engine.spoil(junk);
        let size = TAIL + SMALL_OUTPUT.max(size_of::<replay::Window>());
        junk(grow(buffer.get_or_insert_default(), size).unwrap());
    }
}

/// What a decompressor has done before doesn't change what it does next, whether the stream is right or wrong. SEEDS=100000 is for
/// more of them than usual.
#[test]
fn old_memory() {
    let seeds = std::env::var("SEEDS").map_or(if cfg!(miri) { 4 } else { 3000 }, |s| s.parse().unwrap());
    let threads = if cfg!(miri) { 1 } else { 8 };
    std::thread::scope(|scope| {
        for first in 0..threads {
            scope.spawn(move || old_memory_for((first..seeds).step_by(threads as usize)));
        }
    });
}

fn old_memory_for(seeds: impl Iterator<Item = u64>) {
    let (mut old, mut old_pieces) = (Decompressor::new(), StreamDecompressor::new(Format::Raw));
    for seed in seeds {
        let mut r = Rng::new(seed);
        let most = if cfg!(miri) { 300 } else { 1 << r.range(5, 18) };
        let s = match r.below(5) {
            0 => {
                let mistake = r.pick(&random::MISTAKES);
                random::invalid(&mut r, mistake, most)
            }
            1 if !cfg!(miri) => random::large_block(&mut r, most),
            2 if !cfg!(miri) => random::uneven(&mut r, most),
            _ => random::valid(&mut r, most),
        };
        let (mut stream, mut room) = (s.bytes, s.out.len());
        match r.below(8) {
            0 if !stream.is_empty() => stream.truncate(r.below(stream.len())),
            1 if !stream.is_empty() => {
                let at = r.below(stream.len());
                stream[at] ^= 1 << r.below(8);
            }
            2 => room = r.below(room + 1),
            3 => room += r.skewed(1000),
            _ => {}
        }
        let mut new = Decompressor::new();
        if r.one_in(2) {
            new.buffer = Some(Default::default()); // Then this isn't its first stream.
        }
        let mut out = vec![0; room];
        let result = new.decompress(Format::Raw, &stream, &mut out);
        let mut again = vec![0; room];
        let mut random = Random::new(seed);
        let mut junk = junk(&mut random, &s.out);
        old.spoil(&mut junk);
        junk(&mut again);
        let what = format!("seed {seed}, {} bytes, room for {room}", stream.len());
        assert_eq!(old.decompress(Format::Raw, &stream, &mut again), result, "{what}");
        let written = result.map_or(0, |done| done.written);
        assert!(out[..written] == again[..written], "{what}: another output");

        // The same in pieces
        old_pieces.spoil(&mut junk);
        old_pieces.reset(Format::Raw);
        junk(&mut again);
        let (mut read, mut written, most) = (0, 0, 1 << r.below(17));
        let found = loop {
            let input = &stream[read..stream.len().min(read + r.below(most + 1))];
            let output = r.below(most + 1).min(room - written);
            match old_pieces.decompress(input, &mut again[written..][..output]) {
                Ok(p) => {
                    (read, written) = (read + p.read, written + p.written);
                    let is_over = match p.status {
                        Status::Done => true,
                        Status::NeedsInput => read == stream.len(),
                        Status::NeedsOutput => written == room,
                    };
                    if is_over {
                        break old_pieces.result().map(|()| Decompressed { read, written });
                    }
                }
                Err(e) => break Err(e),
            }
        };
        // If there is more than one thing wrong, the order can be another one.
        assert_eq!(found.is_ok(), result.is_ok(), "{what}, in pieces: {found:?} instead of {result:?}");
        if found.is_ok() {
            assert_eq!(found, result, "{what}, in pieces");
            assert!(out[..written] == again[..written], "{what}, in pieces: another output");
        }
    }
}
