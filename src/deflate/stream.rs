//! Compression in pieces: what has to stay between two calls
//!
//! New data waits in a buffer of our own, behind the last 32 KB before it, which matches can go back to. When the buffer is
//! full, or when the caller wants everything to come out, all of that is compressed as one [`Segment`], with the same code as
//! an input that is there as a whole. No block and no match goes on in the next segment. So nothing that is only half done
//! has to be kept, and a segment is as fast as any other input.
use super::block::HISTORY;
use super::*;
use crate::{Progress, Status};
use core::mem::{replace, take};

/// What has to happen to the end of the input that a [`StreamCompressor`] gets. The numbers are zlib's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flush {
    /// Nothing special: it can wait for more input. This compresses best.
    None = 0,
    /// All of it has to come out, so that whoever decompresses the output gets everything so far. This takes about 5 bytes,
    /// and the next blocks compress worse if there are few bytes between two flushes. The output ends with `00 00 FF FF`,
    /// like after zlib's `Z_SYNC_FLUSH`.
    Sync = 2,
    /// The same, and nothing behind it refers to anything in front of it. So decompression can start there, too, and a
    /// mistake in front of it does no harm. zlib calls this `Z_FULL_FLUSH`.
    Full = 3,
    /// The stream ends there.
    Finish = 4,
}

/// Compresses streams that come in pieces, or that are too large for memory. The pieces can have any size, also 0, on both
/// sides.
///
/// This one doesn't copy the output, but lends it to the caller:
///
#[cfg_attr(feature = "std", doc = "```")]
#[cfg_attr(not(feature = "std"), doc = "```ignore")]
/// use std::io::{Read, Result, Write};
/// use zmash::{Flush, Format, StreamCompressor};
///
/// fn pack(mut from: impl Read, mut to: impl Write) -> Result<()> {
///     let mut c = StreamCompressor::new(1, Format::Gzip).expect("a level that exists");
///     let mut buffer = [0; 16384];
///     loop {
///         let n = from.read(&mut buffer)?;
///         let flush = if n == 0 { Flush::Finish } else { Flush::None };
///         let mut input = &buffer[..n];
///         while let Some(chunk) = c.next_chunk(&mut input, flush)? {
///             to.write_all(chunk)?;
///         }
///         if n == 0 {
///             return Ok(());
///         }
///     }
/// }
/// # let text = "This is a test. This is only a test. ".repeat(10_000).into_bytes();
/// # let mut packed = Vec::new();
/// # pack(&text[..], &mut packed).unwrap();
/// # let mut out = vec![0; text.len()];
/// # let done = zmash::Decompressor::new().decompress(Format::Gzip, &packed, &mut out).unwrap();
/// # assert!((done.read, done.written) == (packed.len(), text.len()) && out == text);
/// ```
///
/// With a flush, each message comes out at once, and can still refer to those before it. [`compress`](Self::compress)
/// writes to a buffer of the caller's:
///
/// ```
/// use zmash::{Flush, Format, Status, StreamCompressor};
///
/// let mut c = StreamCompressor::new(1, Format::Raw).unwrap();
/// let mut sizes = Vec::new();
/// for message in ["A message to all who read this", "Another message to all who read this"] {
///     let mut packed = vec![0; c.compress_bound(message.len())];
///     let p = c.compress(message.as_bytes(), &mut packed, Flush::Sync)?;
///     assert_eq!((p.read, p.status), (message.len(), Status::NeedsInput)); // It takes more messages.
///     sizes.push(p.written);
/// }
/// assert!(sizes[0] > 30 && sizes[1] < 20);
/// # Ok::<(), zmash::CompressError>(())
/// ```
///
/// Like a [`Compressor`], it gets its memory when it first needs it, and keeps it for the next streams.
pub struct StreamCompressor {
    compressor: Compressor,
    waiting: Waiting,
    /// Room for output that the caller has no room for
    out: Option<Box<[u8; room(SEGMENT)]>>,
    place: Place,
}

