//! Each stage against simple code for the same, for all kinds of CPUs
use super::super::ALONE;
use super::super::bits::{BitWriter, Bits};
use super::super::block::Memory;
use super::super::table::CONSTANTS;
use super::super::tests::Random;
use super::find::*;
use super::simd::*;
use super::*;
use crate::{Compressor, Decompressor, Flush, Format, MAX_LEVEL, StreamCompressor};
use std::format;
use std::vec;
use std::vec::Vec;

/// The middle levels. In Miri, one of them has to be enough.
fn levels() -> core::ops::RangeInclusive<u32> {
    ALONE + 4..=if cfg!(miri) { ALONE + 4 } else { ALONE + MAX_LEVEL }
}

/// Runs `f` with what this CPU can do, and with loops.
pub(super) fn for_all_cpus(mut f: impl FnMut(Cpu)) {
    Cpu::get().into_iter().chain([Cpu::Loops]).for_each(&mut f);
}

/// Bytes with many matches of all lengths, and some far apart
pub(super) fn some_input(r: &mut Random, len: usize) -> Vec<u8> {
    let mut v: Vec<u8> = Vec::new();
    let kinds = 1 + r.below(200);
    while v.len() < len {
        let most = if r.below(20) == 0 { 5000 } else { 40 };
        let n = 1 + r.size(most);
        if v.is_empty() || r.below(3) == 0 {
            v.extend((0..n.min(30)).map(|_| r.below(kinds) as u8));
        } else {
            let offset = 1 + r.size(v.len().min(40_000)).min(v.len() - 1);
            (0..n).for_each(|_| v.push(v[v.len() - offset]));
        }
    }
    v.truncate(len);
    v
}

pub(super) fn lens(r: &mut Random) -> usize {
    match r.below(4) {
        0 => 1 + r.below(300),
        1 => 1 + r.below(9000),
        2 => 1 + r.below(70_000),
        _ => 60_000 + r.below(100_000),
    }
}

/// Whatever the last block was like
pub(super) fn some_prices(r: &mut Random) -> Box<Prices> {
    let (most, average) = (1 + r.below(15), r.below(10));
    let mut len = |_| r.below(most + 1) as u8;
    let (litlen, offset) = (core::array::from_fn(&mut len), core::array::from_fn(&mut len));
    let mut prices = zeroed::<Prices>().unwrap();
    prices.set(&Lengths { litlen, offset }, average as i32, r.below(2) == 0);
    prices
}

/// Cuts an input into segments and those into chunks, whose sizes the function returns.
pub(super) fn for_all_chunks(seed: u64, input: &[u8], mut f: impl FnMut(&Segment, usize) -> usize) {
    let mut r = Random::new(seed);
    let (mut from, mut end) = (find::FRONT, find::FRONT);
    while from < input.len() {
        if from == end {
            end = if r.below(3) == 0 { from + 1 + r.below(input.len() - from) } else { input.len() };
        }
        from += f(&Segment::whole(&input[..end]), from);
    }
}

fn some_effort(r: &mut Random) -> &'static Effort {
    &LEVELS[r.below(LEVELS.len())]
}

/// Parts of the input that are the same as those before them for long, which aren't searched
#[test]
fn long_repeats() {
    let sizes = if cfg!(miri) { 1 } else { 60 };
    let mut c: Vec<Compressor> = levels().map(|level| Compressor::new(level).unwrap()).collect();
    for seed in 0..sizes {
        let mut r = Random::new(seed);
        let mut input = some_input(&mut r, 1 + seed as usize * 100);
        for _ in 0..if cfg!(miri) { 1 } else { 1 + r.below(6) } {
            let offset = 1 + r.size(40_000).min(input.len() - 1);
            let size = if cfg!(miri) { 9000 } else { 500 + r.size(150_000) };
            (0..size).for_each(|_| input.push(input[input.len() - offset]));
            let n = r.size(3000);
            input.extend(some_input(&mut r, n));
        }
        for c in &mut c {
            let packed = c.compress_to_vec(Format::Raw, &input);
            let mut out = vec![0; input.len()];
            Decompressor::new().decompress(Format::Raw, &packed, &mut out).unwrap();
            assert!(out == input, "seed {seed}");
        }
    }
    if !cfg!(miri) {
        let packed = c[0].compress_to_vec(Format::Raw, &vec![0; 1 << 20]).len();
        assert!(packed < 1200, "{packed}");
    }
}

