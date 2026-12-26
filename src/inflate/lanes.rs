//! Decoding one block in several places at once.
//!
//! A decoder has to finish one symbol to know where the next one starts, so it mostly waits for its own table lookups.
//! But a decoder that starts at a wrong bit position soon falls into step with the right one, after about 8 steps on
//! average. So here, [`LANES`] decoders start at evenly spaced positions of the block and run side by side.
//!
//! A lane doesn't write any output, as it knows neither where that would go nor whether its first symbols are right. It
//! only leaves a record per step (see `replay/mod.rs`). It runs on into the next lane's part until it comes to a position where
//! that one has started a step, too: from there on, the next lane's records are right. (With most codes that happens soon,
//! but if nearly all symbols have codes of the same length, it can take long, or forever. `Tables::lanes_fit` is false for
//! the obvious cases, and [`run`] notices the others.) The records of the parts that belong together are then
//! turned into output by the replay.
//!
//! One step is a litlen entry (up to three literals, a length, or both) and the offset after it. The lanes take a batch of
//! steps without a branch. One that comes to a step that the tables can't resolve stays there until the batch is over, and
//! the general way of decoding helps it on.
//!
//! Nobody knows in advance where the block ends, so the lanes start with a guess (see [`Parallel::block`]). One of them will then
//! come to the end. The ones behind it have worked for nothing. If the block is longer than expected, more rounds follow.
use super::DecompressError::{self, NoSpace};
use super::header::Codes;
use super::input::Input;
#[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
use super::lanes_plain::{Cpu, Loop, Window, take_steps};
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use super::lanes_x86::{Cpu, Loop, Window, take_steps};
use super::replay::{self, End, replay};
use super::single::{self, Output};
use super::step_bits::STEP_MAX;
use super::store::{BATCH, GROUP, STRIDE, Store, complete, help, move_up, walk};
use super::tables::*;
use crate::common::WINDOW_SIZE;
use crate::mem::get;
use alloc::boxed::Box;
use core::hint::black_box;
use core::ops::Range;

pub(super) const LANES: usize = 10;
const ALL_LANES: u32 = (1 << LANES) - 1;
const BATCH_MIN: u32 = 16;
/// The most bits of input for a round: positions in bytes fit in 16 bits.
const ROUND_BITS: u32 = 8 << 16;
const SEGMENTS_MAX: usize = 64;
/// In the place of the last segment is what comes behind all of them.
const NONE: u32 = SEGMENTS_MAX as u32 - 1;
/// The shortest rest of a segment that is worth sharing with another lane, in bits
const SPLIT_MIN: u32 = 1000;
/// After so many steps, a lane is taken at its word if it says that the block has ended. Most of them have fallen into step
/// then, and the end of the block is a rare symbol even for the others.
const IN_STEP: u32 = 32;
/// If a lane goes on for so many steps without meeting the next one, this counts as a failure, and again after every batch.
const LATE: u32 = 200;
const FAILURES_MAX: u32 = 2;
/// Less input than this isn't worth it, in bits. (On Neoverse N2, it takes four times as much as elsewhere.) If the lanes don't have
/// their memory yet and this could be the only use of it, it has to be more, because new memory takes time.
const INPUT_MIN: u64 = if ARM_SERVER { 48 << 10 } else { 12 << 10 };
const INPUT_MIN_NEW: u64 = 64 << 10;
const OUTPUT_MIN: usize = 1024;
/// Neither are blocks that probably have less bits than this. They start without lanes, which take over if a block turns out to
/// be longer. That is checked whenever there is so much more output.
const BLOCK_MIN: u64 = if ARM_SERVER { 62 << 10 } else { 16 << 10 };
const PART: usize = 4096;
/// The shortest round
const ROUND_MIN: u64 = 8 << 10;
/// From so many bits on, a block is worth the larger tables, with two symbols in many entries.
const LARGE_MIN: u64 = 8 << 10;
/// A block with less steps isn't worth it, either.
const USEFUL_MIN: u64 = 500;

zeroable! {
    /// Everything that the lanes write
    #[repr(C, align(64))]
    pub(super) struct Lanes {
        store: Store,
        /// The end of the input, if the loop needs a copy of it
        window: Window,
        /// The output, if the replay needs a copy of it because it is a small one
        out: replay::Window,
    }
}

/// A number for each lane. The others aren't used, but so there are no checks for an index that is taken modulo 16.
pub(super) type PerLane = [u32; 16];

/// What the lanes are doing. Positions are in bits from the round's first byte on.
#[repr(C)]
pub(super) struct State {
    /// Where the next step starts
    pub(super) pos: PerLane,
    /// The number of its record
    pub(super) step: PerLane,
    /// Where the next segment starts, or 0 for a lane without work
    goal: PerLane,
    /// The segment that the lane works on, or has worked on last
    segment: PerLane,
}

impl State {
    pub(super) const NEW: State = State { pos: [0; 16], step: [0; 16], goal: [0; 16], segment: [0; 16] };

    /// The one of these lanes that has most left until its goal, and how much that is
    #[inline(always)]
    fn slowest(&self, busy: u32) -> (usize, u32) {
        // Both are in one number.
        let left = |k: usize| self.goal[k].saturating_sub(self.pos[k]) << 4 | k as u32;
        let most = Bits(busy).fold(0, |most, k| most.max(left(k)));
        (most as usize % 16, most >> 4)
    }
}

