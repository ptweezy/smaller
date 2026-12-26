//! Compresses anything in pieces with every level, and has the result decoded by everyone. The first bytes say which level and
//! format it is, how large the pieces are on both sides, and where the flushes are.
#![no_main]
use zmash_fuzz::util::check::{FORMATS, Tester};
use zmash_fuzz::util::flushes::{Cuts, check_flushes, compress};
use zmash_fuzz::util::rng::Rng;
use zmash_fuzz::util::subject::{self, StreamCompressor};

zmash_fuzz::target!(fuzz);

/// So many bytes decide about the pieces. If there are more pieces, all others depend on nothing but these.
const SCRIPT: usize = 32;

fn fuzz(t: &mut Tester, input: &[u8]) {
    let Some(([level, kind, script @ ..], rest)) = input.split_first_chunk::<{ SCRIPT + 2 }>() else { return };
    let levels = subject::levels();
    let level = levels.start() + *level as u32 % (levels.end() - levels.start() + 1);
    let format = FORMATS[*kind as usize % 3];
    // Copies of it, so that there is more than what fits into one segment
    let plain = rest.repeat(if kind / 3 % 8 == 0 { 40 } else { 1 + *kind as usize / 3 % 4 });
    let Some(mut c) = StreamCompressor::new(level, format) else { return };
    let r = &mut Rng::scripted(script);
    let mut cuts = Cuts::random(r, plain.len());
    cuts.flush = [0, 1, 2, 10][*kind as usize / 64];
    let packed = compress(&mut c, r, cuts, &plain);
    let v = t.check(format, &packed.bytes, plain.len());
    check_flushes(t, format, &plain, &packed, &v, &format!("level {level}, {format:?}, {cuts:?}"));
}
