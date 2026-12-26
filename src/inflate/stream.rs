//! Decompression in pieces: what has to stay between two calls
//!
//! Both sides have a buffer of our own. A piece of the input goes behind what the last one has left: a symbol or a header that wasn't
//! there as a whole. The output is made in a window that always has the last 32 KB, which matches can go back to. So a match is
//! never cut, and the decoder doesn't notice where the caller's pieces end. When a buffer is full, what is still needed moves to the front.
//!
//! The decoder uses the input up to the last complete symbol, whether the caller has room for the output or not.
use super::*;

/// Decompresses streams that come in pieces, or that are too large for memory. The pieces can have any size, also 0, on both
/// sides.
///
/// Everything that the input stands for comes out as soon as there is room for it. This one doesn't copy it, but lends it to
/// the caller:
///
#[cfg_attr(feature = "std", doc = "```")]
#[cfg_attr(not(feature = "std"), doc = "```ignore")]
/// use std::io::{Read, Result, Write};
/// use zmash::{Format, StreamDecompressor};
///
/// fn unpack(mut from: impl Read, mut to: impl Write) -> Result<()> {
///     let mut d = StreamDecompressor::new(Format::Gzip);
///     let mut buffer = [0; 16384];
///     loop {
///         let n = from.read(&mut buffer)?;
///         if n == 0 {
///             return Ok(d.result()?); // an error if the input ends before the stream does
///         }
///         let mut input = &buffer[..n];
///         while let Some(chunk) = d.next_chunk(&mut input)? {
///             to.write_all(chunk)?;
///         }
///     }
/// }
/// # let text = "This is a test. This is only a test. ".repeat(1000).into_bytes();
/// # let packed = zmash::Compressor::new(1).unwrap().compress_to_vec(Format::Gzip, &text);
/// # let mut out = Vec::new();
/// # unpack(&packed[..], &mut out).unwrap();
/// # assert!(out == text);
/// # assert_eq!(unpack(&packed[..50], &mut out).unwrap_err().kind(), std::io::ErrorKind::UnexpectedEof);
/// ```
///
/// With buffers of the caller's, [`decompress`](Self::decompress) says how much of them it has used, and what the next call
/// needs:
///
/// ```
/// use zmash::{DecompressError, Format, Status, StreamDecompressor};
///
/// fn unpack(packed: &[u8]) -> Result<Vec<u8>, DecompressError> {
///     let mut d = StreamDecompressor::new(Format::Zlib);
///     let (mut at, mut text, mut buffer) = (0, Vec::new(), [0; 1000]);
///     loop {
///         let p = d.decompress(&packed[at..], &mut buffer)?;
///         at += p.read;
///         text.extend(&buffer[..p.written]);
///         match p.status {
///             Status::NeedsInput => return Err(DecompressError::Truncated), // There was all of it.
///             Status::NeedsOutput => {} // The buffer is free again.
///             Status::Done => return Ok(text), // There can be something else behind `at`.
///         }
///     }
/// }
/// # let text = "This is a test. This is only a test. ".repeat(1000).into_bytes();
/// # let packed = zmash::Compressor::new(1).unwrap().compress_to_vec(Format::Zlib, &text);
/// # assert!(unpack(&packed) == Ok(text));
/// # assert!(unpack(&packed[..50]) == Err(DecompressError::Truncated));
/// ```
///
/// It gets its memory when it first needs it, and keeps it for the next streams: about 20 KB for small ones, and 180 KB for
/// others. If the pieces are large, it can take 300 KB more. On 64-bit ARM, these are 200 KB and 440 KB. A new one costs nothing.
pub struct StreamDecompressor {
    engine: Engine,
    place: Place,
    /// Why the decoder has stopped there: `Truncated` if it needs more input, `NoSpace` if the window is full, or `Ok` at
    /// the end of the stream. Everything else is an error that stays.
    stop: Result<(), DecompressError>,
    input: Buffer,
    /// How many of its last bits haven't been used yet
    rest: u64,
    window: Buffer,
    /// How many of its last bytes haven't been handed out yet
    new: usize,
    /// Whether the byte behind them is there already (see [`Input::half`])
    half: bool,
}