/// A part of the block that one lane decodes
#[derive(Clone, Copy)]
struct Segment {
    lane: u32,
    /// Its records are those from number `step` to `last` of the lane. They go from bit `pos` to `end`. Once the segment in
    /// front has met this one, `step` and `pos` say where. There are always [`GROUP`] unused records in front of a segment's.
    step: u32,
    last: u32,
    pos: u32,
    end: u32,
    /// The segment behind it, or [`NONE`]
    next: u32,
}

impl Segment {
    /// Whether one of its steps starts at bit `to`. If so, it starts there from now on.
    #[inline(never)]
    fn met(&mut self, w: &Work, store: &Store, to: u32) -> bool {
        count!(meets, 1);
        (self.step, self.pos) = walk(store, w.t, self.lane, self.step..self.last, self.pos, to);
        self.pos == to
    }
}

/// The numbers of the lanes whose bits are set. (Loops over the lanes use this because the compiler would unroll them otherwise.)
struct Bits(u32);
impl Iterator for Bits {
    type Item = usize;
    #[inline(always)]
    fn next(&mut self) -> Option<usize> {
        let k = self.0.trailing_zeros() as usize % 16;
        self.0 &= self.0.checked_sub(1)?;
        Some(k)
    }
}

/// What a round works on
struct Work<'a> {
    t: &'a Tables<'a>,
    /// The loop, and the input from the round's first byte on
    steps: Loop<'a>,
    /// The most steps in a batch
    batch: u32,
    /// Steps per bit * 65536
    density: u32,
}

impl Work<'_> {
    /// About how many steps there are in so many bits
    fn steps_in(&self, bits: u32) -> u32 {
        (bits as u64 * self.density as u64 >> 16) as u32
    }
}

/// The lanes at work
#[repr(C)]
struct Round {
    /// Bit k says whether lane k has work.
    busy: u32,
    /// The number of segments
    num: u32,
    /// The steps of all lanes, and how many of them needed help
    steps: u32,
    helped: u32,
    failures: u32,
    lanes: State,
    segments: [Segment; SEGMENTS_MAX],
}

impl Round {
    const NEW: Round = Round {
        busy: 0,
        num: 0,
        steps: 0,
        helped: 0,
        failures: 0,
        lanes: State::NEW,
        segments: [Segment { lane: 0, step: 0, last: 0, pos: 0, end: 0, next: 0 }; SEGMENTS_MAX],
    };

    /// Gives a lane something to do: the segment in front of `next`, from bit `pos` on, with records from `step` on. The caller
    /// makes sure that there aren't too many segments.
    #[inline(never)]
    fn start(&mut self, lane: u32, step: u32, pos: u32, next: u32) {
        let (k, goal, num) = (lane as usize % 16, self.at(next).pos, self.num);
        *self.at(num) = Segment { lane, step, last: 0, pos, end: 0, next };
        (self.lanes.pos[k], self.lanes.step[k]) = (pos, step);
        (self.lanes.goal[k], self.lanes.segment[k]) = (goal, num);
        self.busy |= 1 << k;
        self.num += 1;
    }

    fn at(&mut self, segment: u32) -> &mut Segment {
        &mut self.segments[segment as usize % SEGMENTS_MAX]
    }
    /// The segment that lane k works on. Its `last` and `end` are only up to date after [`write_down`](Round::write_down).
    fn of(&mut self, k: usize) -> &mut Segment {
        self.at(self.lanes.segment[k % 16])
    }
    #[inline(never)]
    fn write_down(&mut self, lanes: u32) {
        for k in Bits(self.busy & lanes) {
            let (last, end) = (self.lanes.step[k], self.lanes.pos[k]);
            let s = self.of(k);
            (s.last, s.end) = (last, end);
        }
    }

    /// Segment h isn't needed any more, and neither are its records. Returns the one behind it.
    fn drop(&mut self, h: u32) -> u32 {
        let s = self.at(h);
        (s.last, s.end) = (s.step, s.pos);
        let (lane, next) = (s.lane, s.next);
        if self.lanes.segment[lane as usize % 16] == h {
            self.busy &= !(1 << lane);
        }
        next
    }

    /// Lane k has come to the next segment, or to the end of the block. If it has met that segment, its work is done. If not, it
    /// goes on until it does, or until the end if there is none.
    fn join(&mut self, w: &Work, store: &Store, k: usize, is_end: bool) {
        self.write_down(1 << k);
        let Segment { end, mut next, .. } = *self.of(k);
        while next != NONE {
            // What is behind the end of the block isn't needed. (Without the hint, there would be a copy of the loop for that.)
            if !black_box(is_end) {
                let lane = self.at(next).lane;
                self.write_down(1 << lane);
                if prof!(meet, self.at(next).met(w, store, end)) {
                    break;
                }
                // The two can still meet if the other one is working on it, or if this lane isn't behind its last record.
                let s = *self.at(next);
                let is_done = self.lanes.segment[s.lane as usize % 16] != next || self.busy >> s.lane & 1 == 0;
                if end < if is_done { s.end } else { self.at(s.next).pos } {
                    self.failures += (w.steps_in(end - self.lanes.goal[k]) > LATE) as u32;
                    return;
                }
                // It went through all of the next segment without meeting it, so that one isn't needed, either.
                self.failures += 1;
                count!(failed, 1);
            }
            next = self.drop(next);
            self.lead_to(k, next);
        }
        self.busy &= !(1 << k);
    }

