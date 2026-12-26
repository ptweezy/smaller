//! Compression in pieces: how to cut them, where the flushes are, and what has to be true then
use super::check::Tester;
use super::memory::{Buffer, Place};
use super::reference::{self, Verdict};
use super::rng::Rng;
use super::subject::{self, StreamCompressor};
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

/// The ends of up to `most` messages with up to `longest` bytes each, behind the first `from` bytes of `plain`. A quarter of them is next
/// to a multiple of 16 KB, where compressors may have the start of their window or of a batch, and often the first one is about as long as
/// the window.
///
/// A match finder may look at bytes behind the end of a message before the next one is there. If those are zeros, then a match can go on
/// in them, although the next message begins with something else. So around many of these places, and where a window could begin again,
/// `plain` changes: there are short runs of zeros on one side or on both, with other bytes between them, or what is in front of the end
/// is also somewhere else, with zeros behind it.
pub fn cut(r: &mut Rng, plain: &mut [u8], from: usize, longest: usize, most: usize) -> Vec<usize> {
    const WINDOW: usize = 32768;
    let size = plain.len();
    let first = r.pick(&[0, from, from.saturating_sub(WINDOW)]);
    let (mut ends, mut at) = (vec![], from);
    if r.one_in(3) && size - first > WINDOW + 8 {
        at = at.max(first + r.range(WINDOW - 8, WINDOW + 8));
        ends.push(at);
    }
    while at < size && ends.len() < most {
        let border = first + (at - first + r.below(3) * WINDOW / 2).next_multiple_of(WINDOW / 2);
        let to = match r.below(8) {
            0 => border + r.below(9),
            1 => border + 16 - r.below(33).min(border + 16 - at),
            _ => at + 1 + r.skewed(longest),
        };
        at = to.clamp(at, size);
        ends.push(at);
    }
    let one_of = r.pick(&[1, 1, 1, 4, 30]);
    // What is between zeros, if it's always the same
    let same = if r.one_in(2) { Some(1 + r.below(255) as u8) } else { None };
    let windows = [0, WINDOW, 2 * WINDOW, 4 * WINDOW].map(|place| (first + place).min(size));
    for place in windows.into_iter().chain(ends.iter().copied()).filter(|&place| place >= from) {
        if !r.one_in(one_of) {
            continue;
        }
        let mut len = || 1 + if r.one_in(3) { r.skewed(300) } else { r.below(9) };
        let [mut before, mut zeros, behind] = [len(), len(), len()];
        if r.one_in(2) {
            before = r.range(1, 6);
            zeros = r.range(1, 7 - before);
        }
        let next = size.min(place + r.pick(&[0, 0, 0, 1, 2, 3, 4]));
        let to = size.min(next + if r.one_in(4) { 0 } else { 7 + behind });
        // Behind a match, they look at every place.
        if r.one_in(2) && place - from > 400 {
            plain[place - before - 20..place - before].fill(r.byte());
        }
        let room = (place - from).saturating_sub(2 * before + zeros);
        if r.one_in(3) {
            plain[place - before.min(place - from)..place].fill(0);
        } else if room > 0 {
            let old = place - before - zeros - r.skewed(room.min(WINDOW));
            plain.copy_within(place - before..place, old - before);
            plain[old..old + zeros].fill(0);
        }
        plain[place..next].fill_with(|| same.unwrap_or(1 + r.below(255) as u8));
        plain[next..to].fill(0);
    }
    ends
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
    let mut cuts = Cuts::random(&mut t.rng, plain.len());
    cuts.flush *= subject::less(level);
    let packed = compress(&mut c, &mut t.rng, cuts, plain);
    let what = format!("level {level}, {format:?}, {cuts:?}");
    if plain.len() <= SEGMENT && packed.flushes.is_empty() {
        assert!(packed.bytes == whole, "{what}: not the same as in one go");
    }
    let v = t.check(format, &packed.bytes, plain.len());
    check_flushes(t, format, plain, &packed, &v, &what);
}
/// Up to this size, it makes no difference whether there are pieces.
const SEGMENT: usize = 1 << 16;

/// Everything has to come out, for the whole stream (`v`) and at a flush, and decompression has to be able to start at a full one.
pub fn check_flushes(t: &mut Tester, format: Format, plain: &[u8], packed: &Packed, v: &Verdict, what: &str) {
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
