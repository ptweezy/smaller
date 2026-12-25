//! Tests of the compressor
use crate::util::check::{FORMATS, Tester};
use crate::util::harness::{all_cases, random_cases};
use crate::util::memory::{Buffer, Place};
use crate::util::native::Settings;
use crate::util::rng::Rng;
use crate::util::subject::{self, Compressor};
use crate::util::{data, random};
use zmash::Format;

/// Compresses this with one level, also into buffers of other sizes, and has the result decoded by everyone.
pub fn check(t: &mut Tester, format: Format, level: u32, plain: &[u8], rooms: usize) {
    let bound = subject::compress_bound(format, plain.len());
    let (mut input, mut output) = (Buffer::new(plain.len()), Buffer::new(2 * bound));
    let mut c = Compressor::new(level).unwrap();
    let mut run = |place: Place, to: Place, room: usize| {
        let input = input.at(place, plain.len());
        input.copy_from_slice(plain);
        let n = c.compress(format, input, output.at(to, room));
        assert!(output.intact(), "level {level}: something was written outside of an output of {room} bytes");
        assert!(input == plain, "level {level}: the input has changed");
        n.map(|n| output.now()[..n].to_vec())
    };

    let packed = run(Place::End, Place::End, bound).expect("the bound is too small");
    let n = packed.len();
    // The best levels are slow, so most large inputs don't go through all of this.
    let all = plain.len() < 30_000 || t.rng.one_in(8);
    // The same everywhere, whatever the compressor and the output buffer have been used for before
    let more = [
        (Place::Start, Place::End, n),
        (Place::Middle(1), Place::Start, bound),
        (Place::End, Place::Middle(3), n),
        (Place::End, Place::End, n + t.rng.below(bound - n + 1)),
    ];
    for (from, to, room) in more.into_iter().take(if all { 4 } else { 1 }) {
        let again = run(from, to, room);
        assert!(again.as_ref() == Some(&packed), "level {level}: another result with {room} bytes of room");
    }
    // In smaller buffers, there is no room.
    let rooms = if all { rooms.min(n) } else { 1 };
    for k in 0..rooms {
        let room = if rooms == n || k == 0 { n - 1 - k } else { t.rng.below(n) };
        assert!(run(Place::End, Place::End, room).is_none(), "level {level}: {n} bytes fit in {room}");
    }
    let first = if all { 0 } else { t.variants.len() - 1 };
    for &v in &t.variants[first..] {
        subject::limit_features(v);
        assert!(run(Place::End, Place::End, bound).as_ref() == Some(&packed), "level {level}: features {v:#x}");
    }
    subject::limit_features(!0);

    t.check_valid(format, &packed, plain);
    t.check_judges(format, &packed, plain);
}

#[test]
fn levels() {
    let levels = subject::levels();
    assert!(Compressor::new(levels.end() + 1).is_none() && Compressor::new(u32::MAX).is_none());
    assert!(Compressor::new(1 << 31).is_none());
    levels.for_each(|l| assert!(Compressor::new(l).is_some()));
}

#[test]
fn headers() {
    all_cases(subject::levels().count() as u64, |t| {
        let (level, plain) = (t.case as u32, b"plain");
        let mut out = [0; 100];
        let mut c = Compressor::new(level).unwrap();
        c.compress(Format::Zlib, plain, &mut out).unwrap();
        if let Some(zlib) = &t.zlib {
            // The header says how hard the compressor has tried, in four steps.
            let set = Settings { level: level.min(9) as i32, strategy: 0, mem: 8, window_bits: 15 };
            assert_eq!(out[..2], zlib.compress(Format::Zlib, set, &[(plain, 0)])[..2], "level {level}");
        }
        c.compress(Format::Gzip, plain, &mut out).unwrap();
        // No name and no time, so that the same input always gives the same file
        assert_eq!(out[..8], [0x1f, 0x8b, 8, 0, 0, 0, 0, 0], "level {level}");
    });
}

#[test]
fn every_size() {
    let levels = subject::levels().count() as u64;
    all_cases(301 * levels, |t| {
        let (n, level) = ((t.case / levels) as usize, (t.case % levels) as u32);
        for format in FORMATS {
            let plain = data::any(&mut t.rng, n);
            check(t, format, level, &plain, if n < 30 { 1000 } else { 10 });
        }
    });
}

#[test]
fn random_data() {
    let levels = subject::levels().count() as u64;
    random_cases(200 * levels, |t| {
        let level = (t.case % levels) as u32;
        let max = t.rng.pick(&[1000, 20_000, 200_000, 200_000, 1 << 20]);
        let plain = if t.rng.one_in(3) {
            // Matches and literals as nobody would choose them, with codes that are as long as possible
            random::valid(&mut t.rng, max).out
        } else {
            let n = if t.rng.one_in(2) { t.rng.skewed(max) } else { t.rng.below(max) };
            data::any(&mut t.rng, n)
        };
        let format = t.rng.pick(&FORMATS);
        check(t, format, level, &plain, 5);
    });
}

