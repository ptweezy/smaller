//! places FIRST LAST - one compressor for the same input again and again, so that it begins at every position modulo 2^16: the output
//! has to stay the same
use zmash_fuzz::util::rng::Rng;
use zmash_fuzz::util::subject::{self, Compressor};
use zmash_fuzz::util::{data, random};
use zmash::Format;

fn main() {
    let a: Vec<u32> = std::env::args().skip(1).map(|a| a.parse().unwrap()).collect();
    let start = std::time::Instant::now();
    std::thread::scope(|s| {
        for level in a[0]..=a[1] {
            s.spawn(move || {
                let (mut streams, mut failed) = (0u64, 0);
                for (i, &size) in [51usize, 101, 201, 301, 501, 901, 2001, 4001, 9001, 17_001].iter().enumerate() {
                    for kind in 0..=data::NUM_KINDS {
                        if (kind + i + level as usize) % 5 != 0 {
                            continue;
                        }
                        let mut r = Rng::new(kind as u64 * 77 + size as u64);
                        let mut plain = if kind < data::NUM_KINDS { data::make(&mut r, kind, size) } else { random::valid(&mut r, 3 * size).out };
                        plain.truncate(size);
                        if plain.len() % 2 == 0 {
                            plain.push(7);
                        }
                        let mut c = Compressor::new(level).unwrap();
                        let mut out = vec![0; subject::compress_bound(Format::Raw, plain.len())];
                        let n = c.compress(Format::Raw, &plain, &mut out).unwrap();
                        let first = out[..n].to_vec();
                        // Slow levels only get some of the places.
                        let rounds = if level <= 3 || size < 1000 { 70_000 } else { 70_000 * 1000 / size };
                        for round in 0..rounds {
                            out[..n].fill(0x55);
                            let again = c.compress(Format::Raw, &plain, &mut out[..n]);
                            streams += 1;
                            if again != Some(n) || out[..n] != first[..] {
                                failed += 1;
                                if failed < 4 {
                                    println!("level {level}, kind {kind}, {} bytes, round {round}: {n} and then {again:?}", plain.len());
                                }
                                break;
                            }
                        }
                    }
                }
                println!("level {level}: {streams} streams, {failed} failed, {:.0} s", start.elapsed().as_secs_f64());
            });
        }
    });
}
