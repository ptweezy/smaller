//! Everything on the disk of a computer: programs, texts, pictures and archives, gigabytes of them. ci/exhaustive/disk.sh
//! makes the list and runs this.
//!
//! - `FILES`: a file with one path in each line
//! - `MINUTES`: when to stop (default: never)
//!
//! What is compressed already is decompressed by everyone, with and without damage: gzip files (also inside of others, like
//! those in .deb files), the files in zip archives (.jar, .whl and so on), PNG images, zlib streams in PDF files, in Git's
//! packs and wherever else there is something that looks like one.
use crate::util::check::{FORMATS, Tester};
use crate::util::harness::{all_cases, seed};
use crate::util::memory::{Buffer, Place};
use crate::util::native::{Answer, Settings};
use crate::util::rng::Rng;
use crate::util::subject::{self, Compressor, Decompressor};
use std::cell::RefCell;
use std::time::{Duration, Instant};
use zmash::DecompressError::{NoSpace, Truncated};
use zmash::{Decompressed, Format};

/// Larger files are compressed in pieces. Those of very large ones are chosen at random.
const PIECE: usize = 4 << 20;
/// More isn't looked at in one go.
const MAX: usize = 32 << 20;

/// What this process has done. ci/exhaustive/disk.sh adds up what all of them write down.
#[derive(Default)]
struct Done {
    files: u64,
    bytes: u64,
    /// Compressed data that was found in the files: all right, too long to look at all of it, or something else
    streams: [u64; 3],
    damaged: u64,
}
thread_local!(static DONE: RefCell<Done> = RefCell::default());