    /// From now on, lane k goes to segment `next`.
    fn lead_to(&mut self, k: usize, next: u32) {
        self.lanes.goal[k] = self.at(next).pos;
        self.of(k).next = next;
    }
}

lanes_fn! {
    /// Lets the idle lanes take over parts of what the slowest ones have left. Returns how much the slowest one has then.
    fn share(r: &mut Round, w: &Work) -> u32 {
        let mut idle = Bits(ALL_LANES & !r.busy);
        loop {
            let (slowest, left) = r.lanes.slowest(r.busy);
            let Some(k) = idle.next() else { return left };
            // Without work, it stays near the start, where it can read safely, and doesn't touch the records that it has written.
            let step = r.of(k).last;
            (r.lanes.pos[k], r.lanes.step[k]) = (0, step);
            // It takes half of that. At the start, the first lane has everything, and then all get the same.
            let part = left / (LANES as u32 + 1).saturating_sub(r.num).max(2);
            let step = step + GROUP as u32;
            // There has to be enough room for its records.
            let last = step + w.steps_in(part) * 5 / 4 + 3 * BATCH as u32;
            if part < SPLIT_MIN / 2 || r.num == NONE || last > STRIDE as u32 {
                continue;
            }
            let (num, pos) = (r.num, r.lanes.goal[slowest] - left + part);
            let next = r.of(slowest).next;
            r.start(k as u32, step, pos, next);
            r.lead_to(slowest, num);
        }
    }
}

lanes_fn! {
    /// Runs the lanes from bit `begin` to `end`, or to the end of the block if that comes first. Then the segments are in order,
    /// starting with segment 0. It is over early if lanes don't meet: with some codes, that practically never happens, for
    /// example if the data is one match after the other with always the same length and offset.
    fn run(r: &mut Round, w: &Work, store: &mut Store, begin: u32, end: u32) {
        r.at(NONE).pos = end;
        r.start(0, GROUP as u32, begin, NONE);
        // The steps in which a lane was stuck already
        let mut lost = 0;
        while r.busy != 0 && r.failures <= FAILURES_MAX {
            // Don't go on for longer than it probably takes until all of them have met.
            let enough = w.steps_in(share(w.steps.cpu, r, w)) + BATCH_MIN;
            let (n, stuck) = take_steps(w.steps.cpu, &w.steps, w.t, &mut r.lanes, store, w.batch.min(enough));
            if n == 0 {
                break; // There is no input or no room for records left.
            }
            r.steps += n * LANES as u32;

            let mut ended = 0;
            for k in Bits(stuck & r.busy) {
                r.helped += 1;
                let step = r.lanes.step[k];
                let is_end = help(w.steps.cpu, store, w.t, w.steps.input(), &mut r.lanes, k, n);
                lost += step - r.lanes.step[k];
                // The first segment starts at the block's real position, so its end is always the real one.
                if is_end && (r.lanes.segment[k] == 0 || r.lanes.step[k] - r.of(k).step > IN_STEP) {
                    ended |= 1 << k;
                }
            }
            for k in Bits(r.busy) {
                let is_end = ended >> k & 1 != 0;
                // One of the others may have found out that it isn't needed.
                if (is_end || r.lanes.pos[k] >= r.lanes.goal[k]) && r.busy >> k & 1 != 0 {
                    r.join(w, store, k, is_end);
                }
            }
            if lost > r.steps / 8 * 7 && r.steps > (LANES * BATCH) as u32 {
                break; // Nearly every step needs help, which the other loop is better at.
            }
        }
        r.write_down(ALL_LANES);
        count!(segments, r.num);
        count!(steps, r.steps);
        count!(fixes, r.helped);
    }
}

/// Whether there is enough left to do
fn enough(s: &Input, out: &Output, min: u64) -> bool {
    s.end.saturating_sub(s.pos) >= min && out.max.saturating_sub(out.at) >= OUTPUT_MIN
}

#[inline(never)]
fn copy_part(to: &mut [u8], from: &[u8], part: Range<usize>) {
    to[part.clone()].copy_from_slice(&from[part]);
}

/// Decodes the blocks of a stream with lanes, where these are worth it. This is what it has to remember between two of them, or
/// between two parts of a block, if the input comes in pieces.
pub(super) struct Parallel {
    /// How many symbols the last two blocks had, and the bits of the codes for their ends
    last: [(u32, u32); 2],
    /// How many symbols this block probably has
    symbols: u32,
    /// About how many bits a symbol of this block has, times 1024
    symbol_bits: u32,
    /// The bits of this block so far
    size: u64,
    /// How often lanes got stuck in the last round, per 65536 steps
    stuck: u32,
    /// This block and so many more, less one, are decoded without lanes, because they didn't work well.
    pause: u8,
    next_pause: u8,
    /// A round of this block has been in vain.
    has_failed: bool,
    /// So much of a small output has been copied for the replay.
    copied: usize,
    /// This is the start of the first stream.
    pub(super) is_first: bool,
}