/// The input that waits, and what matches in it can go back to
#[derive(Default)]
struct Waiting {
    /// Both parts, and then [`PADDING`] bytes or more. Short streams don't need the large one of these.
    small: Option<Box<[u8; 1 << 14]>>,
    large: Option<Box<[u8; HISTORY + SEGMENT + PADDING]>>,
    /// Where the part starts that waits, and where it ends
    from: usize,
    end: usize,
    /// Behind this place and `end`, there are only zeros.
    used: usize,
    /// The position of the first byte in the stream
    base: usize,
}

/// Where the output of a stream is
pub(super) struct Place {
    format: Format,
    /// The Adler-32 of the preset dictionary, if there is one
    dictionary: Option<u32>,
    /// The header is written.
    begun: bool,
    /// If nothing has come since the last flush, which one that was. After [`Flush::Finish`], nothing can come. `None` means
    /// that memory has run out. A part of the stream may be missing then, so it can't go on.
    flushed: Option<Flush>,
    /// Checksum and size of the input that has been compressed
    sum: u32,
    size: u32,
    /// The part of `out` that hasn't been handed out
    at: usize,
    to: usize,
    /// The end of the output. If its last byte isn't complete, that isn't handed out either.
    bits: Bits,
}

/// The most input that is compressed together
const SEGMENT: usize = 1 << 16;
/// So many zeros are behind the input, for match finders that read more than what is there.
const PADDING: usize = 2240;

/// The most that comes out of so many bytes, with everything that can be around them. A segment takes up to 10 more if it is
/// stored.
const fn room(len: usize) -> usize {
    len + len / (SEGMENT / 16) + 64
}

impl StreamCompressor {
    /// Returns `None` if there is no such level. This doesn't allocate anything yet.
    pub fn new(level: u32, format: Format) -> Option<StreamCompressor> {
        let compressor = Compressor::new(level)?;
        Some(StreamCompressor { compressor, waiting: Waiting::default(), out: None, place: Place::new(format) })
    }

    /// Forgets the current stream, and gets ready for the start of the next one.
    pub fn reset(&mut self, format: Format) {
        self.reset_with_dictionary(format, &[]);
    }

    /// The same, but the next stream refers to a preset dictionary as if that came before its start. Whoever decompresses it
    /// needs the same dictionary. A zlib stream says in its header which one it is. Gzip streams can't have any, so there, it
    /// isn't used. Only the last 32 KB of a dictionary count, and what is needed most should be at the end.
    pub fn reset_with_dictionary(&mut self, format: Format, dictionary: &[u8]) {
        let StreamCompressor { compressor, waiting, place, .. } = self;
        *place = Place::new(format);
        waiting.forget();
        if format != Format::Gzip && !dictionary.is_empty() {
            place.dictionary = Some(adler32(1, dictionary));
            let end = &dictionary[dictionary.len().saturating_sub(WINDOW_SIZE)..];
            let known = waiting.append(end).is_ok() && {
                let segment = Segment { known: true, ..waiting.segment(false) };
                compressor.segment(segment, BitWriter::new(&mut [])).is_ok()
            };
            waiting.from = waiting.end;
            place.flushed = known.then_some(Flush::None); // If this has failed, the next call says so.
        }
    }

    /// Reads as much of `input` and writes as much to `output` as possible. What is in `output` behind the bytes that it says
    /// are written can change, too.
    ///
    /// If this returns [`Status::NeedsOutput`], it has to be called again with new room, with the rest of the input, which can
    /// be nothing, and with the same `flush`. Otherwise, all of the input has been read. `flush` only counts then. After
    /// [`Status::Done`], more calls do nothing, until [`reset`](Self::reset).
    ///
    /// The only possible error is [`CompressError::NoMemory`]. After that, the stream can't go on, and more calls say the same.
    pub fn compress(&mut self, input: &[u8], output: &mut [u8], flush: Flush) -> Result<Progress, CompressError> {
        let (mut rest, mut written) = (input, 0);
        let status = loop {
            let pending = self.pending();
            let n = pending.len().min(output.len() - written);
            output[written..][..n].copy_from_slice(&pending[..n]);
            self.place.at += n;
            written += n;
            if self.place.at != self.place.to {
                break Status::NeedsOutput;
            }
            match self.place.flushed {
                Some(Flush::Finish) => break Status::Done,
                // Each kind of flush does more than the one before.
                Some(flushed) if rest.is_empty() && flush as u8 <= flushed as u8 => break Status::NeedsInput,
                _ => written += self.advance(&mut rest, flush, &mut output[written..])?,
            }
        };
        Ok(Progress { read: input.len() - rest.len(), written, status })
    }