/// Bytes that come one after the other. When there is no room for more, those that are still needed move to the front.
#[derive(Default)]
struct Buffer {
    data: Box<[u8]>,
    end: usize,
}
impl Buffer {
    /// Makes room for so many more bytes, and keeps the last ones. It has one of these sizes.
    #[inline(never)]
    fn make_room(&mut self, more: usize, keep: usize, sizes: &[usize]) -> Option<()> {
        let start = self.end.saturating_sub(keep);
        self.data.copy_within(start..self.end, 0);
        self.end -= start;
        let size = sizes.iter().find(|&&size| size >= self.end + more)?;
        grow(&mut self.data, *size).map(|_| ())
    }
}
/// At most so many bytes of the input are copied at a time, so that the output for them mostly fits into the window.
const PIECE: usize = 32768;
/// For streams of up to about 1 KB, and for others: there can be the start of a header in front of a piece.
const INPUTS: [usize; 2] = [1024 + TAIL_PAD, PIECE + 1024 + TAIL_PAD];
/// For up to 3 KB of output, for more, and for streams with lanes: these need a lot of memory anyway, and get more done if there is
/// more room.
const WINDOWS: [usize; 3] = [3072 + SPARE, WINDOW_SIZE + 65536 + SPARE, WINDOW_SIZE + 131072 + SPARE];
/// The window is full if there is less room than this. The longest match has to fit.
const SPARE: usize = 1024;

impl StreamDecompressor {
    /// This doesn't allocate anything yet.
    pub fn new(format: Format) -> StreamDecompressor {
        StreamDecompressor {
            engine: Engine::new(),
            place: Place::new(format, true),
            stop: Err(Truncated),
            input: Buffer::default(),
            rest: 0,
            window: Buffer::default(),
            new: 0,
            half: false,
        }
    }

    /// Forgets the current stream, and gets ready for the start of the next one.
    pub fn reset(&mut self, format: Format) {
        self.reset_with_dictionary(format, &[]);
    }

    /// The same, for streams that were compressed with a preset dictionary: data that they can refer to as if it came before
    /// their start. A zlib stream says in its header whether it needs one, and which: if it is another one, that is
    /// [`BadData`]. Gzip streams never use any. An empty dictionary is none.
    pub fn reset_with_dictionary(&mut self, format: Format, dictionary: &[u8]) {
        let StreamDecompressor { place, window, input, .. } = self;
        *place = Place::new(format, false);
        (input.end, window.end) = (0, 0);
        (self.stop, self.rest, self.new, self.half) = (Err(Truncated), 0, 0, false);
        if format != Format::Gzip && !dictionary.is_empty() {
            let end = &dictionary[dictionary.len().saturating_sub(WINDOW_SIZE)..];
            let room = window.make_room(WINDOW_SIZE, 0, &WINDOWS).and_then(|()| window.data.get_mut(..end.len()));
            let Some(room) = room else {
                self.stop = Err(NoMemory); // The next call says so.
                return;
            };
            room.copy_from_slice(end);
            (window.end, place.summed) = (end.len(), end.len());
            place.dictionary = (format == Format::Zlib).then(|| adler32(1, dictionary));
        }
    }

    /// Decompresses as much of `input` as there is room for in `output`. What is in `output` behind the bytes that it says are
    /// written stays as it is.
    ///
    /// - After [`Status::NeedsInput`], everything that the input so far stands for has been written. If there is no more input,
    ///   the stream has been cut off.
    /// - After [`Status::NeedsOutput`], the next call needs new room, and what is left of the input, which can be nothing.
    ///   This also comes back if there is an error behind what has been written: the next call reports that.
    /// - After [`Status::Done`], the checksum has turned out to be right, too. What is left of the input isn't part of the stream.
    ///
    /// The end of a stream and errors stay until the next [`reset`](Self::reset): no call reads or writes anything any more.
    pub fn decompress(&mut self, input: &[u8], output: &mut [u8]) -> Result<Progress, DecompressError> {
        let (size, mut rest, mut room) = (output.len(), input, output);
        let status = loop {
            let new = self.pending();
            let n = new.len().min(room.len());
            let to;
            (to, room) = room.split_at_mut(n);
            to.copy_from_slice(&new[..n]);
            self.new -= n;
            if self.new != 0 {
                break Status::NeedsOutput;
            }
            match self.make_output(&mut rest) {
                Ok(Status::NeedsOutput) => {}
                Ok(status) => break status,
                Err(e) if room.len() == size => return Err(e),
                Err(_) => break Status::NeedsOutput,
            }
        };
        Ok(Progress { read: input.len() - rest.len(), written: size - room.len(), status })
    }