/// The chains, also for streams in segments of any size. What they have done before doesn't change the output.
#[test]
fn chains_find_matches() {
    let new = || (chains::Chains::new().unwrap(), Memory::default());
    let mut used = new();
    for seed in 0..if cfg!(miri) { 3 } else { 300 } {
        let mut r = Random::new(seed);
        let len = if cfg!(miri) { r.below(900) } else { lens(&mut r) - 1 };
        let input = some_input(&mut r, len);
        let [packed, again] = [&mut used, &mut new()].map(|(chains, scratch)| {
            let mut r = Random::new(seed);
            let mut out = vec![0; len + len / 100 + 200];
            let (mut bits, mut from, mut bytes) = (Bits::default(), 0, 0);
            loop {
                let end = if r.below(3) == 0 { len } else { from + r.size(len - from) };
                let segment = Segment { from, last: end == len, ..Segment::whole(&input[..end]) };
                let mut writer = BitWriter::after(&mut out[bytes..], bits);
                let mut stream = Stream::go_on(segment, CONSTANTS.wait(), &mut writer, scratch).unwrap();
                chains.compress(1 << r.below(7), &mut stream).unwrap();
                bits = stream.out.bits();
                bytes += bits.size as usize / 8;
                if end == len {
                    out.truncate(bytes + (bits.size % 8 != 0) as usize);
                    return out;
                }
                from = end;
            }
        });
        assert!(packed == again, "{seed}");
        let mut back = vec![0; len];
        let done = Decompressor::new().decompress(Format::Raw, &packed, &mut back).unwrap();
        assert_eq!((done.read, done.written), (packed.len(), len), "{seed}");
        assert!(back == input, "{seed}");
    }
}

/// If the last match ends where the input does, nothing may come after it.
#[test]
fn chains_end_with_a_match() {
    let (mut chains, mut scratch) = (chains::Chains::new().unwrap(), Memory::default());
    for len in PART + 10..PART + if cfg!(miri) { 11 } else { 30 } {
        let (input, mut out) = (vec![7; len], vec![0; 1000]);
        let mut writer = BitWriter::new(&mut out);
        chains.compress(1, &mut Stream::new(&input, &mut writer, &mut scratch)).unwrap();
        let size = writer.bits().bytes();
        let mut back = vec![0; len];
        let done = Decompressor::new().decompress(Format::Raw, &out[..size], &mut back).unwrap();
        assert_eq!((done.read, done.written), (size, len));
        assert!(back == input);
    }
}

/// Streams with flushes at any place, by a compressor that was used before and by a new one. What comes after a full flush can
/// be read without anything in front of it.
#[test]
fn streams_in_pieces() {
    for level in levels() {
        let mut used = StreamCompressor::new(level, Format::Raw).unwrap();
        for seed in 0..if cfg!(miri) { 1 } else { 100 } {
            let mut r = Random::new(seed * 10 + level as u64);
            let len = if cfg!(miri) { 700 } else { [900, 9000, 90_000, 300_000][r.below(4)] };
            // Long matches are what is special here.
            let mut input = some_input(&mut r, len / 10 + 1);
            while input.len() < len {
                let offset = 1 + r.size(input.len().min(40_000)).min(input.len() - 1);
                (0..300 + r.below(1000)).for_each(|_| input.push(input[input.len() - offset]));
                input.push(r.next() as u8);
            }
            input.truncate(len);
            let most = 1 + r.size(len);
            let mut pieces = vec![];
            let mut end = 0;
            while end < len && pieces.len() < if cfg!(miri) { 3 } else { 100 } {
                end = len.min(end + r.size(most));
                pieces.push((end, [Flush::None, Flush::Sync, Flush::Full][r.below(3)]));
            }
            pieces.push((len, Flush::Finish));
            let mut alone = vec![(0, 0)];
            let mut pack = |c: &mut StreamCompressor| {
                c.reset(Format::Raw);
                let (mut out, mut from) = (vec![], 0);
                for &(end, flush) in &pieces {
                    let mut piece = &input[from..end];
                    while let Some(chunk) = c.next_chunk(&mut piece, flush).unwrap() {
                        out.extend_from_slice(chunk);
                    }
                    if flush == Flush::Full {
                        alone.push((end, out.len()));
                    }
                    from = end;
                }
                out
            };
            let packed = pack(&mut used);
            assert!(packed == pack(&mut StreamCompressor::new(level, Format::Raw).unwrap()), "level {level}, {seed}");
            for (at, packed_at) in alone {
                let mut back = vec![0; len - at];
                let done = Decompressor::new().decompress(Format::Raw, &packed[packed_at..], &mut back);
                let done = done.unwrap_or_else(|e| panic!("level {level}, {seed} from {at}: {e:?}"));
                assert_eq!((done.read, done.written), (packed.len() - packed_at, len - at), "level {level}, {seed}");
                assert!(back == input[at..], "level {level}, {seed} from {at}");
            }
        }
    }
}

