//! Looks for streams that take long: those where the newest code loses against the plain one, and those where it is slowest
//! per byte. This measures time, so nothing else should run meanwhile:
//! `JOBS=0 cargo test --release --test all slow::slowest -- --ignored --nocapture`
use crate::util::check::Tester;
use crate::util::harness::random_cases;
use crate::util::random;
use crate::util::stream::*;
use crate::util::subject::{self, Decompressor};
use crate::util::{data, rng::Rng};
use std::cell::RefCell;
use std::time::Instant;
use zmash::Format;

/// The shortest time of several runs in nanoseconds
fn time(t: &Tester, variant: u32, stream: &[u8], output: &mut [u8]) -> f64 {
    subject::limit_features(variant);
    let mut d = Decompressor::new();
    let mut best = f64::MAX;
    for _ in 0..5 {
        let start = Instant::now();
        d.decompress(Format::Raw, stream, output).unwrap();
        best = best.min(start.elapsed().as_nanos() as f64);
    }
    subject::limit_features(t.variants[0]);
    best
}

/// Blocks of one kind and one size, up to about 500 KB on one side
fn uniform(r: &mut Rng) -> Stream {
    let size = 1 + r.skewed(50_000);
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
    }
    s.stored(true, 0, &[]);
    s
}

#[test]
#[ignore = "measures time"]
fn slowest() {
    // (case, bytes on both sides, output, newest and plain code in ns per byte, zlib)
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
                let set = crate::util::native::Settings { level, strategy: 0, mem: 8, window_bits: 15 };
                let Some(zlib) = &t.zlib else { return };
                (zlib.compress(Format::Raw, set, &[(&plain, 0)]), plain.len())
            }
        };
        let bytes = stream.len() + size;
        if bytes < 20_000 {
            return;
        }
        let mut output = vec![0; size];
        let new = time(t, t.variants[0], &stream, &mut output);
        let plain = time(t, *t.variants.last().unwrap(), &stream, &mut output);
        let mut zlib = f64::MAX;
        for _ in 0..3 {
            let start = Instant::now();
            t.zlib.as_mut().unwrap().decompress(Format::Raw, &stream, &mut output);
            zlib = zlib.min(start.elapsed().as_nanos() as f64);
        }
        results.borrow_mut().push((t.case, stream.len(), size, new, plain, zlib));
    });
    let mut results = results.into_inner();
    let show = |title: &str, results: &[(u64, usize, usize, f64, f64, f64)]| {
        println!("{title}\ncase   input  output    new  plain   zlib   (us)");
        for (case, input, output, new, plain, zlib) in results.iter().take(12) {
            println!("{case:4} {input:7} {output:7} {:6.0} {:6.0} {:6.0}", new / 1e3, plain / 1e3, zlib / 1e3);
        }
    };
    results.sort_by(|a, b| (b.3 / b.4).total_cmp(&(a.3 / a.4)));
    show("the newest code loses against the plain one:", &results);
    results.sort_by(|a, b| (b.3 / b.5).total_cmp(&(a.3 / a.5)));
    show("it loses against zlib:", &results);
    let per_byte = |r: &(u64, usize, usize, f64, f64, f64)| r.3 / (r.1 + r.2) as f64;
    results.sort_by(|a, b| per_byte(b).total_cmp(&per_byte(a)));
    show("it needs the most time per byte of input and output:", &results);
}
