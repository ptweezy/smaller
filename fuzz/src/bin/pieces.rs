//! Decompresses anything in pieces, with all variants of the code, and compares the results with zlib's. The first bytes also
//! say how large the pieces are, on both sides.
#![no_main]
use zmash_fuzz::util::check::Tester;
use zmash_fuzz::util::pieces::Cuts;
use zmash_fuzz::util::rng::Rng;

zmash_fuzz::target!(fuzz);

/// So many bytes decide about the pieces. If there are more pieces, the sizes of the others depend on nothing but these.
const SCRIPT: usize = 24;

fn fuzz(t: &mut Tester, data: &[u8]) {
    let Some((script, data)) = data.split_at_checked(SCRIPT) else { return };
    let Some((format, stream, more)) = zmash_fuzz::stream(data) else { return };
    let v = t.judge(format, &stream, 1 << 20);
    let n = v.output.len();
    let r = &mut Rng::scripted(script);
    let cuts = [stream.len(), n].map(|n| Cuts::random(r, n));
    if r.one_in(4) {
        t.forget_streams(); // New ones have less memory at first.
    }
    t.choose_places(&script[8..]);
    t.check_in_pieces(format, &stream, 1 << 20, &v, cuts);
    if more < n {
        let v = t.judge(format, &stream, n - more);
        t.check_in_pieces(format, &stream, n - more, &v, cuts);
    }
}