    /// The same without copying the output: this returns a part of its own memory. `input` then starts behind what has been
    /// read. `None` means that all of it has been read, and that everything has come out that has to.
    pub fn next_chunk(&mut self, input: &mut &[u8], flush: Flush) -> Result<Option<&[u8]>, CompressError> {
        let p = self.compress(input, &mut [], flush)?;
        *input = &input[p.read..];
        let at = replace(&mut self.place.at, self.place.to);
        Ok((p.status == Status::NeedsOutput).then(|| self.written(at)))
    }

    /// The stream has ended, and all of it has come out.
    pub fn is_done(&self) -> bool {
        self.place.flushed == Some(Flush::Finish) && self.place.at == self.place.to
    }

    /// The end of `out` from here on
    fn written(&self, at: usize) -> &[u8] {
        self.out.as_ref().map_or(&[], |out| &out[at..self.place.to])
    }
    /// The output that hasn't been handed out
    pub(super) fn pending(&self) -> &[u8] {
        self.written(self.place.at)
    }
    /// So many bytes of it have been handed out.
    #[cfg(feature = "std")]
    pub(super) fn consume(&mut self, bytes: usize) {
        self.place.at += bytes.min(self.place.to - self.place.at);
    }

    /// With this much room, a single call of [`compress`](Self::compress) reads `len` bytes and writes everything, with any
    /// `flush`.
    pub fn compress_bound(&self, len: usize) -> usize {
        self.place.to - self.place.at + room(self.waiting.end - self.waiting.from + len)
    }

    /// Reads up to a segment, and compresses it if it is complete, or if `flush` asks for that. Everything from before has to
    /// be handed out. If `output` has enough room for sure, the result goes there. Returns how many bytes that are.
    fn advance(&mut self, input: &mut &[u8], mut flush: Flush, output: &mut [u8]) -> Result<usize, CompressError> {
        let StreamCompressor { compressor, waiting, out, place } = self;
        place.flushed.take().ok_or(NoMemory)?; // If there is an error below, it stays `None`.
        let segment = if flush == Flush::Finish && waiting.end == 0 && output.len() >= room(input.len()) {
            // Here is all of it, so nothing has to be copied.
            Segment::whole(take(input))
        } else {
            let (now, rest) = input.split_at(input.len().min(waiting.from + SEGMENT - waiting.end));
            waiting.append(now)?;
            *input = rest;
            if !rest.is_empty() {
                flush = Flush::None;
            } else if flush == Flush::None {
                place.flushed = Some(flush);
                return Ok(0);
            }
            waiting.segment(flush == Flush::Finish)
        };
        let direct = output.len() >= room(segment.input.len() - segment.from);
        let to = if direct { output } else { get(out).ok_or(NoMemory)? };
        let n = place.segment(compressor, segment, flush, to)?;
        waiting.from = waiting.end;
        if flush == Flush::Full {
            waiting.forget();
        }
        (place.at, place.to) = (0, if direct { 0 } else { n });
        Ok(n - place.to)
    }
}

impl Waiting {
    /// Nothing refers to anything before this.
    fn forget(&mut self) {
        self.used = self.used.max(self.end);
        (self.from, self.end, self.base) = (0, 0, 0);
    }

    fn data(&mut self) -> &mut [u8] {
        match (&mut self.large, &mut self.small) {
            (Some(data), _) => &mut data[..],
            (_, Some(data)) => &mut data[..],
            _ => &mut [],
        }
    }