impl Done {
    fn save(&self) {
        let path = format!("{}/disk.{}.count", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        let [good, long, other] = self.streams;
        let text = format!("{} {} {good} {long} {other} {}\n", self.files, self.bytes, self.damaged);
        std::fs::write(path, text).unwrap();
    }
}

/// In so many `MINUTES`
pub fn deadline() -> Instant {
    let minutes = std::env::var("MINUTES").map_or(1e6, |m| m.parse().expect("MINUTES isn't a number"));
    Instant::now() + Duration::from_secs_f64(60.0 * minutes)
}

#[test]
#[ignore = "needs FILES"]
fn disk() {
    let list = std::fs::read_to_string(std::env::var("FILES").expect("FILES isn't set")).unwrap();
    let files: Vec<&str> = list.lines().collect();
    let end = deadline();
    all_cases(files.len() as u64, |t| {
        let path = files[t.case as usize];
        // Some can't be read, and some are gone by now.
        let Some(data) = (Instant::now() < end).then(|| read(path)).flatten() else { return };
        // They don't depend on the other files, so that this one is enough to repeat a failure.
        t.rng = Rng::for_case(seed(), "disk", data.len() as u64);
        let pieces = data.len().div_ceil(PIECE);
        for k in 0..pieces.min(4) {
            let at = PIECE * if pieces > 4 { t.rng.below(pieces) } else { k };
            compress(t, &data[at..data.len().min(at + PIECE)]);
        }
        look_for_streams(t, &data);
        DONE.with_borrow_mut(|d| {
            d.files += 1;
            d.bytes += data.len() as u64;
            d.save();
        });
    });
}

/// The start of a file that has something in it
fn read(path: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut data = Vec::new();
    std::fs::File::open(path).ok()?.take(8 * MAX as u64).read_to_end(&mut data).ok()?;
    (!data.is_empty()).then_some(data)
}

/// Compresses with every level, with one set of CPU features, and decompresses with another one, with zlib and with one of the
/// other libraries. compress::check does a lot more with each input, which takes too long for so many.
fn compress(t: &mut Tester, plain: &[u8]) {
    let format = t.rng.pick(&FORMATS);
    let bound = subject::compress_bound(format, plain.len());
    let (mut input, mut output, mut back) = (Buffer::new(plain.len()), Buffer::new(bound), Buffer::new(plain.len()));
    let input = input.at(Place::End, plain.len());
    input.copy_from_slice(plain);
    for level in subject::levels() {
        let (one, other) = (t.rng.pick(&t.variants), t.rng.pick(&t.variants));
        subject::limit_features(one);
        let size = Compressor::new(level).unwrap().compress(format, input, output.at(Place::End, bound));
        let size = size.expect("the bound is too small");
        assert!(output.intact(), "level {level}, features {one:#x}: something was written outside of the output");
        let packed = &output.now()[..size].to_vec();

        subject::limit_features(other);
        let r = Decompressor::new().decompress(format, packed, back.at(Place::End, plain.len()));
        let right = Decompressed { read: size, written: plain.len() };
        assert_eq!(r, Ok(right), "level {level} with features {one:#x}, decompressed with {other:#x}");
        assert!(
            back.now() == plain,
            "level {level} with features {one:#x}, decompressed with {other:#x}: wrong output"
        );
        if let Some(zlib) = &mut t.zlib {
            back.now().iter_mut().for_each(|b| *b = !*b);
            let r = zlib.decompress(format, packed, back.now());
            assert_eq!(
                r,
                Answer::Valid { read: size, written: plain.len() },
                "zlib about level {level}, features {one:#x}"
            );
            assert!(back.now() == plain, "level {level} with features {one:#x}: zlib has another output");
        }
        if !t.judges.is_empty() {
            let judge = t.rng.pick(&t.judges.iter().collect::<Vec<_>>());
            if judge.decodes() && judge.supports(format) {
                back.now().iter_mut().for_each(|b| *b = !*b);
                let fine = judge.decompress(format, packed, back.now()) && back.now() == plain;
                assert!(fine, "{} can't decode level {level} with features {one:#x}", judge.name);
            }
        }
    }
    subject::limit_features(!0);

    // What others make of the same data
    let level = t.rng.range(1, 9) as i32;
    let strategy = if t.rng.one_in(3) { t.rng.range(1, 4) as i32 } else { 0 };
    let set = Settings { level, strategy, mem: t.rng.range(1, 9) as i32, window_bits: t.rng.range(9, 15) as i32 };
    if let Some(stream) = t.zlib.as_ref().map(|z| z.compress(format, set, &[(plain, 0)])) {
        t.check_valid(format, &stream, plain);
    }
    let others: Vec<(usize, i32)> =
        (0..t.judges.len()).flat_map(|i| t.judges[i].levels.iter().map(move |&l| (i, l))).collect();
    if !others.is_empty() {
        let (i, level) = t.rng.pick(&others);
        let format = if t.judges[i].supports(format) { format } else { Format::Raw };
        // Some of them take minutes for more.
        let piece = &plain[..plain.len().min(300_000)];
        if let Some(stream) = t.judges[i].compress(format, level, piece) {
            t.check_valid(format, &stream, piece);
        }
    }
}

/// Compressed data that is in this file, or that looks like it. In random data, there is something every few KB that could be
/// the start of a zlib stream, but nearly always it ends with an error after a few bytes.
fn look_for_streams(t: &mut Tester, data: &[u8]) {
    let mut found: Vec<(Format, usize)> = Vec::new();
    for (i, w) in data.windows(4).enumerate() {
        match w {
            [0x1f, 0x8b, 8, 0..32] => found.push((Format::Gzip, i)),
            // A file in a zip archive, with method 8. Its name and more are between this header of 30 bytes and the data.
            [b'P', b'K', 3, 4] if data.len() >= i + 30 && data[i + 8..i + 10] == [8, 0] => {
                let size = |at| u16::from_le_bytes([data[i + at], data[i + at + 1]]) as usize;
                let start = i + 30 + size(26) + size(28);
                if start < data.len() {
                    found.push((Format::Raw, start));
                }
            }
            // The usual headers for zlib's levels, and a block type that exists
            [0x78, 0x01 | 0x5e | 0x9c | 0xda, b, _] if b & 6 != 6 => found.push((Format::Zlib, i)),
            _ => {}
        }
    }
    t.rng.shuffle(&mut found);
    let end = Instant::now() + Duration::from_secs(10);
    for (format, start) in found {
        if Instant::now() > end {
            break;
        }
        stream(t, format, &data[start..]);
    }
    if let Some(image) = png(data) {
        stream(t, Format::Zlib, &image);
    }
}

/// The compressed pixels of an image: a zlib stream in several chunks
fn png(data: &[u8]) -> Option<Vec<u8>> {
    let mut rest = data.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    let mut image = Vec::new();
    while let Some((size, more)) = rest.split_first_chunk::<4>() {
        let size = u32::from_be_bytes(*size) as usize;
        let (kind, content) = (more.get(..4)?, more.get(4..size.checked_add(4)?)?);
        if kind == b"IDAT" {
            image.extend(content);
        }
        rest = more.get(size + 8..)?;
    }
    Some(image)
}

/// Everyone has a look at it: this library with all sets of CPU features, zlib, and the decoder in tests/util/reference.rs.
fn stream(t: &mut Tester, format: Format, data: &[u8]) {
    // Nobody knows where it ends. Starting with a small part is fast, and tests what happens if something is missing.
    let (mut size, mut room) = (data.len().min(5000), 60_000);
    let v = loop {
        let v = t.check(format, &data[..size], room);
        match v.result {
            Err(Truncated) if size < data.len().min(MAX) => size = (8 * size).min(data.len()).min(MAX),
            Err(NoSpace) if room < MAX => room = (8 * room).min(MAX),
            _ => break v,
        }
    };
    let kind = match v.result {
        Ok(_) => 0,
        Err(NoSpace) => 1,
        Err(_) => 2,
    };
    DONE.with_borrow_mut(|d| d.streams[kind] += 1);
    let Ok(done) = v.result else { return };
    // The same with a bit of damage
    for _ in 0..3 {
        let mut damaged = data[..done.read].to_vec();
        let at = t.rng.below(damaged.len());
        match t.rng.below(4) {
            0 => damaged.truncate(at),
            1 => damaged[at] = t.rng.byte(),
            _ => damaged[at] ^= 1 << t.rng.below(8),
        }
        t.check(format, &damaged, done.written + 1000);
        DONE.with_borrow_mut(|d| d.damaged += 1);
    }
}
