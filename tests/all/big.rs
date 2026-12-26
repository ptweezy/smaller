//! More than 4 GB, where sizes and positions don't fit in 32 bits any more. Nearly all of it is the same megabyte of memory.
//! On 32-bit computers, it is only half a GB, which has more bits than that.
//!
//! Tests start in the order of their names. These take long, so they have one that makes them start among the first.
#![cfg(all(any(unix, windows), not(miri)))]
use crate::util::check::Tester;
use crate::util::harness::all_cases;
use crate::util::memory::Guarded;
use crate::util::random::{Filler, all_symbols};
use crate::util::rng::Rng;
use crate::util::stream::*;
use crate::util::subject::{self, Compressor, Decompressor, StreamCompressor, StreamDecompressor};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use zmash::{Decompressed, Flush, Format};

/// Pages can be as large as this.
const PAGE: usize = 1 << 16;
const MEGABYTE: usize = 1 << 20;
const IS_64_BIT: bool = usize::BITS == 64;
/// Streams are larger than this.
const LARGE: u64 = if IS_64_BIT { 1 << 32 } else { 1 << 29 };

/// A part of a stream. The sizes on both sides are multiples of PAGE.
struct Unit {
    input: Vec<u8>,
    output: Vec<u8>,
    /// Where its last block begins, if it has several
    last: usize,
}
impl Unit {
    /// A dynamic block and many stored ones behind this header
    fn of_blocks(r: &mut Rng, header: &[u8]) -> Unit {
        let c = all_symbols(r);
        let mut s = Stream::new();
        s.bytes.extend(header);
        s.begin(false, if c.fixed { 1 } else { 2 });
        if !c.fixed {
            s.header(r, &c);
        }
        // With 32 bits, the output may not be much larger than the input.
        let max = if IS_64_BIT { 200_000 } else { 50_000 };
        for _ in 0..4 {
            Filler::new(r, &c).fill(r, &mut s, 20_000, max);
        }
        // Each stored block has 5 bytes of header, and the rest of what is missing goes into them.
        let blocks = loop {
            let m = Match::new(r.range(3, 258), 1 + r.below(1000));
            s.matched(&c, m);
            let input = (s.pos() + c.litlen.len[EOB] as u64 + 3).div_ceil(8) as usize - 1;
            let missing = (s.out.len() + input.next_multiple_of(PAGE) - input) % PAGE;
            if missing.is_multiple_of(5) && (20..200).contains(&(missing / 5)) {
                break missing / 5;
            }
        };
        s.end(&c);
        let rest = MEGABYTE - s.out.len();
        let mut last = 0;
        for i in 0..blocks {
            let mut data = vec![0; rest / blocks + (i < rest % blocks) as usize];
            r.fill(&mut data);
            last = s.bytes.len();
            s.stored(false, 0, &data);
        }
        assert!(s.pos().is_multiple_of(8) && s.bytes.len().is_multiple_of(PAGE) && s.out.len() == MEGABYTE);
        Unit { input: s.bytes, output: s.out, last }
    }
}

/// A file that exists only as long as it is open, preferably in memory
fn temporary_file(content: &[u8]) -> std::fs::File {
    let shared = std::path::Path::new("/dev/shm");
    let folder = if shared.is_dir() { shared.into() } else { std::env::temp_dir() };
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let path = folder.join(format!("zmash-{}-{}", std::process::id(), COUNT.fetch_add(1, Relaxed)));
    let mut options = std::fs::File::options();
    options.create_new(true).read(true).write(true);
    #[cfg(windows)]
    // Its files can't be used any more once they are deleted, so this one has to know it from the beginning.
    std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x400_0000); // FILE_FLAG_DELETE_ON_CLOSE
    let mut f = options.open(&path).unwrap();
    #[cfg(not(windows))]
    std::fs::remove_file(&path).unwrap();
    f.write_all(content).unwrap();
    f
}

/// CRC-32 and Adler-32 of `first` and then `n` times `unit`
fn sums(t: &Tester, first: &[u8], unit: &[u8], n: usize) -> (u32, u32) {
    let (mut crc, adler) = t.sums((0, 1), first);
    // What the unit does to a CRC is linear.
    let of_0 = t.sums((0, 0), unit);
    let of_bits: Vec<u32> = (0..32).map(|i| t.sums((1 << i, 0), unit).0 ^ of_0.0).collect();
    let (mut a, mut b) = (adler as u64 & 0xffff, adler as u64 >> 16);
    for _ in 0..n {
        crc = (0..32).filter(|i| crc >> i & 1 != 0).fold(of_0.0, |c, i| c ^ of_bits[i]);
        b = (b + unit.len() as u64 * a + (of_0.1 >> 16) as u64) % 65521;
        a = (a + (of_0.1 & 0xffff) as u64) % 65521;
    }
    (crc, (b << 16 | a) as u32)
}

