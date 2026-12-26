//! Looks for what takes long: streams where the newest code loses against the plain one, or that are slowest per byte, and
//! data that takes a level of the compressor much longer than most. And shows what each of the CPU's features gains: if fast
//! code isn't used, no other test notices. This measures time, so nothing else should run meanwhile:
//! `JOBS=0 cargo test --release --test all slow:: -- --ignored --nocapture --test-threads=1`
use crate::util::check::Tester;
use crate::util::harness::random_cases;
use crate::util::native::Settings;
use crate::util::random;
use crate::util::stream::*;
use crate::util::subject::{self, Compressor, Decompressor};
use crate::util::{data, rng::Rng};
use std::cell::RefCell;
use std::hint::black_box;
use std::time::Instant;
use zmash::Format;

/// The shortest of a few runs, in nanoseconds
fn time<R>(runs: usize, mut f: impl FnMut() -> R) -> f64 {
    let one = || {
        let start = Instant::now();
        black_box(f());
        start.elapsed().as_nanos() as f64
    };
    std::iter::repeat_with(one).take(runs).fold(f64::MAX, f64::min)
}

/// The shortest times of several runs of the newest code and of the plain one. They take turns, so that both find the caches
/// and the clock in the same state.
fn times(t: &Tester, stream: &[u8], output: &mut [u8]) -> [f64; 2] {
    let mut d = Decompressor::new();
    let mut best = [f64::MAX; 2];
    for _ in 0..5 {
        for (best, variant) in best.iter_mut().zip([t.variants[0], *t.variants.last().unwrap()]) {
            subject::limit_features(variant);
            *best = best.min(time(1, || d.decompress(Format::Raw, stream, output).unwrap()));
        }
    }
    subject::limit_features(t.variants[0]);
    best
}

/// Blocks of one kind and one size, up to about 500 KB on one side. Between them, there can be some without any data: whoever counts blocks
/// takes those for a long time.
fn uniform(r: &mut Rng) -> Stream {
    let size = 1 + r.skewed(50_000);
    let empty = if r.one_in(2) { r.below(40) } else { 0 };
    let (codes, literals) = (Codes::random(r), r.one_in(4));
    let mut s = Stream::new();
    while s.out.len().max(s.bytes.len()) < 500_000 {
        s.begin(false, 2);
        s.header(r, &codes);
        if literals {
            let all: Vec<usize> = codes.litlen.symbols().filter(|&s| s < EOB).collect();
            (0..if all.is_empty() { 0 } else { size }).for_each(|_| s.literal(&codes, r.pick(&all) as u8));
        } else {
            random::Filler::new(r, &codes).fill(r, &mut s, size, 500_000);
        }
        s.end(&codes);
        for _ in 0..empty {
            s.begin(false, 2);
            s.header(r, &codes);
            s.end(&codes);
        }
    }
    s.stored(true, 0, &[]);
    s
}

/// A stream, and how many nanoseconds it takes the newest code, the plain one, and zlib
#[derive(Clone, Copy)]
struct Times {
    case: u64,
    input: usize,
    output: usize,
    new: f64,
    plain: f64,
    zlib: f64,
}

#[test]
#[ignore = "measures time"]
fn slowest() {
    let results = RefCell::new(Vec::new());
    random_cases(400, |t| {
        let (stream, size) = match t.case % 4 {
            0 => {
                let s = random::large_block(&mut t.rng, 300_000);
                (s.bytes, s.out.len())
            }
            1 => {
                let s = random::valid(&mut t.rng, 500_000);
                (s.bytes, s.out.len())
            }
            2 => {
                let s = uniform(&mut t.rng);
                (s.bytes, s.out.len())
            }
            _ => {
                let plain = data::any(&mut t.rng, 300_000);
                let level = 1 + t.rng.below(9) as i32;
                let set = Settings { level, strategy: 0, mem: 8, window_bits: 15 };
                let zlib = t.zlib.as_ref().expect("this needs zlib");
                (zlib.compress(Format::Raw, set, &[(&plain, 0)]), plain.len())
            }
        };
        if stream.len() + size < 20_000 {
            return;
        }
        let mut output = vec![0; size];
        let [new, plain] = times(t, &stream, &mut output);
        let zlib = t.zlib.as_mut().expect("this needs zlib");
        let zlib = time(3, || zlib.decompress(Format::Raw, &stream, &mut output));
        results.borrow_mut().push(Times { case: t.case, input: stream.len(), output: size, new, plain, zlib });
    });
    let mut results = results.into_inner();
    let mut show = |title: &str, badness: fn(&Times) -> f64| {
        println!("{title}\ncase   input  output    new  plain   zlib   (us)");
        results.sort_by(|a, b| badness(b).total_cmp(&badness(a)));
        for t in results.iter().take(12) {
            let [new, plain, zlib] = [t.new, t.plain, t.zlib].map(|ns| ns / 1e3);
            println!("{:4} {:7} {:7} {new:6.0} {plain:6.0} {zlib:6.0}", t.case, t.input, t.output);
        }
    };
    show("the newest code loses against the plain one:", |t| t.new / t.plain);
    show("it loses against zlib:", |t| t.new / t.zlib);
    show("it needs the most time per byte of input and output:", |t| t.new / (t.input + t.output) as f64);
}

