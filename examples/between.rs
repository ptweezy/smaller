//! between LEVELS ROUNDS FILES... - size and speed of each level, and where its time goes
use std::time::Instant;
use zmash::{Compressor, Decompressor, Format};

#[cfg(feature = "prof")]
use zmash::internals::tick;
#[cfg(not(feature = "prof"))]
fn tick() -> i64 {
    0
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let files: Vec<Vec<u8>> = args[2..].iter().map(|f| std::fs::read(f).unwrap()).collect();
    let rounds: usize = args[1].parse().unwrap();
    let bytes: usize = files.iter().map(|f| f.len()).sum();
    for level in args[0].split(',') {
        let mut c = Compressor::new(level.parse().unwrap()).unwrap();
        let (mut sizes, mut times) = (vec![], vec![f64::MAX; files.len()]);
        #[cfg(feature = "prof")]
        zmash::internals::take_counters();
        let start = tick();
        let begin = Instant::now();
        for round in 0..rounds {
            for (f, time) in files.iter().zip(&mut times) {
                let mut out = vec![0; f.len() + f.len() / 8 + 100];
                let start = Instant::now();
                let n = c.compress(Format::Raw, f, &mut out).unwrap();
                *time = time.min(start.elapsed().as_secs_f64());
                if round == 0 {
                    let mut back = vec![0; f.len()];
                    let done = Decompressor::new().decompress(Format::Raw, &out[..n], &mut back);
                    assert!(done.is_ok() && back == *f, "WRONG OUTPUT at level {level}");
                    sizes.push(n);
                }
            }
        }
        let ns = begin.elapsed().as_nanos() as f64 / (tick() - start).max(1) as f64;
        let size: usize = sizes.iter().sum();
        println!("level {level}: {size} {:.4} {:6.2} MB/s {sizes:?}", bytes as f64 / size as f64, bytes as f64 / times.iter().sum::<f64>() / 1e6);
        #[cfg(feature = "prof")]
        {
            let c = zmash::internals::take_counters();
            let f = |n: i64| n as f64 * ns / (bytes * rounds) as f64;
            println!(
                "   ns/byte: search {:.1} (hash {:.1}, look_up {:.1}, fill {:.1}, rows {:.1}, longs {:.1}) price {:.1} find {:.1} walk {:.1} join {:.1}",
                f(c.search), f(c.hash), f(c.look_up), f(c.rows_fill), f(c.offsets), f(c.longs), f(c.price), f(c.find), f(c.walk), f(c.join)
            );
        }
        let _ = ns;
        #[cfg(feature = "prof")]
        {
            let [matches, bad] = [46, 47].map(|i| zmash::internals::ALIVE[i].swap(0, std::sync::atomic::Ordering::Relaxed));
            println!("   {matches} matches, {bad} wrong");
            let of: Vec<String> = zmash::internals::ALIVE.iter().map(|n| n.swap(0, std::sync::atomic::Ordering::Relaxed)).take_while(|&n| n > 0).map(|n| format!("{:.2}", n as f64 / (bytes * rounds) as f64)).collect();
            if !of.is_empty() { println!("   positions: {}", of.join(" ")); }
        }
    }
}