/// A stream whose middle part is there `n` times, and which has `n * unit.output.len()` more bytes of output than without it
struct Repeated {
    start: Unit,
    unit: Unit,
    n: usize,
    /// What comes behind that, with a bit of output of its own
    end: Unit,
}
impl Repeated {
    /// Decompresses it with these CPU features, and compares the results.
    fn check(&self, t: &Tester, format: Format, variant: u32) {
        let Repeated { start, unit, n, end } = self;
        let from = start.output.len();
        let size = from + n * unit.output.len() + end.output.len();
        let (crc, adler) = sums(t, &start.output, &unit.output, *n);
        let (crc, adler) = t.sums((crc, adler), &end.output);
        let trailer = match format {
            Format::Raw => vec![],
            Format::Zlib => adler.to_be_bytes().to_vec(),
            Format::Gzip => [crc.to_le_bytes(), (size as u32).to_le_bytes()].concat(),
        };

        let middle = start.input.len()..start.input.len() + n * unit.input.len();
        let all = middle.end + end.input.len() + trailer.len();
        let file = temporary_file(&unit.input);
        // SAFETY: nobody writes to what is there more than once.
        let mut input = unsafe { Guarded::with_file(all, Some(&file), unit.input.len(), middle.clone()) };
        let input = &mut input.bytes()[..all];
        input[..middle.start].copy_from_slice(&start.input);
        input[middle.end..].copy_from_slice(&[&end.input[..], &trailer].concat());

        let file = temporary_file(&unit.output);
        let middle = from..from + n * unit.output.len();
        // SAFETY: a decompressor only reads what it has written less than 64 KB before.
        let mut output = unsafe { Guarded::with_file(size, Some(&file), unit.output.len(), middle.clone()) };
        subject::limit_features(variant);
        let r = Decompressor::new().decompress(format, input, &mut output.bytes()[..size]);
        subject::limit_features(!0);
        assert_eq!(r, Ok(Decompressed { read: all, written: size }), "{format:?}, features {variant:#x}");
        let output = output.bytes();
        assert!(output[..from] == start.output, "wrong output at the start");
        assert!(output[middle.end - unit.output.len()..middle.end] == unit.output, "wrong output in the middle");
        assert!(output[middle.end..size] == end.output, "wrong output at the end");

        // The same in pieces, where nobody needs so much memory. All input is one piece.
        let Some(mut d) = StreamDecompressor::new(format) else { return };
        subject::limit_features(variant);
        let (mut rest, mut at) = (&input[..], 0);
        while let Some(chunk) = d.next_chunk(&mut rest).unwrap() {
            assert!(output[at..].starts_with(chunk), "wrong output behind byte {at} in pieces");
            at += chunk.len();
        }
        subject::limit_features(!0);
        assert_eq!((d.result(), rest.len(), at), (Ok(()), 0, size), "in pieces, {format:?}, features {variant:#x}");
    }
}

#[test]
fn many_blocks() {
    // Raw streams have nothing that these don't have.
    all_cases(2, |t| {
        // The newest code, or the oldest one
        let (format, header, variant): (_, &[u8], _) = match t.case {
            0 => (Format::Gzip, &[0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255], t.variants[0]),
            _ => (Format::Zlib, &[0x78, 0x01], *t.variants.last().unwrap()),
        };
        let start = Unit::of_blocks(&mut t.rng, header);
        let unit = Unit::of_blocks(&mut t.rng, &[]);
        // The same once more, but its last block is the last one.
        let mut end = Unit { input: unit.input.clone(), output: unit.output.clone(), last: unit.last };
        end.input[end.last] |= 1;
        let n = LARGE as usize / unit.input.len() + 9;
        Repeated { start, unit, n, end }.check(t, format, variant);
    });
}

