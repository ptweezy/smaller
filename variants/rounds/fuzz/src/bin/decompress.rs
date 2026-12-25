//! Decompresses anything, with all variants of the code, and compares the results with zlib's.
//!
//! The first byte says what the others are: a stream in one of the three formats, or what a generator of streams makes its
//! decisions with.
#![no_main]
use zmash::Format;
use zmash_fuzz::util::check::{FORMATS, Tester};
use zmash_fuzz::util::random::{self, MISTAKES};
use zmash_fuzz::util::rng::Rng;

zmash_fuzz::target!(fuzz);

fn fuzz(t: &mut Tester, data: &[u8]) {
    let Some((&kind, data)) = data.split_first() else { return };
    let (kind, more) = (kind % 8, kind / 8);
    if kind < 3 {
        return stream(t, FORMATS[kind as usize], data, more);
    }
    let mut r = Rng::scripted(data);
    let r = &mut r;
    // Large streams take long, and most of what there is to find needs only small ones.
    let max = r.pick(&[100, 300, 300, 1000, 1000, 3000, 10_000, 30_000]);
    let mut s = match kind {
        3 => {
            let mistake = r.pick(&MISTAKES);
            random::invalid(r, mistake, max)
        }
        4 => random::fake_ends(r, 2),
        // Some of the code only runs if there is much to do.
        5 => random::uneven(r, 100_000),
        _ => random::valid(r, max),
    };
    for _ in 0..r.skewed(5) {
        // Damage near something interesting
        let mark = if s.marks.is_empty() { 0 } else { r.pick(&s.marks) } as usize;
        let bit = (mark + r.skewed(300)) % (8 * s.bytes.len());
        s.bytes[bit / 8] ^= 1 << (bit % 8);
    }
    if r.one_in(4) {
        let n = r.below(s.bytes.len() + 1);
        s.bytes.truncate(n);
    }
    stream(t, Format::Raw, &s.bytes, more);
}

/// With plenty of room, and then with just enough, or with a bit less or more
fn stream(t: &mut Tester, format: Format, stream: &[u8], more: u8) {
    let n = t.check(format, stream, 1 << 20).output.len();
    let more = more as usize;
    let room = [n, n.saturating_sub(more), n + 12 * more][more % 3];
    t.check(format, stream, room);
}
