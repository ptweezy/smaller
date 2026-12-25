//! Looks for streams that take long: those where the newest code loses against the plain one, and those where it is slowest
//! per byte. This measures time, so nothing else should run meanwhile:
//! `JOBS=0 cargo test --release --test all slow::slowest -- --ignored --nocapture`
use crate::util::check::Tester;
use crate::util::harness::random_cases;
use crate::util::native::Settings;
use crate::util::random;
use crate::util::stream::*;
use crate::util::subject::{self, Decompressor};
use crate::util::{data, rng::Rng};
use std::cell::RefCell;
use std::time::Instant;
use zmash::Format;

/// The shortest times of several runs in nanoseconds: of the newest code and of the plain one. They take turns, so that both find
/// the caches and the clock in the same state.
fn times(t: &Tester, stream: &[u8], output: &mut [u8]) -> [f64; 2] {
    let mut d = Decompressor::new();
    let mut best = [f64::MAX; 2];
    for _ in 0..5 {
        for (best, variant) in best.iter_mut().zip([t.variants[0], *t.variants.last().unwrap()]) {
            subject::limit_features(variant);
            let start = Instant::now();
            d.decompress(Format::Raw, stream, output).unwrap();
            *best = best.min(start.elapsed().as_nanos() as f64);
        }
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
        let mut zlib = f64::MAX;
        for _ in 0..3 {
            let start = Instant::now();
            t.zlib.as_mut().expect("this needs zlib").decompress(Format::Raw, &stream, &mut output);
            zlib = zlib.min(start.elapsed().as_nanos() as f64);
        }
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