impl Parallel {
    pub(super) const fn new(is_first: bool) -> Parallel {
        Parallel {
            // At first, blocks are as long as those of zlib and many others.
            last: [(16384, 32); 2],
            symbols: 16384,
            symbol_bits: 1,
            size: 0,
            stuck: 150,
            pause: 0,
            next_pause: 0,
            has_failed: false,
            copied: 0,
            is_first,
        }
    }

    /// Guesses how many symbols a new block has.
    ///
    /// Nobody knows how long it is. But a compressor makes codes to fit what the block has, and the end comes up once: a code of n
    /// bits for it says that there are about 2^n symbols. There are hardly ever less, and mostly up to four times as many. (If hardly
    /// any other symbol is as rare, it can be a lot more.) Many compressors end a block after always the same number of symbols, or
    /// take turns with long and short ones. So this one probably has as many as that of the last two whose code is most like it. But if
    /// the codes for the ends aren't equally long, the number has to fit the code.
    fn begin(&mut self, codes: &Codes, is_last: bool) {
        let end_bits = codes.end_bits;
        let [a, b] = self.last.map(|(_, bits)| bits.abs_diff(end_bits));
        self.symbols = self.last[(b < a) as usize].0;
        if a.min(b) > 0 {
            let n = end_bits % 16;
            let is_sure = codes.litlen().count(n as usize) > 2;
            let most = match (is_sure, is_last) {
                (true, false) => 3 << n,
                (true, true) => 1 << n,
                (false, true) => 16 << n,
                (false, false) => u32::MAX,
            };
            self.symbols = self.symbols.clamp(1 << n, most);
        }
        self.symbol_bits = 8 << 10; // This is enough to decide.
        (self.size, self.has_failed) = (0, false);
        self.pause = self.pause.saturating_sub(1);
    }

    /// About how many bits this block has
    fn expected(&self) -> u64 {
        self.symbols as u64 * self.symbol_bits as u64 >> 10
    }

