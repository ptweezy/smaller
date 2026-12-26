//! Compression: match finders, and [`block`], which turns their matches into bits
mod batches;
mod bits;
mod block;
mod codes;
mod counts;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod fast_arm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod fast_avx2;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
mod fast_plain;
mod header;
mod lanes;
mod middle;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
mod middle_plain;
mod repeats;
mod simd;
mod small;
mod stream;
mod table;
mod tables;
#[cfg(test)]
pub(crate) mod tests;
mod tokens;
mod write;
#[cfg(feature = "std")]
mod writer;

use crate::Format;
use crate::checksum::{adler32, crc32};
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
#[cfg(test)]
use crate::mem::{Junk, Part, Zeroable, spoil};
use crate::mem::{Own, Reused, grow, own};
use CompressError::NoMemory;
use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;
use bits::{BitWriter, Bits};
use block::{HISTORY, Memory, STORED_MAX, Segment, Stream, store, write_few};
use core::mem::{forget, replace};
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use fast_arm::FastArm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use fast_avx2::FastAvx2;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
use fast_plain::FastPlain;
use middle::Middle;
#[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
use middle_plain::MiddlePlain;
use repeats::Repeats;
use stream::Place;
pub use stream::{Flush, StreamCompressor};
use table::{CONSTANTS, Constants};
use tokens::List;
#[cfg(feature = "std")]
pub use writer::CompressWriter;

/// Stores the data without compressing it
pub const MIN_LEVEL: u32 = 0;
/// The highest level
pub const MAX_LEVEL: u32 = 8;
/// Here, only the size of the output is going to matter. Such a level takes much longer, so tests have fewer cases for it.
#[cfg(test)]
const BEST: u32 = MAX_LEVEL + 1;

/// Why there is no compressed data
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompressError {
    /// It doesn't fit in the output.
    NoSpace,
    /// There isn't enough memory. Compressors get what they need when they first need it.
    NoMemory,
}

impl core::fmt::Display for CompressError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            CompressError::NoSpace => "the output buffer is too small",
            CompressError::NoMemory => "there isn't enough memory",
        })
    }
}
impl core::error::Error for CompressError {}

/// The only thing that can go wrong while something is compressed: the output is full.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct NoSpace;

#[cfg(feature = "std")]
impl From<CompressError> for std::io::Error {
    fn from(e: CompressError) -> std::io::Error {
        match e {
            CompressError::NoSpace => std::io::Error::new(std::io::ErrorKind::WriteZero, e),
            CompressError::NoMemory => std::io::ErrorKind::OutOfMemory.into(),
        }
    }
}

impl From<NoSpace> for CompressError {
    fn from(_: NoSpace) -> CompressError {
        CompressError::NoSpace
    }
}

/// Compresses any number of buffers with one level.
///
/// It gets its memory when it first needs it, and keeps it for the next buffers. That is up to 1.1 MB at levels 1 to 3, and 1.6 MB from
/// level 4 on. If no input has more than 1 KB (512 bytes at level 1), it's 0.2 MB. When it is gone, all of that waits for the next
/// compressor, so a new one for each buffer is as fast as one for all of them. [`free_unused_memory`] gives it back.
pub struct Compressor {
    level: u32,
    /// For small inputs
    small: Option<Reused<small::Finder>>,
    /// For all others: a match finder, and what the block encoder needs
    finder: Option<Finder>,
    /// For all levels, wherever the input consists of long matches
    repeats: Option<Reused<Repeats>>,
    /// Whether that one was at work at the end of the last segment
    long: bool,
    /// Where it takes over at level 1, see [`LEAST`]
    least: u32,
    memory: Memory,
    /// What takes the place of [`CONSTANTS`] while those are being made
    constants: Own<Constants>,
    /// Which one has seen the stream so far: [`SMALL`], [`NOBODY`], or else the one for all others. Then this is how many of the last
    /// segments were short ones, and one more, but at most `ready`.
    seen: u8,
    /// How high that has to get before the one for small inputs takes over
    ready: u8,
    /// Where the stream begins for the finder that sees it now
    start: usize,
}