#[test]
fn one_block() {
    // More than 2^32 bits of input in the same block, and as many bytes of output if it can have them
    all_cases(1, |t| {
        let r = &mut t.rng;
        let mut s = Stream::new();
        let c = if r.one_in(2) { Codes::fixed() } else { Codes::fixed().vary(r) };
        s.begin(true, if c.fixed { 1 } else { 2 });
        if !c.fixed {
            s.header(r, &c);
        }
        let mut parts = Vec::new();
        let (mut input, mut output) = (0, 0);
        for size in [100_000, 1_000_000] {
            while s.out.len() < output + size {
                literals_below_144(r, &mut s, &c, if IS_64_BIT { 3 } else { 30 });
                // Offsets stay in the same part, so that nothing depends on what is in front of it.
                let (len, offset) = (3 + r.skewed(100), 1 + r.skewed((s.out.len() - output).min(32768)));
                s.matched(&c, Match::new(len, offset));
            }
            fill_pages(r, &mut s, &c);
            parts.push(Unit { input: s.bytes[input..].to_vec(), output: s.out[output..].to_vec(), last: 0 });
            (input, output) = (s.bytes.len(), s.out.len());
        }
        let (unit, start) = (parts.pop().unwrap(), parts.pop().unwrap());
        s.end(&c);
        s.finish();
        let end = Unit { input: s.bytes[input..].to_vec(), output: vec![], last: 0 };
        let n = (LARGE as usize / unit.output.len()).max((1 << 29) / unit.input.len()) + 9;
        Repeated { start, unit, n, end }.check(t, Format::Raw, t.variants[0]);
    });
}

#[test]
fn checksums() {
    // Everything in a single call. Each process has one variant of the code.
    const MOST: usize = 12;
    all_cases(MOST as u64, |t| {
        assert!(t.variants.len() <= MOST);
        let Some(&variant) = t.variants.get(t.case as usize) else { return };
        let mut unit = vec![0; MEGABYTE];
        t.rng.fill(&mut unit);
        let n = LARGE as usize / MEGABYTE + 3;
        let file = temporary_file(&unit);
        // SAFETY: nobody writes to it.
        let mut input = unsafe { Guarded::with_file(n * MEGABYTE, Some(&file), MEGABYTE, 0..n * MEGABYTE) };
        let input = input.bytes();
        subject::limit_features(variant);
        let found = (subject::crc32(0, input), subject::adler32(1, input));
        subject::limit_features(!0);
        assert_eq!(found, sums(t, &[], &unit, n), "features {variant:#x}");
    });
}

/// Literals that have 8 bits in a static block. The others have 9.
fn literals_below_144(r: &mut Rng, s: &mut Stream, c: &Codes, count: usize) {
    for _ in 0..count {
        let b = r.below(144) as u8;
        s.literal(c, b);
    }
}

/// Goes on until the sizes of input and output are multiples of PAGE. The codes are those of a static block.
fn fill_pages(r: &mut Rng, s: &mut Stream, c: &Codes) {
    let long = Match::new(258, 1);
    let bits = |m: Match| {
        let extra = LENGTHS[m.len_sym - 257].1 + OFFSETS[m.offset_sym].1;
        (c.litlen.len[m.len_sym] + c.offset.len[m.offset_sym] + extra) as usize
    };
    let missing = PAGE - s.out.len() % PAGE;
    for pages in 0.. {
        let missing_bits = (pages + 1) * 8 * PAGE - s.pos() as usize % (8 * PAGE);
        // This many long matches, one of any length, and literals of 9 and of 8 bits
        for k in 0..300 {
            for len in 3..=258 {
                let m = Match::new(len, 1);
                let Some(rest) = missing_bits.checked_sub(k * bits(long) + bits(m)) else { continue };
                let nine = rest % 8;
                if rest >= 9 * nine && (k * 258 + len + rest / 8).abs_diff(missing) % PAGE == 0 {
                    (0..k).for_each(|_| s.matched(c, long));
                    s.matched(c, m);
                    (0..nine).for_each(|i| s.literal(c, 200 + i as u8));
                    literals_below_144(r, s, c, rest / 8 - nine);
                    assert!(s.out.len().is_multiple_of(PAGE) && s.pos().is_multiple_of(8 * PAGE as u64));
                    return;
                }
            }
        }
    }
}

/// A megabyte that compresses well
fn compressible(r: &mut Rng) -> Vec<u8> {
    let mut unit = Vec::new();
    while unit.len() < MEGABYTE {
        let (n, b) = (r.skewed(3000), r.byte());
        unit.extend((0..n).map(|i| if i % 50 < 40 { b } else { i as u8 }));
        // The encoder treats long runs of literals differently.
        if r.one_in(8) {
            let mut noise = vec![0; r.below(1000)];
            r.fill(&mut noise);
            unit.extend(noise);
        }
    }
    unit.truncate(MEGABYTE);
    unit
}