#[test]
#[ignore = "measures time"]
fn slowest_to_compress() {
    // By level: nanoseconds per byte, the same for zlib, the case, and the kind of data
    let results = RefCell::new(vec![Vec::new(); subject::levels().count()]);
    random_cases(10 * data::NUM_KINDS as u64, |t| {
        let kind = t.case as usize % data::NUM_KINDS;
        let size = t.rng.pick(&[20_000, 200_000, 1_000_000]);
        let plain = data::make(&mut t.rng, kind, size);
        let mut out = vec![0; subject::compress_bound(Format::Raw, size)];
        for (level, results) in results.borrow_mut().iter_mut().enumerate() {
            let mut c = Compressor::new(level as u32).unwrap();
            let runs = if size < 100_000 { 20 } else { 3 };
            let ours = time(runs, || c.compress(Format::Raw, &plain, &mut out).unwrap());
            let set = Settings { level: level.min(9) as i32, strategy: 0, mem: 8, window_bits: 15 };
            let zlib = t.zlib.as_ref().expect("this needs zlib");
            let by_zlib = time(2, || zlib.compress(Format::Raw, set, &[(&plain, 0)]));
            results.push(([ours, by_zlib].map(|ns| ns / size as f64), t.case, kind, size));
        }
    });
    for (level, mut results) in results.into_inner().into_iter().enumerate() {
        results.sort_by(|a, b| b.0[0].total_cmp(&a.0[0]));
        let middle = results[results.len() / 2].0[0];
        println!("level {level}: {middle:.2} ns per byte in the middle\ncase  data    size  ns per byte   zlib");
        for ([ours, zlib], case, kind, size) in &results[..8] {
            println!("{case:4} {kind:5} {size:7} {ours:12.2} {zlib:6.2}");
        }
    }
}

#[test]
#[ignore = "measures time"]
fn features() {
    random_cases(1, |t| {
        // JSON, and noise in which some bytes are more common
        let plain = [12, 16].map(|kind| data::make(&mut t.rng, kind, 300_000));
        let zlib = t.zlib.as_ref().expect("this needs zlib");
        let set = Settings { level: 6, strategy: 0, mem: 8, window_bits: 15 };
        let streams = plain.each_ref().map(|plain| zlib.compress(Format::Raw, set, &[(plain, 0)]));
        let mut out = vec![0; subject::compress_bound(Format::Raw, 300_000)];
        println!(
            "GB/s: CRC-32 of 100 and 100,000 bytes, Adler-32, two streams, the same data compressed with levels from 1 on"
        );
        // The CPU's clock takes a while to go up.
        let start = Instant::now();
        while start.elapsed().as_millis() < 200 {
            black_box(subject::crc32(0, &plain[0]));
        }
        for &v in &t.variants {
            subject::limit_features(v);
            print!("features {v:#4x}:");
            let show = |n: usize, ns: f64| print!(" {:5.2}", n as f64 / ns);
            for sum in [subject::crc32, subject::adler32] {
                for n in [100, 100_000] {
                    let calls = 200_000 / n;
                    show(
                        n * calls,
                        time(50, || (0..calls).for_each(|_| _ = black_box(sum(1, black_box(&plain[0][..n]))))),
                    );
                }
            }
            let mut d = Decompressor::new();
            for (plain, stream) in plain.iter().zip(&streams) {
                show(plain.len(), time(50, || d.decompress(Format::Raw, stream, &mut out).unwrap()));
            }
            for level in subject::levels().skip(1) {
                let mut c = Compressor::new(level).unwrap();
                plain.iter().for_each(|p| show(p.len(), time(20, || c.compress(Format::Raw, p, &mut out).unwrap())));
            }
            println!();
        }
    });
}