/// The match finders for everything but small inputs, and what the level decides
enum Finder {
    /// It looks up one of so many positions.
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    FastAvx2(Avx2, Reused<FastAvx2>, usize),
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    FastArm(Reused<FastArm>, usize),
    /// It has one table or two.
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    FastPlain(Reused<FastPlain>, bool),
    Middle(middle::Cpu, Reused<Middle>, &'static middle::Effort),
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    MiddlePlain(Reused<MiddlePlain>),
}

reused! {
    /// Where the memory of compressors that are gone waits for the next ones
    static SPARES:
    Small = small::Finder,
    Tokens = block::Tokens,
    Work = block::Work,
    Repeats = Repeats,
    Middle = Middle,
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    FastAvx2 = FastAvx2,
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    FastArm = FastArm,
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    FastPlain = FastPlain,
    #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
    MiddlePlain = MiddlePlain,
    #[cfg(test)]
    Numbers = crate::mem::tests::Numbers,
}

/// Gives back the memory that waits for the next [`Compressor`] or [`StreamCompressor`].
///
/// When one of them is gone, what it had is kept for the next one, so programs can make a new one for each message, and lose no time.
/// It is never more than a single one needs: at most 1.2 MB after levels 1 to 3, and 1.6 MB after levels 4 to 8. If a program uses all
/// levels, it's 2.1 MB, as they share some of it. The next ones have to get new memory after this. It is for programs that don't
/// compress any more or have little memory, and for libraries that are about to be unloaded.
pub fn free_unused_memory() {
    crate::mem::free_unused();
}

/// Small complete inputs go to a match finder of their own, at every level. So do short messages with a flush after each: it takes
/// over a stream if a segment has at most `TAKES` new bytes, and then keeps it until one has more than `KEEPS`. Without that
/// difference, streams with messages of all sizes would change their finder all the time.
const TAKES: usize = 256;
const KEEPS: usize = small::MOST;
/// Four segments in front of that one have to be short as well, unless the stream starts with it: the finder has to go through
/// what was before it first, which takes as long as some of them. This doubles whenever a stream goes back to the other finder,
/// up to a limit, so a stream that always changes doesn't lose much time.
const READY: u8 = 5;
/// At level 1, the finder for long matches is faster than the other one only where a token stands for so many bytes or more on
/// average. This doubles whenever a stream goes back, as that takes time and makes the output larger.
const LEAST: u32 = 50;
const SMALL: u8 = 254;
const NOBODY: u8 = 255;
/// Up to this size, the first level looks up as many positions as the second one.
const DENSE: usize = 4096;
/// Unit tests have all levels a second time, from this number on, without the finder for small inputs: otherwise it would
/// take most of the inputs that the others are tested with.
const ALONE: u32 = 100;

/// And a third time from this number on, as if the CPU had none of the SIMD instructions that they need
const PLAIN: u32 = 200;

impl Finder {
    /// Returns `None` if there is no memory. Level 0 doesn't need a finder.
    #[allow(irrefutable_let_patterns)] // Only tests have another `Cpu`.
    fn new(number: u32) -> Option<Finder> {
        let plain = cfg!(test) && number > PLAIN;
        let level = (if cfg!(test) { number % ALONE } else { number }).clamp(1, MAX_LEVEL) as usize;
        if let Some(cpu) = middle::Cpu::get()
            && !plain
        {
            return Some(match level {
                #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
                1..=3 if let middle::Cpu::Avx2(cpu) = cpu => Finder::FastAvx2(cpu, Reused::new()?, 4 - level),
                #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
                1..=3 => Finder::FastArm(Reused::new()?, 4 - level),
                _ => Finder::Middle(cpu, Reused::new()?, &middle::LEVELS[level - 4]),
            });
        }
        #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
        return Some(match level {
            1..=3 => Finder::FastPlain(Reused::new()?, level == 1),
            _ => Finder::MiddlePlain(Reused::new()?),
        });
        #[cfg(not(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))))]
        None
    }
}

impl Compressor {
    /// Returns `None` if there is no such level. This doesn't allocate anything yet.
    pub fn new(level: u32) -> Option<Compressor> {
        let in_tests = cfg!(test) && level < PLAIN + ALONE && (1..=MAX_LEVEL).contains(&(level % ALONE));
        if level > MAX_LEVEL && !in_tests {
            return None;
        }
        let memory = Memory::default();
        Some(Compressor {
            level,
            small: None,
            finder: None,
            repeats: None,
            memory,
            constants: own(),
            // `forget` sets these whenever a stream begins.
            long: false,
            least: 0,
            seen: 0,
            ready: 0,
            start: 0,
        })
    }

    /// Compresses `input` as one complete stream and returns its size. It always fits if `output` has at least
    /// [`compress_bound`] bytes. What is behind the stream in `output` can change, too.
    pub fn compress(&mut self, format: Format, input: &[u8], output: &mut [u8]) -> Result<usize, CompressError> {
        // One stored block doesn't need a stream around it. For small inputs, that would take several times as long.
        if self.level == 0
            && format == Format::Raw
            && let Ok(len) = u16::try_from(input.len())
            && let Some((head, room)) = output.split_first_chunk_mut()
            && let Some(room) = room.get_mut(..input.len())
        {
            let [a, b] = len.to_le_bytes();
            *head = [1, a, b, !a, !b];
            room.copy_from_slice(input);
            return Ok(head.len() + room.len());
        }
        let mut place = Place::new(format);
        place.segment(self, Segment::whole(input), Flush::Finish, output)?;
        Ok(place.written())
    }

