//! The levels from 9 on: the same as before, but with many matches for each position, and the prices of its own symbols
//!
//! 1. [`find`]: up to 12 rounds of look-ups find one match each for every position. All of them are kept.
//! 2. [`long`]: long matches among them get compared to their ends. Each position keeps two of these.
//! 3. [`path`] tries every length with the nearest match that has it. Those that also fit the bytes in front of them are handed
//!    on to these, one for each round.
//! 4. Two chunks wait for the encoder until their path has been found once more, or more often, with the prices of the symbols
//!    that it uses.
use super::find::*;
use super::price::*;
use super::simd::*;
use super::*;
use find::{Kept, Known};
use long::Longs;
use path::Path;

mod find;
mod long;
mod path;
#[cfg(test)]
mod tests;

const ROUNDS: usize = 12;
/// So many long matches are kept for each position. Among what the rounds have found, their place is behind the last round.
const LAYERS: usize = 2;
const LONGS: usize = ROUNDS;
/// Who has found a match fits in half a byte.
const FINDERS: usize = LONGS + LAYERS;
const _: () = assert!(FINDERS <= 16 && LONGS % LAYERS == 0);

/// So many chunks wait.
const WAITING: usize = PART / CHUNK;

/// How much work goes into the search
pub(crate) struct Effort {
    /// Each round finds the last string with so many equal bytes, which are more than in the round before. Beyond 8, they are a
    /// multiple of 4 more, and not more than three times as many.
    rounds: &'static [Round],
    /// How often the path is found
    passes: u8,
}

/// Level 9 and those after it
pub(crate) static LEVELS: [Effort; 6] = [
    Effort { rounds: &[(3, 16), (5, 16), (7, 16), (19, 16)], passes: 1 },
    Effort { rounds: &[(3, 16), (4, 16), (5, 16), (6, 16), (10, 16), (18, 16)], passes: 1 },
    Effort { rounds: &[(3, 16), (4, 16), (5, 16), (6, 16), (10, 16), (18, 16)], passes: 2 },
    Effort { rounds: &[(3, 16), (4, 16), (5, 16), (6, 16), (7, 16), (8, 16), (12, 16), (20, 16), (32, 16)], passes: 1 },
    Effort { rounds: &[(3, 16), (4, 16), (5, 16), (6, 16), (7, 16), (8, 16), (12, 16), (20, 16), (32, 16)], passes: 2 },
    Effort { rounds: &[(3, 16), (4, 16), (5, 16), (6, 16), (7, 16), (8, 16), (12, 16), (16, 16), (20, 16), (24, 16), (32, 16)], passes: 3 },
];

zeroable! {
    pub(crate) struct Many {
        found: Found,
        tables: [Table; ROUNDS],
        longs: Longs,
        /// The matches of each chunk of a part
        known: [Known; WAITING],
        path: Path,
        lists: Lists,
        prices: Prices,
        /// The offset of the last match if that went as far as it could, or 0
        goes_on: usize,
    }
}

/// Each length is tried with the last round that has strings of so many bytes or less: it finds the nearest match. So that's the
/// last length for each round, and how many rounds there are for this.
fn last_lengths(effort: &Effort) -> ([u8; ROUNDS], usize) {
    let mut last = [LONG as u8; ROUNDS];
    let rounds = effort.rounds.iter().take_while(|round| round.0 < LONG as u8).count().clamp(1, ROUNDS);
    for (last, next) in last.iter_mut().zip(&effort.rounds[1..rounds]) {
        no_unrolling();
        *last = next.0 - 1;
    }
    (last, rounds)
}

impl Many {
    pub(crate) fn new() -> Option<Box<Many>> {
        zeroed()
    }

    #[inline(never)]
    pub(crate) fn compress(&mut self, cpu: Cpu, effort: &Effort, stream: &mut Stream) -> Result<(), NoSpace> {
        let Segment { input, mut from, last, known, .. } = stream.segment;
        if from == 0 {
            self.found.start(&mut self.tables, effort.rounds, if last { input.len() } else { usize::MAX });
            self.prices.guess(stream);
            stream.forget();
            self.goes_on = 0;
        }
        if known {
            self.goes_on = 0;
        }
        (stream.learns, stream.price, stream.most) = (true, 500, 8192);
        self.lists.count = 0;
        let (last, rounds) = last_lengths(effort);
        let last = &last[..rounds];
        let mut next = from.max(FRONT).min(input.len());
        let (mut at, mut useful) = (if known { input.len() } else { next }, 0);
        // Before the first of the chunks that wait, the matches went to `start`, and there were so many.
        let (mut chunks, mut waiting, mut start) = ([Chunk::new(0, 0, 1); WAITING], 0, (0, 0));
        // Whether the encoder still waits for the last matches
        let mut open = !known;
        loop {
            let limit = input.len().min(from + BLOCK_MAX - CHUNK);
            let same = if waiting == 0 { repeated(&input[..limit], at, self.goes_on) } else { 0 };
            if same > 0 {
                self.lists.go_on(at - from, at + same - from, self.goes_on);
                at += same;
                // Whatever comes later finds its matches in the last one of the repeated parts.
                useful = at - self.goes_on;
            }
            if next < input.len() {
                let Many { found, tables, longs, known, .. } = &mut *self;
                let known = &mut known[waiting % WAITING];
                let chunk = known.chunk(cpu, found, tables, effort.rounds, &stream.segment, next, useful);
                next += chunk.size;
                // Only for the first chunk of a part, it's sure that the matches don't change any more.
                if at < next || waiting > 0 {
                    prof!(ends, long::find(cpu, longs, found, known, effort.rounds, &chunk, input.len() - chunk.from));
                    if waiting == 0 {
                        start = (at, self.lists.count);
                    }
                    chunks[waiting % WAITING] = chunk;
                    at = self.path(cpu, last, chunk, waiting, at, from, input.len());
                    waiting += 1;
                }
            }
            let done = next == input.len();
            if open && (done || next + CHUNK > from + PART || waiting == WAITING) {
                for _ in 1..if waiting > 0 { effort.passes } else { 1 } {
                    stream.preview(at, &self.lists.matches(from), |stream| self.prices.update(stream, true))?;
                    (at, self.lists.count) = start;
                    if let Some(end) = self.lists.end[..start.1].last_mut() {
                        *end = (at - from) as u32;
                    }
                    for (number, &chunk) in chunks[..waiting].iter().enumerate() {
                        at = self.path(cpu, last, chunk, number, at, from, input.len());
                    }
                }
                prof!(encode, stream.add(at, &self.lists.matches(from)))?;
                prof!(prices, self.prices.update(stream, false));
                (from, self.lists.count, waiting, open) = (at, 0, 0, at < input.len());
            }
            if done {
                return Ok(());
            }
        }
    }

    /// Finds the best way through a chunk from `at` on, and returns where its last match ends. Its matches were kept in this
    /// place. The part begins at `from`, and the input ends at `end`.
    #[inline(never)]
    fn path(&mut self, cpu: Cpu, last: &[u8], chunk: Chunk, place: usize, at: usize, from: usize, end: usize) -> usize {
        let next = chunk.from + chunk.size;
        if at >= next {
            return at;
        }
        let Many { found, known, path, lists, prices, .. } = self;
        let known = &known[place % WAITING];
        prof!(price, literals(cpu, &mut path.literal, found, prices, &chunk));
        prof!(path, path::find(cpu, path, known, last, prices));
        let at = prof!(walk, path::walk(cpu, path, known, &chunk, at, from, end, lists));
        self.goes_on = lists.offset_at(end.min(next + MAX_MATCH) - from);
        at
    }
}
