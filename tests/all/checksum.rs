//! Tests of CRC-32 and Adler-32
use crate::util::check::Tester;
use crate::util::harness::{all_cases, random_cases, small};
use crate::util::memory::{Buffer, Place};
use crate::util::{data, subject};

/// The largest prime below 65536: both halves of an Adler-32 are less than this.
const ADLER: usize = 65521;

/// Both checksums from these starting values on, by all variants of the code, with the data at each of these places
fn check(t: &mut Tester, b: &mut Buffer, crc: u32, adler: u32, data: &[u8], places: &[Place]) {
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
fn starts(t: &mut Tester) -> (u32, u32) {
    if t.rng.one_in(4) {
        return (0, 1);
    }
    let (a, b) = (t.rng.below(ADLER), t.rng.below(ADLER));
    (t.rng.next64() as u32, (b << 16 | a) as u32)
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
        check(t, &mut Buffer::new(4096), crc, adler, &data, places);
    });
}

#[test]
fn large_sums() {
    // The sums of Adler-32 are as large as possible here. If they overflow, that is where.
    all_cases(300, |t| {
        let top = ADLER as u32 - 1;
        let n = match t.case as usize {
            n @ 0..200 => 5552 / 2 + 32 * n,
            n => 4096 * (n - 199),
        };
        let start = t.rng.pick(&[top << 16 | top, 1, top, top << 16]);
        check(t, &mut Buffer::new(n), 0, start, &vec![255; n], &[Place::End, Place::Middle(1)]);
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