fn compress_with(t: &mut Tester, level: u32) {
    let unit = compressible(&mut t.rng);
    let n = LARGE as usize / MEGABYTE + 3;
    let size = n * MEGABYTE;
    let file = temporary_file(&unit);
    // SAFETY: nobody writes to it.
    let mut input = unsafe { Guarded::with_file(size, Some(&file), MEGABYTE, 0..size) };
    let mut c = Compressor::new(level).unwrap();
    let (crc, _) = sums(t, &[], &unit, n);
    let trailer = [crc.to_le_bytes(), (size as u32).to_le_bytes()].concat();

    let bound = subject::compress_bound(Format::Gzip, size);
    let large = bound.next_multiple_of(MEGABYTE);
    let file = temporary_file(&unit);
    let repeated = if level == 0 { MEGABYTE..large - 2 * MEGABYTE } else { 0..0 };
    // SAFETY: a compressor writes the output from start to end, and only reads the last few bytes of what it has written.
    let mut output = unsafe { Guarded::with_file(large, Some(&file), MEGABYTE, repeated) };
    let packed = c.compress(Format::Gzip, input.bytes(), &mut output.bytes()[..bound]).expect("the bound is too small");
    assert!(packed <= bound, "level {level}: {packed} bytes, but the bound is {bound}");
    let packed = &output.bytes()[..packed];
    assert!(packed.ends_with(&trailer), "level {level}: another checksum or size at the end");
    if level > 0 {
        // SAFETY: a decompressor only reads what it has written less than 64 KB before.
        let mut back = unsafe { Guarded::with_file(size, Some(&file), MEGABYTE, 0..size) };
        let r = Decompressor::new().decompress(Format::Gzip, packed, back.bytes());
        assert_eq!(r, Ok(Decompressed { read: packed.len(), written: size }), "level {level}");
    }
}

/// The same in pieces of a megabyte
fn compress_in_pieces(t: &mut Tester, level: u32) {
    let Some(mut c) = StreamCompressor::new(level, Format::Gzip) else { return };
    let unit = compressible(&mut t.rng);
    let (n, mut packed, mut len) = (4096 + 3_usize, Vec::new(), 0);
    for i in 1..=n {
        let mut rest = &unit[..];
        while let Some(chunk) = c.next_chunk(&mut rest, if i == n { Flush::Finish } else { Flush::None }) {
            if !IS_64_BIT {
                // There isn't enough room for all of it. The end is enough for the trailer.
                packed.drain(..packed.len().saturating_sub(8));
            }
            packed.extend(chunk);
            len += chunk.len() as u64;
        }
    }
    let (size, (crc, _)) = (n.wrapping_mul(MEGABYTE), sums(t, &[], &unit, n));
    let trailer = [crc.to_le_bytes(), (size as u32).to_le_bytes()].concat();
    assert!(packed.ends_with(&trailer), "level {level}: another checksum or size at the end");
    // With 32 bits, there's no room to decompress it to.
    if size / MEGABYTE == n {
        let file = temporary_file(&unit);
        // SAFETY: a decompressor only reads what it has written less than 64 KB before.
        let mut back = unsafe { Guarded::with_file(size, Some(&file), MEGABYTE, 0..size) };
        let r = Decompressor::new().decompress(Format::Gzip, &packed, back.bytes());
        assert_eq!(r, Ok(Decompressed { read: packed.len(), written: size }), "level {level}");
    }
    // The matches of all segments are as good as those of the first ones.
    let mut c = Compressor::new(level).unwrap();
    let (few, mut out) = (unit.repeat(3), vec![0; 4 * MEGABYTE]);
    let most = c.compress(Format::Gzip, &few, &mut out).unwrap() as u64 / 3 * n as u64;
    assert!(len < most + most / 50, "level {level}: {len} bytes instead of {most}");
}

#[test]
fn compress_pieces() {
    all_cases(1, |t| compress_in_pieces(t, *subject::levels().start() + 1));
}
#[test]
#[ignore = "takes long"]
fn compress_pieces_all_levels() {
    all_cases(subject::levels().count() as u64 - 1, |t| compress_in_pieces(t, t.case as u32 + 1));
}

#[test]
fn compress() {
    all_cases(subject::levels().count().min(2) as u64, |t| compress_with(t, t.case as u32));
}
#[test]
#[ignore = "takes long"]
fn compress_all_levels() {
    all_cases(subject::levels().count() as u64, |t| compress_with(t, t.case as u32));
}