    /// Adds these bytes, for which there has to be room in the segment.
    fn append(&mut self, new: &[u8]) -> Result<(), CompressError> {
        let need = self.end + new.len() + PADDING;
        if self.large.is_none() {
            let small = get(&mut self.small).ok_or(NoMemory)?;
            if need > small.len() {
                let mut large = zeroed::<[u8; _]>().ok_or(NoMemory)?;
                *large.first_chunk_mut().unwrap() = *small;
                self.large = Some(large);
            }
        }
        if self.from >= 2 * HISTORY || self.from > HISTORY && need > HISTORY + SEGMENT + PADDING {
            // What is still needed moves to the front. So it doesn't depend on the caller's pieces how long a segment gets, and
            // a stream of short messages only uses two thirds of the memory.
            let (start, end) = (self.from - HISTORY, self.end);
            self.data().copy_within(start..end, 0);
            self.used = self.used.max(end);
            (self.from, self.end) = (HISTORY, end - start);
            self.base += start;
            if self.base >= 1 << 30 {
                self.base -= 1 << 29; // Only the lowest bits matter.
            }
        }
        let end = self.end;
        self.data()[end..][..new.len()].copy_from_slice(new);
        self.end += new.len();
        Ok(())
    }

    /// Everything that waits
    fn segment(&mut self, last: bool) -> Segment<'_> {
        let Waiting { from, end, base, .. } = *self;
        let used = replace(&mut self.used, end);
        let data = self.data();
        if used > end {
            data[end..used].fill(0);
        }
        Segment { input: &data[..end], padded: data, from, base, last, known: false }
    }
}

impl Place {
    /// The start of a stream
    pub(super) fn new(format: Format) -> Place {
        Place {
            format,
            dictionary: None,
            begun: false,
            flushed: Some(Flush::None),
            sum: (format == Format::Zlib) as u32, // of nothing
            size: 0,
            at: 0,
            to: 0,
            bits: Bits::default(),
        }
    }

    /// Compresses a segment, with what has to be in front of it and behind it. Returns how many bytes are complete.
    pub(super) fn segment(
        &mut self,
        compressor: &mut Compressor,
        segment: Segment,
        flush: Flush,
        output: &mut [u8],
    ) -> Result<usize, CompressError> {
        let new = &segment.input[segment.from..];
        self.size = self.size.wrapping_add(new.len() as u32);
        let (update, mut tail): (fn(u32, &[u8]) -> u32, _) = match self.format {
            Format::Raw => (|_, _| 0, 0),
            Format::Zlib => (adler32, ZLIB_OVERHEAD - 2),
            Format::Gzip => (crc32, GZIP_OVERHEAD - 10),
        };
        self.sum = update(self.sum, new);
        if !segment.last {
            tail = 0;
        }
        let head = if self.begun { 0 } else { self.header(compressor.level, output).ok_or(NoSpace)? };
        let room = output.len().checked_sub(tail).ok_or(NoSpace)?;
        let out = output.get_mut(head..room).ok_or(NoSpace)?;
        let mut out = compressor.segment(segment, BitWriter::after(out, self.bits))?;
        if let Flush::Sync | Flush::Full = flush {
            // An empty stored block. Its size starts at the next whole byte.
            out.put((BLOCK_STORED as u64) << 1, 3);
            out.put_bytes(&[0, 0, 0xff, 0xff]);
        }
        self.bits = out.bits();
        (self.begun, self.flushed) = (true, Some(flush));
        if !segment.last {
            return Ok(head + (self.bits.size / 8) as usize);
        }
        let end = head + self.bits.bytes();
        let sum = if self.format == Format::Zlib { self.sum.to_be_bytes() } else { self.sum.to_le_bytes() };
        output[end..][..tail].copy_from_slice(&[sum, self.size.to_le_bytes()].as_flattened()[..tail]);
        Ok(end + tail)
    }

    /// Writes what comes in front of the compressed data, and returns the size of that, or `None` if there is no room.
    fn header(&self, level: u32, output: &mut [u8]) -> Option<usize> {
        match self.format {
            Format::Raw => Some(0),
            Format::Zlib => {
                let kind = match level {
                    0..=1 => 0,
                    2..=5 => 1,
                    6 => 2,
                    _ => 3,
                };
                let header = 0x7800 | kind << 6 | (self.dictionary.is_some() as u16) << 5;
                *output.first_chunk_mut()? = (header + 31 - header % 31).to_be_bytes();
                let Some(id) = self.dictionary else { return Some(2) };
                *output[2..].first_chunk_mut()? = id.to_be_bytes();
                Some(6)
            }
            Format::Gzip => {
                *output.first_chunk_mut()? = [0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255]; // 255 = unknown operating system
                Some(10)
            }
        }
    }
}