/// Long matches that end close to the end of a chunk, or of a segment in it
#[test]
fn matches_end_at_chunks() {
    let mut r = Random::new(5);
    let noise: Vec<u8> = (0..20_000).map(|_| r.next() as u8).collect();
    for level in levels() {
        let mut c = Compressor::new(level).unwrap();
        // The first chunk begins behind the first bytes of the stream.
        for end in [find::FRONT + CHUNK - ROWS, find::FRONT + CHUNK] {
            for to in (end - 20..end + 5).step_by(if cfg!(miri) { 19 } else { 1 }) {
                let mut input = noise[..4000].to_vec();
                (4000..to).for_each(|i| input.push(input[i - 4000]));
                input.push(!input[to - 4000]);
                input.extend(&noise[to..][..if cfg!(miri) { 300 } else { 10_000 }]);
                let packed = c.compress_to_vec(Format::Raw, &input);
                let mut back = vec![0; input.len()];
                let done = Decompressor::new().decompress(Format::Raw, &packed, &mut back).unwrap();
                assert_eq!((done.read, done.written), (packed.len(), input.len()), "level {level}, up to {to}");
                assert!(back == input, "level {level}, up to {to}");
            }
        }
    }
}

/// The last chunk in front of the window's end may have any size.
#[test]
fn chunks_fit_into_the_window() {
    let (mut found, mut tables) = (zeroed::<Found>().unwrap(), zeroed::<[Table; 4]>().unwrap());
    let input = vec![7; WINDOW + CHUNK];
    found.start(&mut *tables, &LEVELS[1][2], input.len());
    for_all_cpus(|cpu| {
        for rest in (1..=2 * PIECE).step_by(if cfg!(miri) { 255 } else { 1 }) {
            let chunk = found.chunk(cpu, &mut tables, &LEVELS[1][2], &Segment::whole(&input), WINDOW - rest, 0);
            assert_eq!(chunk.size, rest);
        }
    });
}

/// What the finder says about each position is true.
#[test]
fn candidates_are_matches() {
    let (mut found, mut tables) = (zeroed::<Found>().unwrap(), zeroed::<[Table; 4]>().unwrap());
    let rounds = if cfg!(miri) { 2 } else { 60 };
    for seed in 0..rounds {
        let mut r = Random::new(seed);
        let len = if cfg!(miri) { 900 } else { lens(&mut r) };
        let (input, effort) = (some_input(&mut r, len), some_effort(&mut r));
        for_all_cpus(|cpu| {
            for_all_chunks(seed, &input, |segment, from| {
                if from == find::FRONT {
                    found.start(&mut *tables, &effort[2], len);
                }
                let (input, chunk) =
                    (segment.input, found.chunk(cpu, &mut tables, &effort[from % 3], segment, from, 0));
                for i in 0..chunk.end() {
                    let at = chunk.from + i;
                    let (offset, bytes, front) = (found.offset[i], found.len[i], found.front[i]);
                    // What is behind the end is cut off later.
                    let same = |k: isize| {
                        let k = at as isize + k;
                        let copy = k - offset as isize - 1;
                        k as usize >= input.len() || copy >= 0 && input[k as usize] == input[copy as usize]
                    };
                    let place = format!("{at} of {len}, offset {offset} + 1, {seed}");
                    assert!((0..bytes as isize).all(same), "{place}, length {bytes}");
                    let wrong = (0..8).find(|&k| front >> k & 1 != 0 && !same(k as isize - 8));
                    assert!(wrong.is_none(), "{place}, front {front:08b}");
                    assert!(front == 0 || bytes >= 3);
                }
                chunk.size
            });
        });
    }
}

