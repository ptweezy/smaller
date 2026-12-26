//! Where the compressor's time goes: the cycles that each stage takes per KB of input, for all files together.
//!
//! `cargo run --release --features prof --example stages -- ROUNDS LEVELS FILE...`, with LEVELS such as 1,2,4 or 1-8
//!
//! Every number is from the fastest round of its stage. Names with a point in front are parts of the stage above them.
use std::arch::asm;
use std::time::Instant;
use zmash::internals::{Counters, take_counters, tick};
use zmash::{Compressor, Decompressor, Format, compress_bound};

/// How long a cycle takes in nanoseconds: the time of additions that wait for each other
fn cycle() -> f64 {
    let mut best = f64::MAX;
    for _ in 0..40 {
        let (start, n, mut x) = (Instant::now(), 20_000, 1u64);
        for _ in 0..n {
            // SAFETY: only adds numbers
            #[cfg(target_arch = "aarch64")]
            unsafe {
                asm!(".rept 100", "add {x}, {x}, {y}", ".endr", x = inout(reg) x, y = in(reg) 3u64, options(nomem, nostack))
            }
            // SAFETY: only adds numbers
            #[cfg(target_arch = "x86_64")]
            unsafe {
                asm!(".rept 100", "add {x}, {y}", ".endr", x = inout(reg) x, y = in(reg) 3u64, options(nomem, nostack))
            }
            std::hint::black_box(&mut x);
        }
        best = best.min(start.elapsed().as_nanos() as f64 / n as f64 / 100.0);
    }
    best
}

type Stage = (&'static str, fn(&Counters) -> i64);
const TIMES: [Stage; 23] = [
    ("find", |c| c.find),
    ("compare", |c| c.compare),
    ("choose", |c| c.choose),
    ("trace", |c| c.trace),
    ("collect", |c| c.collect),
    ("hash", |c| c.hash),
    ("look_up", |c| c.look_up),
    ("offsets", |c| c.offsets),
    ("ends", |c| c.ends),
    ("price", |c| c.price),
    ("path", |c| c.path),
    ("walk", |c| c.walk),
    ("prices", |c| c.prices),
    ("encode", |c| c.encode),
    (".list", |c| c.list),
    (".count", |c| c.count),
    (".join", |c| c.join),
    (".codes", |c| c.codes),
    (".header", |c| c.header),
    (".tables", |c| c.tables),
    (".write", |c| c.write),
    ("other", |_| 0),
    ("ALL", |_| 0),
];
const COUNTS: [Stage; 6] = [
    ("rounds", |c| c.rounds),
    ("hits", |c| c.hits),
    ("rows", |c| c.segments),
    ("matches", |c| c.matches),
    ("tokens", |c| c.tokens),
    ("blocks", |c| c.blocks),
];

fn main() {
    let usage = "usage: stages ROUNDS LEVELS FILE...";
    let mut args = std::env::args().skip(1);
    let rounds: usize = args.next().and_then(|a| a.parse().ok()).expect(usage);
    let levels: Vec<u32> = args
        .next()
        .expect(usage)
        .split(',')
        .flat_map(|part| {
            let (from, to) = part.split_once('-').unwrap_or((part, part));
            from.parse().expect(usage)..=to.parse().expect(usage)
        })
        .collect();
    let files: Vec<Vec<u8>> = args.map(|path| std::fs::read(path).unwrap()).collect();
    let bytes = files.iter().map(|f| f.len()).sum::<usize>();
    let kb = bytes as f64 / 1024.0;
    let mut columns: Vec<(Vec<f64>, Vec<f64>, f64, f64)> = Vec::new();
    for &level in &levels {
        let (mut times, mut counts, mut size) = (vec![0.0; TIMES.len()], vec![0.0; COUNTS.len()], 0);
        let mut c = Compressor::new(level).unwrap();
        let before = cycle();
        for file in &files {
            let mut out = vec![0; compress_bound(Format::Raw, file.len())];
            let (mut best, mut n) = (vec![f64::MAX; TIMES.len()], 0);
            for _ in 0..rounds {
                take_counters();
                let (ticks, start) = (tick(), Instant::now());
                n = c.compress(Format::Raw, file, &mut out).unwrap();
                let time = start.elapsed().as_nanos() as f64;
                let unit = time / (tick() - ticks) as f64;
                let now = take_counters();
                let last = TIMES.len() - 1;
                let mut sum = 0.0;
                for (i, (name, get)) in TIMES.iter().enumerate() {
                    let t = if i == last { time } else { get(&now) as f64 * unit };
                    if i < last && !name.starts_with('.') {
                        sum += t;
                    }
                    best[i] = best[i].min(if i == last - 1 { time - sum } else { t });
                }
                for (count, (_, get)) in counts.iter_mut().zip(&COUNTS) {
                    *count += get(&now) as f64 / rounds as f64;
                }
            }
            let mut back = vec![0; file.len()];
            let done = Decompressor::new().decompress(Format::Raw, &out[..n], &mut back);
            assert!(done.is_ok() && back == *file, "wrong output");
            size += n;
            times.iter_mut().zip(best).for_each(|(sum, t)| *sum += t);
        }
        let cycle = (before + cycle()) / 2.0;
        times.iter_mut().for_each(|t| *t /= cycle * kb);
        counts.iter_mut().for_each(|n| *n /= kb);
        columns.push((times, counts, bytes as f64 / size as f64, cycle));
    }
    let row = |name: &str, get: &dyn Fn(&(Vec<f64>, Vec<f64>, f64, f64)) -> String| {
        println!("{name:14}{}", columns.iter().map(|c| format!("{:>9}", get(c))).collect::<String>());
    };
    println!("{:14}{}", "level", levels.iter().map(|l| format!("{l:9}")).collect::<String>());
    for (i, (name, _)) in TIMES.iter().enumerate() {
        row(name, &|c| if c.0[i] < 0.5 { "-".into() } else { format!("{:.0}", c.0[i]) });
    }
    println!("-- per KB");
    for (i, (name, _)) in COUNTS.iter().enumerate() {
        row(name, &|c| if c.1[i] == 0.0 { "-".into() } else { format!("{:.1}", c.1[i]) });
    }
    row("GHz", &|c| format!("{:.2}", 1.0 / c.3));
    row("MB/s", &|c| format!("{:.0}", 1000.0 * 1024.0 / (c.0[TIMES.len() - 1] * c.3)));
    row("ratio", &|c| format!("{:.4}", c.2));
}