    /// Decompresses the start of `input` without copying the output: this returns a part of its own memory. `input` then
    /// starts behind what has been read. `None` means that there is no more output without more input, or that the stream has
    /// ended: see [`result`](Self::result).
    pub fn next_chunk(&mut self, input: &mut &[u8]) -> Result<Option<&[u8]>, DecompressError> {
        let status = self.make_output(input)?;
        let new = replace(&mut self.new, 0);
        Ok((status == Status::NeedsOutput).then(|| self.last(new)))
    }

    /// Decodes the start of `input` until there is output that hasn't been handed out, if there is none yet. `input` then starts behind
    /// what has been read.
    #[inline(never)]
    pub(super) fn make_output(&mut self, input: &mut &[u8]) -> Result<Status, DecompressError> {
        while self.new == 0 {
            match self.stop {
                Ok(()) => return Ok(Status::Done),
                Err(Truncated) if input.is_empty() => return Ok(Status::NeedsInput),
                Err(Truncated | NoSpace) => self.stop = self.fill(input).unwrap_or(Err(NoMemory)),
                Err(e) => return Err(e),
            }
        }
        Ok(Status::NeedsOutput)
    }

    /// The last bytes of the output
    fn last(&self, n: usize) -> &[u8] {
        let end = self.window.end + self.half as usize;
        self.window.data.get(end - n..end).unwrap_or_default()
    }
    /// The output that hasn't been handed out
    pub(super) fn pending(&self) -> &[u8] {
        self.last(self.new)
    }
    /// So many bytes of it have been handed out.
    #[cfg(feature = "std")]
    pub(super) fn consume(&mut self, bytes: usize) {
        self.new -= bytes.min(self.new);
    }

    /// Whether the stream has ended, and all of its output has been handed out. If not, the error is the one that
    /// decompression in one go would report if the input ended here: [`Truncated`], or [`NoSpace`] as long as there is more
    /// output, or [`BadData`].
    pub fn result(&self) -> Result<(), DecompressError> {
        if self.new == 0 { self.stop } else { Err(NoSpace) }
    }

    /// Decodes as much of `piece` as there is room for, when everything in the window has been handed out. `None` if there isn't
    /// enough memory.
    fn fill(&mut self, piece: &mut &[u8]) -> Option<Result<(), DecompressError>> {
        let StreamDecompressor { engine, place, input, window, .. } = self;
        if window.end + SPARE > window.data.len() {
            place.sum_up(&window.data, window.end);
            let more = if engine.lanes.is_some() { 3 * WINDOW_SIZE } else { SPARE };
            window.make_room(more, WINDOW_SIZE, &WINDOWS)?;
            place.summed = window.end;
        }
        let n = piece.len().min(PIECE);
        if input.end + n + TAIL_PAD > input.data.len() {
            input.make_room(n + TAIL_PAD, self.rest.div_ceil(8) as usize, &INPUTS)?;
        }
        let (start, end) = (input.end, input.end + n);
        let data = input.data.get_mut(..end + TAIL_PAD)?;
        *data.last_chunk_mut()? = [0; TAIL_PAD];
        data.get_mut(start..end)?.copy_from_slice(piece.get(..n)?);

        let mut s = Input::piece(data, 8 * start as u64 - self.rest);
        let at = window.end + replace(&mut self.half, false) as usize;
        let data = &mut window.data[..];
        let max = data.len() - single::ROOM;
        let mut out = Output { data, at: window.end, max };
        let stop = engine.run(place, &mut s, &mut out);
        (window.end, self.half) = (out.at, s.half);
        self.new = (window.end + s.half as usize).saturating_sub(at);

        // If it needs more input, all that is there has been read. Otherwise, whole bytes that it hasn't used go back to the caller,
        // because they can belong to something else behind the stream.
        let used = if stop == Err(Truncated) { end } else { start.max(s.pos.div_ceil(8) as usize) };
        (self.rest, input.end) = (8 * used as u64 - s.pos, used);
        *piece = piece.get(used - start..)?;
        Some(stop)
    }
}

#[cfg(test)]
impl StreamDecompressor {
    /// Puts junk into all that an earlier stream may have changed. After that, there has to be a [`reset`](Self::reset).
    pub(super) fn spoil(&mut self, junk: &mut crate::mem::Junk) {
        self.engine.spoil(junk);
        for buffer in [&mut self.input, &mut self.window] {
            junk(&mut buffer.data);
        }
    }
}