    /// Decodes a block whose codes are in `t`, with lanes where these are worth it, or as much of it as the input and the room for
    /// the output allow. The next call then goes on there. `is_new` says that this is the first one for the block.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn block(
        &mut self,
        lanes: &mut Option<Box<Lanes>>,
        t: &mut Small,
        large: &mut Option<Box<Large>>,
        mut is_new: bool,
        is_last: bool,
        s: &mut Input,
        out: &mut Output,
    ) -> Result<(), DecompressError> {
        if is_new {
            self.begin(&t.codes, is_last);
        }
        // Where the block starts. That can be in front of this piece of the input, so differences wrap around.
        let start = s.position().wrapping_sub(self.size);
        let min = if lanes.is_none() && self.is_first { INPUT_MIN_NEW } else { INPUT_MIN };
        let result = loop {
            let max = out.max;
            let is_enough = enough(s, out, min);
            if is_new || is_enough {
                let (mut expected, mut left) = (self.expected(), u64::MAX);
                if !s.more {
                    // Every symbol makes at least one byte.
                    expected = expected.min(8 * (max - out.at) as u64);
                    left = s.end.saturating_sub(s.pos);
                }
                // The input probably ends with the last block, unless there is much more of it.
                let is_rest = is_last && left < 8 * expected;
                if is_rest {
                    expected = left;
                }
                let is_long = is_rest || expected.max(s.position().wrapping_sub(start)) >= BLOCK_MIN;
                // Large tables are for blocks that are probably long, or have turned out to be.
                let is_large = if is_new { expected.min(left) >= LARGE_MIN } else { is_long };
                let more = if is_large { get(large) } else { None };
                if is_new || more.is_some() && t.are_small() {
                    prof!(tables, t.build(more));
                    is_new = false;
                }
                if is_enough {
                    if !is_long {
                        // See first whether it is as short as expected.
                        out.max = max.min(out.at + PART);
                    } else if Loop::WORKS
                        && t.lanes_fit
                        && let (Some(large), Some(cpu)) = (large.as_deref_mut(), Loop::cpu())
                        && self.in_lanes(cpu, lanes, &mut t.with(large), start, is_rest, s, out)
                    {
                        break Ok(());
                    }
                }
            }
            let result = prof!(single, single::decode(t.view(large.as_deref()), s, out));
            let is_all = out.max == max;
            out.max = max;
            if is_all || result != Err(NoSpace) {
                break result;
            }
        };
        self.size = s.position().wrapping_sub(start);
        if result.is_ok() {
            let symbols = self.size.min(1 << 21) * 1024 / self.symbol_bits as u64;
            self.last = [(symbols as u32, t.codes.end_bits), self.last[0]];
        }
        result
    }

    /// Decodes the rest of a block for as long as lanes are worth it. The block has started at bit `start`. `is_rest` says that it
    /// probably is all that is left of the input. Returns whether it has ended. If it hasn't, what is left (maybe all of it) has to be
    /// decoded in another way, which also finds out what is wrong with invalid data.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn in_lanes(
        &mut self,
        cpu: Cpu,
        lanes: &mut Option<Box<Lanes>>,
        t: &mut Tables,
        start: u64,
        is_rest: bool,
        s: &mut Input,
        out: &mut Output,
    ) -> bool {
        if self.pause > 0 {
            return false;
        }
        if !t.is_ready {
            prof!(tables, build_for_lanes(cpu, t));
        }
        let t = &*t;
        self.symbol_bits = t.symbol_bits.max(1); // This is more exact.
        if t.longer[1] > 1 << 14 {
            return false; // Most of the work is copying, which the other loop does with less steps in between.
        }
        let density = 65536 * 820 / self.symbol_bits; // A step has about 1.25 symbols.
        // The records have room for a round of this length even if every step is only one symbol. That is rare, so there is
        // some room for local differences, too.
        let round_max =
            (((STRIDE - 4 * BATCH) * LANES) as u32 / 64 * self.symbol_bits / 16).min(ROUND_BITS / 4 * 3) | 1;
        let so_far = |s: &Input| s.position().wrapping_sub(start);
        // Somewhat more than expected: the end then nearly always is in the last lane's part.
        let expected = if is_rest { so_far(s) + s.end - s.pos } else { self.expected() / 20 * 21 };
        let (mut all_useful, mut all) = (0, 0);
        let Some(Lanes { store, window, out: copy }) = get(lanes) else { return false };

        loop {
            let data = &s.data[(s.pos >> 3) as usize..];
            let begin = s.pos as u32 & 7; // Positions are in bits from the round's first byte on.
            let base = s.pos - begin as u64;
            let last = (s.end - base).min(ROUND_BITS as u64) as u32 - 64;

            // If the block is longer than expected, nobody knows how much, so each round goes on for a part of what has been.
            let done = so_far(s);
            let way = expected.saturating_sub(done).max(done / 2).clamp(ROUND_MIN, 1 << 24) as u32;
            let way = way / (way / round_max + 1);
            let end = (begin + way).min(last - BATCH_MIN * STEP_MAX);
            let last = last.min(end + BATCH as u32 * STEP_MAX);
            let Some(steps) = Loop::new(cpu, data, last, window) else { return false };
            // Short batches cost time between them. In long ones, a lane that is stuck has to wait for longer. This is close to the
            // best length, which is about the square root of 8 * the number of steps per such lane.
            let batch = (BATCH as u32).saturating_sub(self.stuck / 16).max(BATCH_MIN);
            let w = Work { t, steps, batch, density };

            let mut r = Round::NEW;
            count!(rounds, 1);
            prof!(lanes, run(cpu, &mut r, &w, store, begin, end));
            self.stuck = (r.helped << 16) / r.steps.max(1);

            // The replay needs an output of a certain size.
            let first = out.at;
            let is_small = out.data.len() < copy.len();
            if is_small {
                copy_part(copy, out.data, self.copied.max(first.saturating_sub(WINDOW_SIZE))..first);
            }
            let whole = if is_small { &mut *copy } else { &mut *out.data };
            let mut whole = Output { data: whole, at: first, max: out.max };

            // Follow the right track from segment to segment. The replay does its records in groups, so what is left over from
            // a segment goes in front of the next one's records.
            let (mut g, mut useful, mut before) = (0, 0, 0);
            let end = loop {
                let v = *r.at(g);
                let next = *r.at(v.next);
                let met = v.next != NONE && next.pos == v.end;
                let first = v.step - before;
                let left = if met { (v.last - first) % GROUP as u32 } else { 0 };
                complete(cpu, store, t, v.lane, v.step..v.last);
                let records = store.records(v.lane, first..v.last - left);
                let (n, end) = prof!(replay, replay(cpu, t, records, &mut whole));
                useful += n as u32;
                if end != End::Done {
                    // The end of the block belongs to it, but whatever else it was, somebody else has to look at. Nearly always, there
                    // is nothing behind it.
                    let steps = first + n as u32 + (end == End::Block) as u32..v.last;
                    s.pos = base + (v.end - walk(store, t, v.lane, steps, 0, u32::MAX).1) as u64;
                    break end;
                }
                s.pos = base + v.end as u64;
                if !met {
                    break end;
                }
                if left > 0 {
                    move_up(cpu, store, (v.lane, v.last), (next.lane, next.step));
                }
                (g, before) = (v.next, left);
            };
            out.at = whole.at;
            if is_small {
                copy_part(out.data, copy, first..out.at);
                self.copied = out.at;
            }
            count!(useful, useful);
            #[cfg(test)]
            tests::FROM_LANES.set(tests::FROM_LANES.get() + out.at - first);
            let has_ended = end == End::Block;
            // Was most of the work for nothing? Lanes are worse than none if less than an eighth of the steps is useful. If a short
            // block has ended, it has to be half of them, because there was other work, too.
            (all_useful, all) = (all_useful + useful as u64, all + r.steps as u64);
            let is_in_vain =
                if has_ended { all_useful < USEFUL_MIN && 2 * all_useful <= all } else { 8 * useful <= r.steps };
            if !is_in_vain {
                self.next_pause = 0;
            } else if has_ended || self.has_failed {
                // If that happens again and again, do without lanes for a while.
                self.pause = self.next_pause + 1;
                self.next_pause = (self.next_pause * 2 + 1).min(15);
                return has_ended;
            } else {
                self.has_failed = true; // Once can be bad luck.
            }
            if end != End::Done || !enough(s, out, INPUT_MIN) {
                return has_ended;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::input::peek;
    use super::super::input::{TAIL_MAX, TAIL_PAD};
    use super::*;
    use crate::common::EOB;
    use crate::mem::zeroed;
    use crate::{Compressor, Format};
    use alloc::vec::Vec;
    use core::cell::Cell;

    std::thread_local! {
        /// The bytes of output that lanes have made in this thread
        pub(super) static FROM_LANES: Cell<usize> = const { Cell::new(0) };
    }

    /// Pseudo-random numbers below `n`
    struct Random(u64);
    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(0xd134_2543_de82_ef95).wrapping_add(1);
            ((self.0 >> 32) * n as u64 >> 32) as usize
        }
    }

    /// The code lengths of `used` of `num` symbols: a complete code, more or less skewed, or as flat as possible
    fn code(rng: &mut Random, num: usize, used: usize) -> Vec<u8> {
        let mut leaves = alloc::vec![1u8, 1];
        let skew = rng.below(5);
        while leaves.len() < used {
            let tries = (0..=skew).map(|_| rng.below(leaves.len()));
            let deep = tries.max_by_key(|&i| leaves[i]).unwrap();
            let i = if skew == 4 { (0..leaves.len()).min_by_key(|&i| leaves[i]).unwrap() } else { deep };
            if leaves[i] < 15 {
                leaves[i] += 1;
                leaves.push(leaves[i]);
            }
        }
        let mut lens = alloc::vec![0; num];
        while let Some(&n) = leaves.last() {
            let i = rng.below(num);
            if lens[i] == 0 && !(num == 288 && i > 285) {
                lens[i] = n;
                leaves.pop();
            }
        }
        lens
    }

    /// The memory for the tables of a block
    struct Memory(Box<Small>, Option<Box<Large>>);
    impl Memory {
        fn new() -> Memory {
            Memory(zeroed().unwrap(), zeroed())
        }
        fn set(&mut self, mut lens: Vec<u8>, offset: Vec<u8>) {
            lens.extend(offset);
            self.0.codes.set(288, 318, |sym| lens[sym] as usize);
        }
        fn build(&mut self) -> Tables<'_> {
            let Memory(small, large) = self;
            small.build(large.as_deref_mut());
            small.with(large.as_mut().unwrap())
        }
    }

    /// Two outputs in which each of the first 32 KB says where it is: in one the low part of that, in the other the high one
    struct Outputs([Vec<u8>; 2]);
    impl Outputs {
        fn new() -> Outputs {
            let size = size_of::<replay::Window>().max(WINDOW_SIZE + 512);
            Outputs([0, 8].map(|shift| (0..size).map(|i| (i >> shift) as u8).collect()))
        }
        /// What a step writes behind them
        fn after(&mut self, mut step: impl FnMut(&mut [u8], &mut usize) -> End) -> (End, [Vec<u8>; 2]) {
            let mut end = End::Done;
            let new = self.0.each_mut().map(|out| {
                let mut at = WINDOW_SIZE;
                end = step(out, &mut at);
                out[WINDOW_SIZE..at].to_vec()
            });
            (end, new)
        }
    }

    /// Lanes that start anywhere in random data, with random codes, leave the records that single steps would.
    #[test]
    fn records_are_right() {
        let (rounds, batches) = if cfg!(miri) { (2, 2) } else { (40, 6) };
        let mut rng = Random(1);
        let mut outputs = Outputs::new();
        let mut memory: Box<Lanes> = zeroed().unwrap();
        let Lanes { store, window, .. } = &mut *memory;
        let mut tables = Memory::new();
        for round in 0..rounds {
            let (litlen, offset) = (2 + rng.below(280), 2 + rng.below(28));
            tables.set(code(&mut rng, 288, litlen), code(&mut rng, 30, offset));
            let mut t = tables.build();
            let Some(cpu) = Loop::cpu() else { return }; // There is none on x86-64 without AVX2.
            build_for_lanes(cpu, &mut t);
            let data: Vec<u8> = (0..5000).map(|_| rng.below(256) as u8).collect();
            let steps = Loop::new(cpu, &data, data.len() as u32 * 8 - 64, window).unwrap();
            let mut sizes: Vec<u32> = (1..batches).map(|_| 8 * (1 + rng.below(BATCH / 8)) as u32).collect();
            sizes.push(BATCH as u32);
            // Every other time, the last records are at the end of the store.
            let start = (STRIDE as u32 - sizes.iter().sum::<u32>()) * (round % 2);
            let mut lanes = State::NEW;
            for (pos, step) in lanes.pos.iter_mut().zip(&mut lanes.step) {
                (*pos, *step) = (rng.below(8000) as u32, start);
            }
            for n in sizes {
                let (mut pos, first) = (lanes.pos, lanes.step);
                let (taken, stuck) = take_steps(cpu, &steps, &t, &mut lanes, store, n);
                assert_eq!(taken, n);
                for k in 0..LANES {
                    let at_end = stuck >> k & 1 != 0 && help(cpu, store, &t, &data, &mut lanes, k, n);
                    let mut end = false;
                    let (first, last) = (first[k], lanes.step[k]);
                    assert!(last > first && last <= first + n);
                    // A segment can start anywhere.
                    let before = rng.below((first - start) as usize + 1) as u32;
                    complete(cpu, store, &t, k as u32, first - before..last);
                    for i in first..last {
                        let b = peek(&data, pos[k] as u64);
                        let step = t.step(b);
                        let is_valid = step.len == 0 || step.offset != 0;
                        let mut bits = if is_valid { step.bits } else { 1 };
                        let mut literals = (step.entry >> 16).to_le_bytes()[..step.num_literals].to_vec();
                        // With literals that fit in an entry, there can be another one.
                        if MORE_LITERALS
                            && let Step { len: 0, num_literals: 1.., bits: 1..=12, .. } = step
                            && let (e, _) = t.codes.litlen().find(&[], b >> bits)
                            && let (literal, n @ 1..=8, 1) = ((e >> 16) as u8, e & 63, e >> 6 & 3)
                        {
                            literals.push(literal);
                            bits += n;
                        }
                        let expected = outputs.after(|out, at| {
                            if !is_valid {
                                return End::Other;
                            }
                            let start = *at + literals.len();
                            out[*at..start].copy_from_slice(&literals);
                            if start + step.len == *at {
                                return End::Block;
                            }
                            *at = start + step.len;
                            for i in start..*at {
                                out[i] = out[i - step.offset];
                            }
                            End::Done
                        });
                        let found = outputs.after(|out, at| {
                            let max = out.len();
                            let mut o = Output { data: out, at: *at, max };
                            let end = replay(cpu, &t, store.records(k as u32, i..i + 1), &mut o).1;
                            *at = o.at;
                            end
                        });
                        assert_eq!(found, expected, "round {round}, lane {k}, step {i}");
                        end = i + 1 == last && matches!(expected.0, End::Block);
                        assert_eq!(walk(store, &t, k as u32, i..i + 1, 0, u32::MAX), (i + 1, bits));
                        pos[k] += bits;
                    }
                    assert_eq!((pos[k], end), (lanes.pos[k], at_end));
                }
            }
        }
    }

    /// Idle lanes get work for as long as there is room for another segment. The last place belongs to what is behind all of them.
    #[test]
    fn segments_run_out() {
        let Some(cpu) = Loop::cpu() else { return };
        let mut memory: Box<Lanes> = zeroed().unwrap();
        let mut tables = Memory::new();
        tables.set(alloc::vec![9; 288], alloc::vec![5; 30]);
        let t = tables.build();
        let data = alloc::vec![0; 100];
        let steps = Loop::new(cpu, &data, data.len() as u32 * 8 - 64, &mut memory.window).unwrap();
        let w = Work { t: &t, steps, batch: BATCH as u32, density: 256 };
        for free in 1..LANES as u32 + 2 {
            let mut r = Round::NEW;
            r.at(NONE).pos = ROUND_BITS;
            r.num = NONE - free;
            r.start(0, GROUP as u32, 0, NONE);
            share(cpu, &mut r, &w);
            assert_eq!((r.num, r.at(NONE).pos), (NONE.min(NONE - free + LANES as u32), ROUND_BITS));
            assert_eq!(r.busy.count_ones(), free.min(LANES as u32));
        }
    }

    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Way {
        Single,
        Lanes,
        Any,
    }

    /// Random blocks come out the same as without lanes, even if these meet late or never. With too little room for the output,
    /// that is what the error says.
    #[test]
    fn blocks_are_right() {
        let (blocks, bytes) = if cfg!(miri) { (1, 0) } else { (300, 20000) };
        let mut rng = Random(2);
        let mut tables = Memory::new();
        let mut lanes: Option<Box<Lanes>> = zeroed();
        let mut in_vain = 0;
        for block in 0..blocks {
            let (used, offsets) = (2 + rng.below(285), 2 + rng.below(28));
            let (mut litlen, offset) = (code(&mut rng, 288, used), code(&mut rng, 30, offsets));
            // The end of the block should come late.
            let last = (0..288).max_by_key(|&i| litlen[i]).unwrap();
            litlen.swap(EOB, last);
            tables.set(litlen, offset);
            let num = 3000 + rng.below(bytes + 1);
            let data: Vec<u8> = (0..num).map(|_| rng.below(256) as u8).collect();
            // About how many symbols it has. That is wrong, of course.
            let symbols = [0, rng.below(1000), rng.below(20000)][block % 3] as u32;

            // The end of the block or what is wrong with it, the output, and how much of that comes from the lanes
            let mut decode = |way: Way, room: usize| {
                let mut tail = [0; TAIL_MAX + TAIL_PAD];
                let mut s = Input::new(&data, &mut tail);
                let max = WINDOW_SIZE + room;
                let mut out = alloc::vec![7; max];
                let mut o = Output { data: &mut out, at: WINDOW_SIZE, max };
                let mut parallel = Parallel::new(true);
                let mut result = Err(NoSpace);
                if way == Way::Any {
                    parallel.last[0] = (symbols, tables.0.codes.end_bits);
                    let Memory(small, large) = &mut tables;
                    result = parallel.block(&mut lanes, small, large, true, block % 2 != 0, &mut s, &mut o);
                } else if way == Way::Lanes
                    && let (mut t, Some(cpu)) = (tables.build(), Loop::cpu())
                    && enough(&s, &o, INPUT_MIN)
                    && parallel.in_lanes(cpu, &mut lanes, &mut t, 0, block % 4 == 0, &mut s, &mut o)
                {
                    result = Ok(());
                }
                let made = o.at - WINDOW_SIZE;
                if result == Err(NoSpace) {
                    result = single::decode(tables.build().view(), &mut s, &mut o);
                }
                let at = o.at;
                out.truncate(at);
                (result.map(|_| s.skipped as u64 * 8 + s.pos), out, made)
            };
            let enough = 1 << 19;
            let expected = decode(Way::Single, enough);
            in_vain += (decode(Way::Lanes, enough).2 == 0 && num as u64 * 8 >= INPUT_MIN) as usize;
            let len = expected.1.len() - WINDOW_SIZE;
            let less = rng.below(len + 1);
            for (way, room) in [Way::Lanes, Way::Any].into_iter().flat_map(|w| [(w, enough), (w, less)]) {
                let (result, out, _) = decode(way, room);
                // If the input is also wrong or too short behind what there is room for, either error is right.
                let right = if room < len { [Err(NoSpace), expected.0.and(Err(NoSpace))] } else { [expected.0; 2] };
                assert!(right.contains(&result), "block {block}, {way:?}: {result:?} instead of {right:?}");
                // Before an error is noticed, there can be a few more or less literals.
                let num = if result.is_ok() { len } else { len.min(out.len() - WINDOW_SIZE) };
                assert!(out[WINDOW_SIZE..][..num] == expected.1[WINDOW_SIZE..][..num], "block {block}, {way:?}");
            }
        }
        // If this CPU can't run them, such as in Miri, that's always.
        assert!(!Loop::WORKS || Loop::cpu().is_none() || in_vain < 1 + blocks / 10, "{in_vain}");
    }

    /// A short message at the start of a stream doesn't keep the lanes away from what follows, however it was flushed.
    #[test]
    fn short_message_first() {
        if !Loop::WORKS || Loop::cpu().is_none() || cfg!(miri) {
            return;
        }
        // The bits of a raw stream up to where it stops with `end`, and how much of its output comes from the lanes
        let decode = |stream: &[u8], plain: &[u8], end: Result<(), DecompressError>| {
            let mut tail = [0; TAIL_MAX + TAIL_PAD];
            let (mut s, mut out) = (Input::new(stream, &mut tail), alloc::vec![0; plain.len()]);
            let mut o = Output { data: &mut out, at: 0, max: plain.len() };
            FROM_LANES.set(0);
            let mut place = super::super::Place::new(Format::Raw, false);
            assert_eq!(super::super::Engine::new().run(&mut place, &mut s, &mut o), end);
            assert!(out == plain);
            let bits = 0..s.skipped * 8 + s.pos as usize;
            (bits.map(|i| stream[i / 8] >> (i % 8) & 1).collect::<Vec<u8>>(), FROM_LANES.get())
        };
        let mut rng = Random(3);
        let words: Vec<Vec<u8>> =
            (0..1000).map(|_| (0..2 + rng.below(8)).map(|_| b'a' + rng.below(26) as u8).collect()).collect();
        let mut compressor = Compressor::new(6).unwrap();
        let (mut made, mut all) = (0, 0);
        for case in 0..36 {
            let mut plain: Vec<u8> =
                (0..[1, 50, 100, 200, 500, 3000][case % 6]).map(|_| b'0' + rng.below(10) as u8).collect();
            let mut message = compressor.compress_to_vec(Format::Raw, &plain);
            message[0] &= !1; // It isn't the last block.
            let mut stream = decode(&message, &plain, Err(DecompressError::Truncated)).0;
            match case / 6 % 3 {
                0 => {}                                             // Z_BLOCK
                1 => stream.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 0]), // Z_PARTIAL_FLUSH: an empty static block
                _ => {
                    // Z_SYNC_FLUSH and Z_FULL_FLUSH: an empty stored one
                    stream.extend([0; 3]);
                    stream.resize(stream.len().next_multiple_of(8), 0);
                    stream.extend([0; 16]);
                    stream.extend([1; 16]);
                }
            }
            let mut text = Vec::new();
            while text.len() < 200_000 {
                match rng.below(2) {
                    0 => (0..rng.below(8)).for_each(|_| text.push(b'0' + rng.below(10) as u8)),
                    _ => text.extend(&words[rng.below(words.len()).min(rng.below(words.len()))]),
                }
                text.push(b" ,.:\n"[rng.below(5)]);
            }
            stream.extend(decode(&compressor.compress_to_vec(Format::Raw, &text), &text, Ok(())).0);
            plain.extend(text);
            let bytes: Vec<u8> = stream.chunks(8).map(|b| b.iter().rev().fold(0, |all, bit| all << 1 | bit)).collect();
            made += decode(&bytes, &plain, Ok(())).1;
            all += plain.len();
        }
        // ARM servers begin a block without lanes if it isn't clear that it is a long one.
        assert!(made > all / 10 * if ARM_SERVER { 8 } else { 9 }, "{made} of {all} bytes");
    }
}
