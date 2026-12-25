//! Compresses anything with every level, and has the result decoded by everyone.
//!
//! The first byte is the level, the second one says what the others are: the data itself, or what a generator makes its
//! decisions with.
#![no_main]
use zmash_fuzz::util::check::{FORMATS, Tester};
use zmash_fuzz::util::memory::{Buffer, Place};
use zmash_fuzz::util::rng::Rng;
use zmash_fuzz::util::subject::{self, Compressor};
use zmash_fuzz::util::{data, random};

zmash_fuzz::target!(fuzz);

fn fuzz(t: &mut Tester, input: &[u8]) {
    let [level, kind, rest @ ..] = input else { return };
    let levels = subject::levels();
    let level = levels.start() + *level as u32 % (levels.end() - levels.start() + 1);
    let format = FORMATS[*kind as usize % 3];
    let mut r = Rng::scripted(rest);
    let plain = match kind / 3 % 4 {
        0 => {
            let kind = r.below(data::NUM_KINDS);
            let n = r.skewed(300_000);
            data::make(&mut r, kind, n)
        }
        1 => random::valid(&mut r, 100_000).out,
        // The same again, so that there is something to find
        2 => [rest, rest, rest].concat(),
        _ => rest.to_vec(),
    };
    let bound = subject::compress_bound(format, plain.len());
    let (mut input, mut output) = (Buffer::new(plain.len()), Buffer::new(bound));
    let input = input.at(Place::End, plain.len());
    input.copy_from_slice(&plain);
    let mut c = Compressor::new(level).unwrap();
    let n = c.compress(format, input, output.at(Place::End, bound)).expect("the bound is too small");
    let packed = output.now()[..n].to_vec();
    t.check_valid(format, &packed, &plain);
    t.check_judges(format, &packed, &plain);
    // The same compressor again, in just enough room, and in too little
    assert_eq!(c.compress(format, input, output.at(Place::End, n)), Some(n), "another size");
    assert!(output.now() == packed && output.intact(), "another result");
    let room = r.below(n);
    assert_eq!(c.compress(format, input, output.at(Place::End, room)), None);
    assert!(output.intact());
}