/// Every step that the path takes, from any position, is a match.
#[test]
fn steps_are_matches() {
    let mut middle = Middle::new().unwrap();
    let rounds = if cfg!(miri) { 1 } else { 40 };
    for seed in 0..rounds {
        let mut r = Random::new(seed);
        let len = if cfg!(miri) { 900 } else { lens(&mut r) };
        let (input, effort) = (some_input(&mut r, len), some_effort(&mut r));
        for_all_cpus(|cpu| {
            let mut r = Random::new(seed);
            for_all_chunks(seed, &input, |segment, from| {
                let Middle { found, tables, longs, priced, path, .. } = &mut *middle;
                if from == find::FRONT {
                    found.start(tables, &effort[2], len);
                }
                let (input, chunk) = (segment.input, &found.chunk(cpu, tables, &effort[from % 3], segment, from, 0));
                long::find(cpu, longs, found, chunk, input.len() - from);
                let prices = some_prices(&mut r);
                price::literals(cpu, &mut priced.literal, found, &prices, chunk);
                price::matches(cpu, priced, found, &prices, chunk);
                path::find(cpu, path, found, longs, priced, &prices);
                for i in 0..chunk.size {
                    let (end, offset) = path.step(found, longs, i);
                    let place = format!("{from} + {i} to {end}, offset {offset} + 1, of {len}, {seed}");
                    assert!(end == i + 1 || end >= i + 3, "{place}");
                    let end = end.min(input.len() - from);
                    assert!(end == i + 1 || found.is_match(chunk.position, i, end, offset), "{place}");
                }
                chunk.size
            });
        });
    }
}

/// An operation with two registers
type Two<S> = fn(S, <S as Simd>::V, <S as Simd>::V) -> <S as Simd>::V;

