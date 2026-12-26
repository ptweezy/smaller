//! Decompression in pieces: how to cut them, and what has to come out of each
use super::memory::{Buffer, Place};
use super::reference::Verdict;
use super::rng::Rng;
use super::subject::StreamDecompressor;
use std::ops::Range;
use zmash::DecompressError::{BadData, NoSpace, Truncated};
use zmash::Status;

/// The sizes of the pieces that the input or the room for output comes in
#[derive(Clone, Copy, Debug)]
pub enum Cuts {
    /// Everything at once
    Whole,
    /// One of this size, and then the rest
    Once(usize),
    /// All of this size
    Every(usize),
    /// Up to this size, or empty. Small ones are as common as large ones.
    Random(usize),
}

impl Cuts {
    /// For `size` bytes, so that there aren't too many pieces
    pub fn random(r: &mut Rng, size: usize) -> Cuts {
        let most = if r.one_in(20) { 20_000 } else { 200 };
        let piece = size / (1 + r.skewed(most)) + 1;
        match r.below(8) {
            0 => Cuts::Whole,
            1 | 2 => Cuts::Once(r.below(size + 1)),
            3 | 4 => Cuts::Every(piece),
            _ => Cuts::Random(2 * piece),
        }
    }
    /// The next piece, if there are `left` bytes in all
    fn next(self, r: &mut Rng, is_first: bool, left: usize) -> usize {
        left.min(match self {
            Cuts::Once(n) if is_first => n,
            Cuts::Whole | Cuts::Once(_) => left,
            Cuts::Every(n) => n,
            Cuts::Random(n) => r.skewed(n + 1),
        })
    }
}

/// The buffer of one side, with a piece of what this side has in all
struct Side<'a> {
    buffer: &'a mut Buffer,
    cuts: Cuts,
    piece: Range<usize>,
    is_first: bool,
}

