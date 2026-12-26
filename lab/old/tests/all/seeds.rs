//! Writes the inputs that the fuzzers start with: SEEDS is a folder for them. fuzz/run.sh does this.
use crate::util::check::FORMATS;
use crate::util::native::{Settings, Zlib};
use crate::util::rng::Rng;
use crate::util::{data, random};

fn write(name: &str, content: &[u8]) {
    let folder = std::env::var("SEEDS").expect("SEEDS isn't set");
    std::fs::write(std::path::Path::new(&folder).join(name), content).unwrap();
}

/// Streams, with this many random bytes in front of each
fn streams(before: usize) {
    let (zlib, mut r) = (Zlib::load().expect("this needs zlib"), Rng::new(1));
    let script = |r: &mut Rng, n: usize| {
        let mut script = vec![0; n];
        r.fill(&mut script);
        script
    };
    for i in 0..300 {
        let format = i % 3;
        let n = r.skewed(500);
        let plain = data::any(&mut r, n);
        let set = Settings { level: 1 + r.below(9) as i32, strategy: r.below(5) as i32, mem: 9, window_bits: 15 };
        let stream = zlib.compress(FORMATS[format], set, &[(&plain, 0)]);
        write(&format!("zlib-{i}"), &[script(&mut r, before), vec![format as u8], stream].concat());
    }
    for i in 0..200 {
        let s = random::valid(&mut r, 300);
        if s.bytes.len() < 1000 {
            write(&format!("random-{i}"), &[script(&mut r, before), vec![0], s.bytes].concat());
        }
        // The rest are decisions for the generators.
        let n = r.range(1, 60);
        let mut script = script(&mut r, before + n);
        script[before] = script[before] & !7 | r.range(3, 7) as u8;
        write(&format!("script-{i}"), &script);
    }
}

#[test]
#[ignore = "for the fuzzers"]
fn decompress() {
    streams(0);
}
#[test]
#[ignore = "for the fuzzers"]
fn pieces() {
    streams(24);
}

#[test]
#[ignore = "for the fuzzers"]
fn compress() {
    let mut r = Rng::new(1);
    for i in 0..300 {
        let n = r.skewed(3000);
        let mut input = vec![r.byte(), r.byte()];
        input.extend(data::any(&mut r, n));
        write(&format!("{i}"), &input);
    }
}

#[test]
#[ignore = "for the fuzzers"]
fn flushes() {
    let mut r = Rng::new(1);
    for i in 0..300 {
        let n = r.skewed(3000);
        let mut input = vec![0; 34];
        r.fill(&mut input);
        input.extend(data::any(&mut r, n));
        write(&format!("{i}"), &input);
    }
}

#[test]
#[ignore = "for the fuzzers"]
fn checksum() {
    let mut r = Rng::new(1);
    for i in 0..100 {
        let mut input = vec![0; r.skewed(3000) + 8];
        r.fill(&mut input);
        write(&format!("{i}"), &input);
    }
}