/// All that a CPU can do gives the same as loops. Results come in the usual order, whatever a register holds.
fn operations<S: Simd>(cpu: S, r: &mut Random) -> Vec<u8> {
    let mut out = vec![];
    let mut list = |kind: usize| -> [u8; CHUNK + MORE + 64] {
        core::array::from_fn(|i| match kind {
            0 => r.next() as u8,
            1 => r.below(4) as u8 * 85,
            2 => (r.below(2) as u8).wrapping_neg(),
            _ => (i * 7) as u8 % 32,
        })
    };
    let (a, b, mask, small) = (list(0), list(1), list(2), list(3));
    let mut to = [0; CHUNK + MORE + 64];
    let functions: [Two<S>; 14] = [
        |cpu, a, _| cpu.look_up_16(cpu.table(b"What's in a name"), cpu.and(a, cpu.all(15))),
        |cpu, a, b| cpu.and(a, b),
        |cpu, a, b| cpu.or(a, b),
        |cpu, a, b| cpu.without(a, b),
        |cpu, a, b| cpu.max(a, b),
        |cpu, a, b| cpu.add(a, b),
        |cpu, a, b| cpu.sub(a, b),
        |cpu, a, b| cpu.plus(a, b),
        |cpu, a, b| cpu.minus(a, b),
        |cpu, a, b| cpu.above(a, b),
        |cpu, a, b| cpu.equal(a, b),
        |cpu, a, _| cpu.negative(a),
        |cpu, a, _| cpu.low_ones(a),
        |cpu, a, _| cpu.times_32(cpu.and(a, cpu.all(7))),
    ];
    for f in functions {
        for at in (0..256).step_by(S::N) {
            cpu.store(&mut to, at, f(cpu, cpu.load(&a, at), cpu.load(&b, at)));
        }
        out.extend(&to[..256]);
    }
    let table = core::array::from_fn(|i| (i * 5 + 3) as u8 % 128);
    for at in (0..256).step_by(S::N) {
        cpu.store(&mut to, at, cpu.choose(cpu.load(&mask, at), cpu.load(&a, at), cpu.load(&b, at)));
        cpu.store(&mut to, at + 256, cpu.look_up_32(&table, cpu.load(&small, at)));
    }
    for at in (0..256).step_by(64) {
        let masks = core::array::from_fn(|i| cpu.load(&mask, at + i * S::N % 64));
        out.extend(cpu.bits(masks).to_le_bytes());
    }
    out.extend(&to[..512]);
    // Numbers of 16 bits
    let numbers: [u16; CHUNK + MORE + 64] = core::array::from_fn(|i| a[i] as u16 | (b[(i + 9) % CHUNK] as u16) << 8);
    let others: [u16; CHUNK + MORE + 64] = core::array::from_fn(|i| if i % 3 == 0 { numbers[i] } else { !numbers[i] });
    let mut to_16 = [0; CHUNK + MORE + 64];
    let functions: [Two<S>; 6] = [
        |cpu, a, b| cpu.times_16(a, b),
        |cpu, a, _| cpu.shifted_16(a, 5),
        |cpu, a, b| cpu.add_16(a, b),
        |cpu, a, b| cpu.sub_16(a, b),
        |cpu, a, b| cpu.equal_16(a, b),
        |cpu, a, b| cpu.if_small_16(a, b),
    ];
    for f in functions {
        for at in (0..256).step_by(S::N) {
            let ([a, b], [c, d]) = (cpu.load_16(&numbers, at + 1), cpu.load_16(&others, at + 1));
            cpu.store_16(&mut to_16, at, [f(cpu, a, c), f(cpu, b, d)]);
        }
        out.extend(to_16[..256].iter().flat_map(|x| x.to_le_bytes()));
    }
    let offsets: [u16; CHUNK + MORE + 64] = core::array::from_fn(|i| (numbers[i] % 32768) >> (i % 16));
    let fours: Fours = core::array::from_fn(|i| (numbers[i] as u64) << 48 | (others[i] as u64) << 21 | a[i] as u64);
    for at in (0..256).step_by(S::N) {
        cpu.store(&mut to, at, cpu.symbols(cpu.load_16(&offsets, at)));
        let [low, high] = cpu.packed(cpu.load_16(&numbers, at));
        cpu.store(&mut to, at + 256, cpu.in_order(low));
        cpu.store(&mut to, at + 512, cpu.in_order(high));
        cpu.store_16(&mut to_16, at, cpu.twice(cpu.in_order(cpu.load(&mask, at))));
        let (numbers, step) = (cpu.numbers(), cpu.all_16(at as u16));
        cpu.store_16(&mut to_16, at + 256, numbers.map(|x| cpu.add_16(x, step)));
        cpu.store_16(&mut to_16, at + 512, cpu.fours(&fours, at));
    }
    out.extend(&to[..768]);
    out.extend(to_16[..768].iter().flat_map(|x| x.to_le_bytes()));
    // Bytes as numbers
    let mut half = [0; PIECE + 16];
    for at in (0..256).step_by(S::N) {
        cpu.store_half(&mut half, at / 2, cpu.load_bytes(a.first_chunk().unwrap(), at + 3));
    }
    for at in (0..64).step_by(S::N / 2) {
        let last = cpu.load_half(&half, at + 3);
        cpu.store_half(&mut half, at, last);
    }
    out.extend(half[..128].iter().flat_map(|x| x.to_le_bytes()));
    // Comparisons
    for i in 0..100 {
        let part = |list: &[u8; CHUNK + MORE + 64], at: usize| -> [u8; 16] { *list[at..].first_chunk().unwrap() };
        let own = [part(&b, i), part(&b, 7), part(&b, 2 * i), part(&a, i)];
        let others = [part(&b, i), part(&b, i), part(&mask, i), part(&b, 3 * i)];
        let same = cpu.same(own.each_ref(), others.each_ref());
        out.extend(same.to_le_bytes());
        out.extend(cpu.same_32(b[i..].first_chunk().unwrap(), b[2 * i..].first_chunk().unwrap()).to_le_bytes());
    }
    let table = core::array::from_fn(|i| (i * 11) as u8 % 16);
    cpu.look_up(&table, &a[..320], 77, &mut to[..320]);
    out.extend(&to[..320]);
    // Rows and columns
    let [mut tile, mut back] = [[[0u8; LANES]; 16]; 2];
    path::turn(cpu.into(), &mut tile, &a, 3, 64, 1024);
    to[..512].copy_from_slice(tile.as_flattened());
    path::turn(cpu.into(), &mut back, &to, 0, LANES, 16);
    for lane in 0..LANES {
        for i in 0..16 {
            assert_eq!(tile[i][lane], a[lane * 64 + 3 + i]);
            assert_eq!(back[lane % 16][lane / 16 * 16 + i], a[lane * 64 + 3 + i]);
        }
    }
    out
}

#[test]
fn operations_are_the_same() {
    for seed in 0..if cfg!(miri) { 1 } else { 20 } {
        #[allow(unused_variables)] // There may be nothing to compare it with.
        let want = operations(loops::Loops, &mut Random::new(seed));
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if let Some(cpu) = crate::cpu::Avx2::get() {
            assert!(operations(cpu, &mut Random::new(seed)) == want, "AVX2, {seed}");
        }
        #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
        assert!(operations(crate::cpu::Neon::get(), &mut Random::new(seed)) == want, "NEON, {seed}");
    }
}