#[test]
fn around_limits() {
    // The sizes of stored blocks and of the window, and what 16 bits can count
    const SIZES: [usize; 7] = [1 << 15, 65535, 1 << 16, 2 * 65535, 1 << 17, 3 * 65535, 1 << 18];
    let levels = subject::levels().count() as u64;
    all_cases(SIZES.len() as u64 * levels, |t| {
        let (size, level) = (SIZES[(t.case / levels) as usize], (t.case % levels) as u32);
        for kind in [0, 1, 1, 17] {
            let n = size + t.rng.range(0, 6) - 3;
            let (plain, format) = (data::make(&mut t.rng, kind, n), t.rng.pick(&FORMATS));
            check(t, format, level, &plain, 3);
        }
    });
}

#[test]
fn code_limits() {
    // Data whose best codes are longer than what DEFLATE allows
    let levels = subject::levels().count() as u64;
    const KINDS: [fn(&mut Rng) -> Vec<u8>; 3] = [data::long_lengths, data::long_offsets, data::long_precode];
    all_cases(15 * levels, |t| {
        let level = (t.case % levels) as u32;
        let make = KINDS[(t.case / levels) as usize % 3];
        let (plain, format) = (make(&mut t.rng), t.rng.pick(&FORMATS));
        check(t, format, level, &plain, 3);
    });
}

#[test]
fn sizes() {
    // If a match finder misses matches, the output is right, but too large. The data is the same for every seed.
    all_cases(data::NUM_KINDS as u64, |t| {
        let Some(zlib) = &t.zlib else { return };
        let plain = data::make(&mut Rng::for_case(1, "sizes", t.case), t.case as usize, 300_000);
        let by_zlib = [1, 9].map(|level| {
            let set = Settings { level, strategy: 0, mem: 8, window_bits: 15 };
            zlib.compress(Format::Raw, set, &[(&plain, 0)]).len()
        });
        let mut output = vec![0; subject::compress_bound(Format::Raw, plain.len())];
        let mut size = |level| Compressor::new(level).unwrap().compress(Format::Raw, &plain, &mut output).unwrap();
        let sizes: Vec<usize> = subject::levels().map(&mut size).collect();
        println!("data {:2}: zlib -1 and -9 {by_zlib:?}, by level {sizes:?}", t.case);
        for r in &t.judges {
            let size = |&level: &i32| r.compress(Format::Raw, level, &plain).map_or(0, |s| s.len());
            println!("data {:2}, {}: {:?}", t.case, r.name, r.levels.iter().map(size).collect::<Vec<_>>());
        }
        // libdeflate and zlib-ng would pass this. With some of this data, zlib-ng's level 1 is 21% worse than zlib's, and
        // each of them has levels that make the output up to 9% larger than the level below.
        let top = sizes.len() - 1;
        for level in 1..=top {
            let limit = if level == top && top > 3 { by_zlib[1] * 21 / 20 } else { by_zlib[0] * 13 / 10 } + 100;
            assert!(sizes[level] <= limit, "level {level} is bad: {sizes:?}, but zlib -1 and -9 make {by_zlib:?}");
            let below = sizes[level - 1] * 11 / 10 + 100;
            assert!(sizes[level] <= below, "level {level} is worse than the one before: {sizes:?}");
        }
    });
}

#[test]
fn reuse() {
    // One compressor for all kinds of inputs, compared with new ones
    let levels = subject::levels().count() as u64;
    random_cases(10 * levels, |t| {
        let level = (t.case % levels) as u32;
        let mut old = Compressor::new(level).unwrap();
        for _ in 0..30 {
            let max = t.rng.pick(&[100, 5000, 100_000]);
            let n = t.rng.skewed(max);
            let plain = data::any(&mut t.rng, n);
            let format = t.rng.pick(&FORMATS);
            let bound = subject::compress_bound(format, n);
            let (mut a, mut b) = (vec![1; bound], vec![2; bound]);
            if t.rng.one_in(4) {
                // This one fails.
                let room = t.rng.below(n.clamp(1, 1000));
                old.compress(format, &plain, &mut a[..room]);
            }
            let (x, y) = (
                old.compress(format, &plain, &mut a),
                Compressor::new(level).unwrap().compress(format, &plain, &mut b),
            );
            assert!(
                x.is_some() && x == y && a[..x.unwrap()] == b[..x.unwrap()],
                "level {level}: another result after reuse"
            );
        }
    });
}
