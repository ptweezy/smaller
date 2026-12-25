//! Where the decoder's time goes, per file and in total, in nanoseconds per KB of output:
//!
//! `cargo run --release --features prof --example profile -- ROUNDS FILE.raw...`
//!
//! `FILE.raw` is a raw DEFLATE stream and `FILE` its content, which the output is compared with. `bench/streams.py` makes
//! them. Every number is from the fastest round. Counting events costs time too, so compare speeds with `bench` instead.
use std::time::Instant;
use zmash::internals::{Counters, take_counters};
use zmash::{Decompressor, Format};

fn main() {
    let mut args = std::env::args().skip(1);
    let rounds: usize = args.next().and_then(|a| a.parse().ok()).expect("usage: profile ROUNDS FILE.raw...");
    let (mut d, mut sum, mut bytes) = (Decompressor::new(), [0.0; 8], 0);
    println!(
        "{:16}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8}{:>8} | {:>6} {:>6} {:>7} {:>6} {:>6} {:>6}",
        "",
        "total",
        "tables",
        "header",
        "scan",
        "lanes",
        "meet",
        "replay",
        "single",
        "blocks",
        "steps",
        "useful%",
        "fixes",
        "meets",
        "failed"
    );
    for path in args {
        let stream = std::fs::read(&path).unwrap();
        let content = std::fs::read(path.strip_suffix(".raw").unwrap()).unwrap();
        let mut out = vec![0; content.len()];
        let (mut best, mut counters, mut ns) = (f64::MAX, Counters::default(), [0.0; 8]);
        for _ in 0..rounds {
            take_counters();
            let (tick, start) = (zmash::internals::tick(), Instant::now());
            d.decompress(Format::Raw, &stream, &mut out).unwrap();
            let time = start.elapsed().as_nanos() as f64;
            let ticks = zmash::internals::tick() - tick;
            if time < best {
                best = time;
                counters = take_counters();
                let c = &counters;
                let parts = [ticks, c.tables, c.header, c.scan, c.lanes, c.meet, c.replay, c.single];
                ns = parts.map(|t| t as f64 / ticks as f64 * time);
            }
        }
        assert!(out == content, "{path}: wrong output");
        let c = counters;
        print!("{:16}", path.rsplit('/').next().unwrap().trim_end_matches(".raw"));
        for (s, n) in sum.iter_mut().zip(ns) {
            *s += n;
            print!("{:8.1}", n / out.len() as f64 * 1024.0);
        }
        println!(
            " | {:6} {:6} {:7.1} {:6} {:6} {:6}",
            c.blocks,
            c.steps,
            c.useful as f64 * 100.0 / c.steps.max(1) as f64,
            c.fixes,
            c.meets,
            c.failed
        );
        bytes += out.len();
    }
    print!("{:16}", "ALL");
    for s in sum {
        print!("{:8.1}", s / bytes as f64 * 1024.0);
    }
    println!(" | {:.0} MB/s", bytes as f64 / sum[0] * 1000.0);
}
