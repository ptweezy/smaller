//! Tests of CRC-32 and Adler-32
use crate::util::check::Tester;
use crate::util::harness::{all_cases, random_cases, small};
use crate::util::memory::{Buffer, Place};
use crate::util::{data, subject};

/// The largest prime below 65536: both halves of an Adler-32 are less than this.
const ADLER: usize = 65521;
/// The largest one, and the largest number of 32 bits: zlib takes that, too.
const LARGEST: [u32; 2] = [(ADLER as u32 - 1) * 0x1_0001, !0];

/// Both checksums from these starting values on, by all variants of the code, with the data at each of these places
pub fn check(t: &mut Tester, b: &mut Buffer, crc: u32, adler: u32, data: &[u8], places: &[Place]) {
    let expected = t.sums((crc, adler), data);
    for &v in &t.variants {
        subject::limit_features(v);
        for &place in places {
            let p = b.at(place, data.len());
            p.copy_from_slice(data);
            let found = (subject::crc32(crc, p), subject::adler32(adler, p));
            let n = data.len();
            assert_eq!(found, expected, "CRC, Adler from {crc:#x}, {adler:#x}, {n} bytes, {place:?}, features {v:#x}");
        }
    }
    subject::limit_features(!0);
}
pub fn starts(t: &mut Tester) -> (u32, u32) {
    if t.rng.one_in(4) {
        return (0, 1);
    }
    let (a, b) = (t.rng.below(ADLER), t.rng.below(ADLER));
    (t.rng.next64() as u32, (b << 16 | a) as u32)
}

/// The start from which both sums of an Adler-32 are `target` after the data
fn start_for(t: &Tester, target: usize, data: &[u8]) -> u32 {
    let sums = t.sums((0, 0), data).1 as usize;
    let a = (target + ADLER - (sums & 0xffff)) % ADLER;
    let b = (target + 2 * ADLER - (sums >> 16) - data.len() % ADLER * a % ADLER) % ADLER;
    (b << 16 | a) as u32
}

#[test]
fn known_values() {
    assert_eq!(subject::crc32(0, b"123456789"), 0xcbf4_3926);
    assert_eq!(subject::adler32(1, b"Wikipedia"), 0x11e6_0398);
    assert_eq!((subject::crc32(0, b""), subject::adler32(1, b"")), (0, 1));
}

#[test]
fn every_length() {
    let mut places = vec![Place::End, Place::Start];
    places.extend((0..64).map(Place::Middle));
    all_cases(if small() { 300 } else { 2100 }, |t| {
        let (crc, adler) = starts(t);
        let mut data = vec![0; t.case as usize];
        t.rng.fill(&mut data);
        let places = if small() { &places[..1] } else { &places };
        let b = &mut Buffer::new(4096);
        check(t, b, crc, adler, &data, places);
        // Random sums hardly ever are exactly at the modulus, or just beside it.
        for target in [0, 1, ADLER - 1] {
            check(t, b, 0, start_for(t, target, &data), &data, &places[..1]);
        }
        // Bytes that are as different as possible, and the largest sums
        data.iter_mut().for_each(|x| *x = if *x < 128 { 0 } else { 255 });
        check(t, b, 0, LARGEST[0], &data, &places[..1]);
        data.fill(255);
        for &start in &LARGEST[..1 + !data.is_empty() as usize] {
            check(t, b, 0, start, &data, &places[..1]);
        }
    });
}

#[test]
fn large_sums() {
    // The sums of Adler-32 are as large as possible here. If they overflow, that is where. The code takes the remainder
    // after a chunk of some size, and maybe the last bytes, which don't fill a vector, are added before that.
    let chunks = [1024, 2032, 2048, 4096, 5504, 5552, 8192, 1 << 14, 1 << 15, 1 << 16, 1 << 17];
    let tails = [0, 1, 15, 16, 31, 32, 63, 64, 127, 128, 255, 256];
    let mut sizes: Vec<_> = (0..200).map(|i| (5552 / 2, 32 * i)).chain((1..=100).map(|i| (4096 * i, 0))).collect();
    sizes.extend(chunks.iter().flat_map(|&chunk| tails.map(|tail| (chunk, tail))));
    all_cases(sizes.len() as u64, |t| {
        let (chunk, tail) = sizes[t.case as usize];
        let n = chunk + tail;
        let b = &mut Buffer::new(n);
        check(t, b, 0, LARGEST[0], &vec![255; n], &[Place::End]);
        check(t, b, 0, LARGEST[1], &vec![255; n], &[Place::Middle(1)]);
        // Some code gives negative weights to a part of the bytes.
        let (start, period) = (t.rng.pick(&[1, LARGEST[0] >> 16, LARGEST[0] << 16]), 1 << t.rng.below(10));
        let mixed: Vec<u8> = (0..n).map(|i| if i & period == 0 { 0 } else { 255 }).collect();
        check(t, b, 0, start, &mixed, &[Place::End]);
        // Exactly at the modulus after a chunk, and at the end
        for part in [&mixed[..chunk], &mixed] {
            check(t, b, 0, start_for(t, 0, part), &mixed, &[Place::End]);
        }
    });
}

#[test]
fn random_data() {
    random_cases(600, |t| {
        let max = t.rng.pick(&[3000, 20_000, 100_000, 100_000, 1 << 20]);
        let n = t.rng.skewed(max);
        let data = data::any(&mut t.rng, n);
        let (crc, adler) = starts(t);
        let places = [Place::End, Place::Start, Place::Middle(t.rng.below(64))];
        check(t, &mut Buffer::new(n), crc, adler, &data, &places);
        // In pieces, the result is the same.
        let whole = (subject::crc32(crc, &data), subject::adler32(adler, &data));
        let (mut sums, mut rest) = ((crc, adler), &data[..]);
        while !rest.is_empty() {
            let (piece, others) = rest.split_at(1 + t.rng.skewed(rest.len() - 1));
            sums = (subject::crc32(sums.0, piece), subject::adler32(sums.1, piece));
            rest = others;
        }
        assert_eq!(sums, whole, "CRC, Adler in pieces");
    });
}