    /// Gets ready for another stream, which may also begin with a history.
    fn forget(&mut self) {
        (self.seen, self.ready, self.start, self.long, self.least) = (NOBODY, READY, 0, false, LEAST);
    }

    /// Gets all memory that there can be, and puts junk into what earlier streams may have changed. The next stream has to be a
    /// new one.
    #[cfg(test)]
    fn spoil(&mut self, junk: &mut Junk) {
        let Compressor { level, small, finder, repeats, long, least, memory, constants: _, seen, ready, start } = self;
        spoil(seen, junk);
        spoil(ready, junk);
        spoil(start, junk);
        spoil(long, junk);
        spoil(least, junk);
        memory.spoil(junk);
        Reused::get(small).unwrap().spoil(junk);
        Reused::get(repeats).unwrap().spoil(junk);
        match finder.get_or_insert_with(|| Finder::new(*level).unwrap()) {
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Finder::FastAvx2(_, finder, _) => finder.spoil(junk),
            #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
            Finder::FastArm(finder, _) => finder.spoil(junk),
            Finder::FastPlain(finder, _) => finder.spoil(junk),
            Finder::Middle(_, finder, _) => finder.spoil(junk),
            Finder::MiddlePlain(finder) => finder.spoil(junk),
        }
    }

    /// What it has of the memory that waits for others when it is gone
    #[cfg(test)]
    fn parts(&mut self) -> Vec<&mut dyn Part> {
        let Compressor { small, finder, repeats, memory: Memory { tokens, work }, .. } = self;
        fn any<T: Part>(part: &mut Option<T>) -> Option<&mut dyn Part> {
            part.as_mut().map(|part| part as _)
        }
        let finder: Option<&mut dyn Part> = finder.as_mut().map(|finder| match finder {
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            Finder::FastAvx2(_, finder, _) => finder as _,
            #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
            Finder::FastArm(finder, _) => finder as _,
            Finder::FastPlain(finder, _) => finder as _,
            Finder::Middle(_, finder, _) => finder as _,
            Finder::MiddlePlain(finder) => finder as _,
        });
        [any(small), finder, any(repeats), any(tokens), any(work)].into_iter().flatten().collect()
    }

    /// Compresses one segment of a stream. The segments have to follow each other. It always fits if there is room for the
    /// whole segment in stored blocks behind the bits that are in `out` already.
    fn segment(&mut self, mut segment: Segment, out: &mut BitWriter) -> Result<(), CompressError> {
        let Segment { input, from, base, last, .. } = segment;
        if self.level == 0 {
            store(&input[from..], last, out);
            return Ok(());
        }
        if from == 0 {
            self.forget();
        }
        let (new, mut seen) = (input.len() - from, self.seen);
        // The finder for small inputs only goes back so far.
        let most = if last && (from == 0 || seen == NOBODY && from <= small::LIMIT) {
            // With more bytes, the finders of the first levels are 1.5 to 2 times as fast, and those of the others find more.
            match self.level {
                1 => 512,
                2 | 3 => 1024,
                4 => small::MOST,
                _ => 2048,
            }
        } else if seen == SMALL {
            KEEPS
        } else {
            TAKES
        };
        let small = new <= most && seen >= self.ready && (cfg!(not(test)) || self.level < ALONE);
        self.seen = if small { SMALL } else { 1 + if new <= TAKES && seen < self.ready { seen } else { 0 } };
        if seen == SMALL && !small && self.ready < 100 {
            self.ready *= 2;
        }
        self.long &= !small;
        loop {
            let from = segment.from;
            if from != 0 && (seen == NOBODY || small != (seen == SMALL)) {
                let start = from.saturating_sub(if small { small::LIMIT } else { HISTORY });
                self.start = base.wrapping_add(start);
                let history = Segment { last: false, known: true, ..Segment::whole(&input[start..from]) };
                self.run(small, &history, &mut [from; 2], out)?;
            }
            // Only the lowest bits matter, so this may go around.
            segment.base = base.wrapping_sub(self.start) % (1 << 29);
            let mut ends = [input.len(); 2];
            self.run(small, &segment, &mut ends, out)?;
            let [end, written] = ends;
            if end == input.len() {
                return Ok(());
            }
            (segment.from, segment.unwritten) = (end, end - written);
            // The rest doesn't consist of long matches any more. The other finder hasn't seen what came before it. If the compiler knew
            // this number, it would write down the whole loop twice.
            seen = core::hint::black_box(NOBODY);
        }
    }