impl<'a> Side<'a> {
    fn new(buffer: &'a mut Buffer, cuts: Cuts) -> Side<'a> {
        Side { buffer, cuts, piece: 0..0, is_first: true }
    }

    /// Moves on to this position, with so many bytes left behind it. `fill` puts the bytes of a new piece into the buffer.
    ///
    /// What the last call hasn't used of a large piece most often stays where it is. If the other side has thousands of small pieces,
    /// it would take minutes to copy it for each of them.
    fn go_on(&mut self, r: &mut Rng, at: usize, left: usize, fill: impl FnOnce(Range<usize>, &mut [u8])) {
        let unused = self.piece.end - at;
        if unused < 1000 || r.one_in(unused / 500) {
            let n = self.cuts.next(r, self.is_first, left);
            (self.piece, self.is_first) = (at..at + n, false);
            fill(at..at + n, self.buffer.at(if r.one_in(4) { Place::Start } else { Place::End }, n));
        }
    }
    /// The piece from there on
    fn from(&mut self, at: usize) -> &mut [u8] {
        &mut self.buffer.now()[at - self.piece.start..]
    }
}

/// Decompresses in pieces, and checks that each call does what the documentation promises, and that all of them together do
/// the same as one: `v`, for this much room.
pub fn check(
    d: &mut StreamDecompressor,
    r: &mut Rng,
    [input, output]: [&mut Buffer; 2],
    cuts: [Cuts; 2],
    stream: &[u8],
    room: usize,
    v: &Verdict,
) {
    let (mut from, mut to) = (Side::new(input, cuts[0]), Side::new(output, cuts[1]));
    let (mut read, mut written) = (0, 0);
    let end = loop {
        from.go_on(r, read, stream.len() - read, |range, bytes| bytes.copy_from_slice(&stream[range]));
        to.go_on(r, written, room - written, |range, bytes| {
            // Whatever isn't written is wrong for sure.
            let expected = v.output.get(range.start..).unwrap_or(&[]);
            bytes.iter_mut().zip(expected).for_each(|(o, e)| *o = !e);
        });
        let (input, output) = (from.from(read), to.from(written));
        let (n, m) = (input.len(), output.len());
        let p = match d.decompress(input, output) {
            Ok(p) => p,
            Err(e) => break Err(e),
        };
        let expected = v.output.get(written..).unwrap_or(&[]);
        let same = output[..p.written].iter().zip(expected).position(|(a, b)| a != b);
        assert_eq!(same.map(|at| written + at), None, "the first wrong byte of the output in pieces");
        // What has changed by mistake is most likely near by. If both looked at all of a large piece each time, that would take minutes.
        let [near, near_in] = [m, n].map(|size| if r.one_in(1 + size / 1000) { size } else { 1000 });
        let mut behind = output[p.written..].iter().zip(expected.get(p.written..).unwrap_or(&[])).take(near);
        assert!(behind.all(|(&o, &e)| o == !e), "something behind the written bytes has changed");
        assert!(to.buffer.intact(), "something was written outside of the output");
        let near = n.min(p.read + near_in);
        assert!(input[..near] == stream[read..][..near] && from.buffer.intact(), "the input has changed");
        read += p.read;
        written += p.written;
        match p.status {
            Status::Done => break Ok(()),
            Status::NeedsInput => {
                assert_eq!(p.read, n, "it needs more input, but hasn't read all that there was");
                assert_eq!(d.result(), Err(Truncated));
                if read == stream.len() {
                    break Err(Truncated);
                }
            }
            Status::NeedsOutput => {
                assert_eq!(d.result(), if p.written == m { d.result() } else { Err(BadData) });
                assert!(d.result() != Err(Truncated) && d.result().is_err());
                // Without any room, there can't be a doubt.
                if room == written && m == 0 {
                    break Err(NoSpace);
                }
            }
        }
    };
    let result = if v.output.len() > room { Err(NoSpace) } else { v.result };
    assert_eq!(end, result.map(|_| ()), "in pieces, after {read} bytes of input and {written} of output");
    assert_eq!(d.result(), end);
    match result {
        Ok(done) => assert_eq!((read, written), (done.read, done.written), "bytes read and written in pieces"),
        Err(NoSpace) => assert_eq!(written, room, "bytes written before the room is used up"),
        Err(_) if v.only_error => {}
        // Everything that the input allows has come out.
        Err(_) => assert_eq!(written, v.output.len(), "bytes written in front of the error"),
    }
    if end != Err(Truncated) && end != Err(NoSpace) {
        // Now it stays where it is, whatever comes.
        for _ in 0..2 {
            let (n, m) = (r.skewed(100), r.skewed(100));
            let input = from.buffer.at(Place::End, n);
            r.fill(input);
            match (d.decompress(input, to.buffer.at(Place::End, m)), end) {
                (Ok(p), Ok(())) => assert_eq!((p.read, p.written, p.status), (0, 0, Status::Done)),
                (again, _) => assert_eq!(again.map(|_| ()), end, "after the end"),
            }
            assert_eq!(d.next_chunk(&mut &input[..]).map(|chunk| chunk.is_none()), end.map(|()| true));
        }
    }
}

/// The same with the function that doesn't copy the output. There is no room that could be too small.
pub fn check_chunks(
    d: &mut StreamDecompressor,
    r: &mut Rng,
    input: &mut Buffer,
    cuts: Cuts,
    stream: &[u8],
    v: &Verdict,
) {
    let (mut read, mut written, mut is_first) = (0, 0, true);
    let end = loop {
        let n = cuts.next(r, is_first, stream.len() - read);
        is_first = false;
        let from = input.at(if r.one_in(4) { Place::Start } else { Place::End }, n);
        from.copy_from_slice(&stream[read..read + n]);
        let mut rest = &from[..];
        let end = loop {
            match d.next_chunk(&mut rest) {
                Ok(Some(chunk)) => {
                    assert!(!chunk.is_empty(), "an empty chunk");
                    let same = v.only_error || v.output[written..].starts_with(chunk);
                    assert!(same, "wrong output behind byte {written} in chunks");
                    written += chunk.len();
                }
                Ok(None) => break d.result(),
                Err(e) => break Err(e),
            }
        };
        read += n - rest.len();
        if end != Err(Truncated) {
            break end;
        }
        assert!(rest.is_empty(), "it needs more input, but hasn't read all that there was");
        if read == stream.len() {
            break end;
        }
    };
    assert_eq!(end, v.result.map(|_| ()), "in chunks, after {read} bytes of input and {written} of output");
    assert!(v.only_error || written == v.output.len(), "{written} bytes written in chunks");
    if let Ok(done) = v.result {
        assert_eq!(read, done.read, "bytes read in chunks");
    }
}
