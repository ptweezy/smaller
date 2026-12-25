//! Compression in pieces: how to cut them, where the flushes are, and what has to be true then
use super::check::Tester;
use super::memory::{Buffer, Place};
use super::reference;
use super::rng::Rng;
use super::subject::StreamCompressor;
use zmash::DecompressError::Truncated;
use zmash::{Flush, Format, Status};

/// The largest pieces on both sides. Small ones are as common as large ones.
#[derive(Clone, Copy, Debug)]
pub struct Cuts {
    pub input: usize,
    pub output: usize,
    /// One of so many pieces of input has a flush behind it. 0 = none
    pub flush: usize,
}
impl Cuts {
    /// For `size` bytes, so that there aren't too many pieces
    pub fn random(r: &mut Rng, size: usize) -> Cuts {
        let mut piece = || size / (1 + r.skewed(200)) * 2 + 1;
        let (input, output) = (piece(), piece());
        Cuts { input, output, flush: r.pick(&[0, 1, 3, 20]) }
    }
}

/// What came out, and the flushes: which one it is, and how much of the input and of the output was in front of it
pub struct Packed {
    pub bytes: Vec<u8>,
    pub flushes: Vec<(Flush, usize, usize)>,
}

/// Compresses in pieces, and checks that each call does what the documentation promises.
pub fn compress(c: &mut StreamCompressor, r: &mut Rng, cuts: Cuts, plain: &[u8]) -> Packed {
    let (mut packed, mut read) = (Packed { bytes: Vec::new(), flushes: Vec::new() }, 0);
    let (mut input, mut output) = (Buffer::new(cuts.input), Buffer::new(cuts.output.max(200)));
    loop {
        let n = r.skewed(cuts.input + 1).min(plain.len() - read);
        let piece = &plain[read..read + n];
        read += n;
        // The end can come with the last bytes or behind them.
        let flush = match read == plain.len() && (n == 0 || r.one_in(2)) {
            true => Flush::Finish,
            false if cuts.flush != 0 && r.one_in(cuts.flush) => r.pick(&[Flush::Sync, Flush::Sync, Flush::Full]),
            false => Flush::None,
        };
        let from = input.at(if r.one_in(4) { Place::Start } else { Place::End }, n);
        from.copy_from_slice(piece);
        let mut rest = &from[..];
        if r.one_in(4) {
            while let Some(chunk) = c.next_chunk(&mut rest, flush) {
                assert!(!chunk.is_empty(), "an empty chunk");
                packed.bytes.extend(chunk);
            }
            assert!(rest.is_empty(), "there are no more chunks, but some of the input is left");
        } else {
            loop {
                let bound = c.compress_bound(rest.len());
                let room = if bound <= cuts.output && r.one_in(4) { bound } else { r.skewed(cuts.output + 1) };
                let p = c.compress(rest, output.at(if r.one_in(4) { Place::Start } else { Place::End }, room), flush);
                assert!(p.read <= rest.len() && p.written <= room, "{p:?} with {} bytes, room for {room}", rest.len());
                assert!(output.intact(), "something was written outside of the output");
                assert!(room < bound || p.status != Status::NeedsOutput, "the bound of {bound} bytes was too small");
                packed.bytes.extend(&output.now()[..p.written]);
                rest = &rest[p.read..];
                match p.status {
                    Status::NeedsOutput => assert_eq!(p.written, room, "it needs more room, but hasn't used all of it"),
                    end => {
                        assert_eq!(end == Status::Done, flush == Flush::Finish);
                        assert!(rest.is_empty(), "it has read only {} bytes of {n}", n - rest.len());
                        break;
                    }
                }
            }
        }
        assert!(input.intact() && input.now() == piece, "the input has changed");
        if flush == Flush::Finish {
            return packed;
        }
        if flush != Flush::None {
            packed.flushes.push((flush, read, packed.bytes.len()));
            // Once more, there is nothing left to do.
            if r.one_in(2) {
                assert!(c.next_chunk(&mut &[][..], flush).is_none(), "the second flush writes something");
            }
        }
    }
}

/// Compresses this in random pieces with random flushes, and has the result decoded by everyone, also the parts of it that
/// flushes promise something about. `whole` is what one call makes.
pub fn check(t: &mut Tester, format: Format, level: u32, plain: &[u8], whole: &[u8]) {
    let Some(mut c) = StreamCompressor::new(level, format) else { return };
    let cuts = Cuts::random(&mut t.rng, plain.len());
    let packed = compress(&mut c, &mut t.rng, cuts, plain);
    let what = format!("level {level}, {format:?}, {cuts:?}");
    if plain.len() <= SEGMENT && packed.flushes.is_empty() {
        assert!(packed.bytes == whole, "{what}: not the same as in one go");
    }
    t.check(format, &packed.bytes, plain.len());
    check_flushes(t, format, plain, &packed, &what);
}
/// Up to this size, it makes no difference whether there are pieces.
const SEGMENT: usize = 1 << 16;

/// Everything has to come out, for the whole stream and at a flush, and decompression has to be able to start at a full one.
pub fn check_flushes(t: &mut Tester, format: Format, plain: &[u8], packed: &Packed, what: &str) {
    let v = reference::decompress(format, &packed.bytes, plain.len());
    assert!(v.result.is_ok_and(|done| done.read == packed.bytes.len()) && v.output == plain, "{what}: {:?}", v.result);
    // The reference decoder is slow.
    for _ in 0..3.min(packed.flushes.len()) {
        let (flush, from, at) = t.rng.pick(&packed.flushes);
        let (before, after) = packed.bytes.split_at(at);
        assert!(before.ends_with(&[0, 0, 0xff, 0xff]), "{what}: {flush:?} at {from} without a marker");
        let v = reference::decompress(format, before, plain.len());
        assert!(v.result == Err(Truncated) && v.output == plain[..from], "{what}: not everything is there at {from}");
        if flush == Flush::Full {
            let v = reference::decompress(Format::Raw, after, plain.len());
            assert!(v.result.is_ok() && v.output == plain[from..], "{what}: nobody can start at {from}");
        }
    }
}