    /// Compresses a segment with the finder for `small` inputs or with the other one, which has seen everything before.
    /// If it stops before the `end`, then that becomes the place where it stopped, and up to where everything is written.
    ///
    /// The segment is a reference for speed: its parts have just been written one by one, and a CPU that copies them all at once has to
    /// wait until they are in its cache. For 64 bytes, that would be 2% of the time.
    fn run(
        &mut self,
        small: bool,
        segment: &Segment,
        [end, written]: &mut [usize; 2],
        out: &mut BitWriter,
    ) -> Result<(), CompressError> {
        let Compressor { small: other, finder, repeats, long, least, memory, constants, .. } = self;
        let constants = CONSTANTS.get(constants).ok_or(NoMemory)?;
        let mut found = None;
        let list: &mut List;
        if small {
            let small = Reused::get(other).ok_or(NoMemory)?;
            small.find(segment);
            if segment.known {
                return Ok(());
            }
            let tokens = small.tokens;
            let matches;
            (matches, list) = small.matches();
            found = Some((matches, tokens));
        } else {
            if finder.is_none() {
                // It was `None`, but the compiler doesn't know that any more, and would drop it.
                forget(replace(finder, Finder::new(self.level)));
            }
            list = &mut Reused::get(&mut memory.tokens).ok_or(NoMemory)?.list;
        }
        // A block with few tokens gets the static codes right away, and doesn't need the rest of the encoder's memory: with 64 tokens,
        // the header of other codes mostly takes more than they save. 192 is for speed: messages of 128 to 512 bytes take 20 to 60%
        // less time, but get 2 to 4% larger.
        if let Some((matches, tokens)) = &found
            && *tokens <= if self.level == 1 { 192 } else { 64 }
        {
            write_few(segment, matches, &constants.table, list, out);
            return Ok(());
        }
        let stream = &mut Stream::go_on(*segment, constants, out, list, &mut memory.work).ok_or(NoMemory)?;
        if let Some((matches, _)) = &found {
            return Ok(stream.add(segment.input.len(), matches)?);
        }
        let level = if cfg!(test) { self.level % ALONE } else { self.level };
        (stream.long, stream.least) = (*long, if level == 1 { *least } else { 22 });
        if !stream.long {
            // In short inputs, more look-ups cost little, compared with everything else, and find much more.
            #[allow(unused_variables)] // The finders without SIMD always look up the same places.
            let more = |step: &usize| if segment.input.len() - segment.from <= DENSE { 2.min(*step) } else { *step };
            match finder.as_mut().ok_or(NoMemory)? {
                #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
                Finder::FastAvx2(cpu, finder, step) => finder.compress(*cpu, more(step), stream)?,
                #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
                Finder::FastArm(finder, step) => finder.compress(more(step), stream)?,
                #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
                Finder::FastPlain(finder, two) => {
                    if !middle::Cpu::ALWAYS {
                        finder.compress(*two, stream)?;
                    }
                }
                Finder::Middle(cpu, finder, effort) => finder.compress(*cpu, effort, stream)?,
                #[cfg(any(test, not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))))]
                Finder::MiddlePlain(finder) => {
                    if !middle::Cpu::ALWAYS {
                        finder.compress(stream)?;
                    }
                }
            }
        }
        if stream.long {
            Reused::get(repeats).ok_or(NoMemory)?.compress(!*long, level, stream)?;
            (*end, *written) = (stream.segment.input.len(), stream.written);
            *long = *end == segment.input.len();
            if !*long {
                *least = least.saturating_mul(2);
            }
        }
        Ok(())
    }

    /// The same with a new vector.
    ///
    /// # Panics
    /// If there isn't enough memory, like everything else that allocates vectors
    pub fn compress_to_vec(&mut self, format: Format, input: &[u8]) -> Vec<u8> {
        let mut v = vec![0; compress_bound(format, input.len())];
        let n = self.compress(format, input, &mut v).expect("there isn't enough memory");
        v.truncate(n);
        v
    }
}

/// The largest size that [`Compressor::compress`] can make out of `len` bytes, with any level
pub const fn compress_bound(format: Format, len: usize) -> usize {
    let wrapper = match format {
        Format::Raw => 0,
        Format::Zlib => ZLIB_OVERHEAD,
        Format::Gzip => GZIP_OVERHEAD,
    };
    let blocks = len.saturating_sub(1) / STORED_MAX + 1; // There is always one.
    len.saturating_add(5 * blocks + wrapper)
}
