//! Compares the checksums of anything with zlib's, also in pieces and with all variants of the code.
#![no_main]
use zmash_fuzz::util::check::Tester;
use zmash_fuzz::util::memory::{Buffer, Place};
use zmash_fuzz::util::rng::Rng;
use zmash_fuzz::util::subject::{adler32, crc32, limit_features};

zmash_fuzz::target!(fuzz);

fn fuzz(t: &mut Tester, input: &[u8]) {
    let Some((script, data)) = input.split_first_chunk::<8>() else { return };
    let mut r = Rng::scripted(script);
    // Large inputs are rare otherwise.
    let data = data.repeat(1 + r.skewed(100));
    // Sums overflow first from the largest numbers on. zlib also takes some that no Adler-32 can be.
    let any = (r.below(65521) << 16 | r.below(65521)) as u32;
    let adler = r.pick(&[any, 65520 << 16 | 65520, if data.is_empty() { 1 } else { !0 }]);
    let start = (r.next64() as u32, adler);
    let expected = t.sums(start, &data);
    let middle = Place::Middle(r.below(64));
    let place = r.pick(&[Place::Start, Place::End, middle]);
    let split = r.below(data.len() + 1);
    let mut b = Buffer::new(data.len());
    let p = b.at(place, data.len());
    p.copy_from_slice(&data);
    for &v in &t.variants {
        limit_features(v);
        assert_eq!((crc32(start.0, p), adler32(start.1, p)), expected, "features {v:#x}");
        let (x, y) = p.split_at(split);
        assert_eq!((crc32(crc32(start.0, x), y), adler32(adler32(start.1, x), y)), expected, "features {v:#x}");
    }
}
