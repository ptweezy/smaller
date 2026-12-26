//! Matches of 16 bytes and more
//!
//! Neighbouring positions of a long match mostly have the same candidate, but where a part of it was seen again later on,
//! they have others. So wherever a candidate begins that could be long, this looks how far it really goes in both
//! directions. Only one of them matters at each position: how good they are compared to each other depends on where they end
//! and on their offsets, so it is the same everywhere. What is left is a list of matches, each of them for the positions
//! from its start to that of the next one.
use super::find::*;
use super::path::TILE;
use super::simd::*;
use super::*;

/// So many long matches in a chunk are enough: that's one for each 4 bytes.
const MAX: usize = CHUNK / 4;
const EVENTS: usize = 2 * MAX;

/// Files need fewer steps of [`grow`] than this for a chunk. Without a limit, repeats with many changes would take ten times as
/// long. In unit tests, it is so low that small inputs reach it, too.
pub(super) const STEPS: usize = if cfg!(test) { CHUNK / 64 } else { CHUNK / 2 };

zeroable! {
    /// The long matches of a chunk
    pub(super) struct Longs {
        /// Where runs of positions begin that have the same candidate, which could be a long match
        runs: [u16; CHUNK + 64],
        /// The matches, as [`Long`]. In the end, they are the last ones up to `count`, and there's an empty one in front.
        list: [u64; MAX],
        first: usize,
        count: usize,
        /// The positions where they begin, and how many there are in front of each group of 64
        starts: [u64; CHUNK / 64],
        in_front: [u16; CHUNK / 64],
        /// The last event of each tile + 1, and the one before each event
        last: [u16; ROWS / TILE],
        before: [u16; EVENTS],
        events: [u64; EVENTS],
    }
}

/// A match of the bytes from `start` to `end` in the chunk, with its offset - 1
#[derive(Clone, Copy)]
struct Long {
    start: usize,
    end: usize,
    offset: u16,
}

impl Long {
    #[inline(always)]
    fn pack(self) -> u64 {
        self.start as u64 | (self.end as u64) << 16 | (self.offset as u64) << 32
    }
    #[inline(always)]
    fn unpack(x: u64) -> Long {
        Long { start: x as u16 as usize, end: (x >> 16) as u16 as usize, offset: (x >> 32) as u16 }
    }
}

/// Going back through a segment, a long match becomes possible.
pub(super) struct Event {
    pub(super) row: u8,
    pub(super) lane: u8,
    /// In how many more rows in front of this one it's possible
    pub(super) rows: u8,
    /// Its end in the segment, or behind it
    pub(super) end: u16,
    /// Its offset - 1
    pub(super) offset: u16,
}

impl Event {
    #[inline(always)]
    fn pack(self) -> u64 {
        let Event { row, lane, rows, end, offset } = self;
        row as u64 | (lane as u64) << 8 | (rows as u64) << 16 | (end as u64) << 32 | (offset as u64) << 48
    }
    #[inline(always)]
    fn unpack(x: u64) -> Event {
        Event {
            row: x as u8,
            lane: (x >> 8) as u8,
            rows: (x >> 16) as u8,
            end: (x >> 32) as u16,
            offset: (x >> 48) as u16,
        }
    }
}

simd! {
    /// Finds the long matches of a chunk. `left` is how much of the input there is from its beginning on.
    pub(super) fn find(cpu, longs: &mut Longs, found: &Found, chunk: &Chunk, left: usize) {
        let count = longs.find_runs(cpu, found, chunk.end());
        longs.extend(cpu, found, chunk.position, count, left.min(chunk.size + MAX_MATCH));
        longs.schedule(chunk.size);
    }
}

/// Compares 32 more bytes in each direction. Returns where the match begins and ends as far as known now, and whether it may go
/// on. `from` is the chunk's position in the stream. The match may not begin in front of `min`: its copy would begin before the
/// stream, where the window still has bytes of another one.
#[inline(always)]
fn grow(cpu: impl Simd, window: &Window, from: usize, long: Long, [min, max]: [usize; 2]) -> (Long, bool) {
    let Long { start, end, offset } = long;
    let [before, after] = [start.wrapping_sub(32), end].map(|i| {
        let at = (from.wrapping_add(i) as u16).wrapping_add(FRONT as u16);
        cpu.same_32(bytes_at(window, at), bytes_at(window, at.wrapping_sub(offset).wrapping_sub(1)))
    });
    let start = start.saturating_sub(before.leading_ones() as usize).max(min);
    let end = end + after.trailing_ones() as usize;
    let goes_on = (before == u32::MAX) & (start > min) | (after == u32::MAX) & (end < max);
    (Long { start, end, offset }, goes_on)
}

impl Longs {
    /// Lists where runs of positions begin that have the same candidate, and returns how many there are. All those that could be
    /// part of a longer one are left out where they can't: a position only counts if the 8 bytes in front of it are the same,
    /// too. If the next one has another match, nobody knows yet how far this one goes. Then 2 are enough: with less, there
    /// would be many more runs, but only 0.1% less output.
    #[inline(always)]
    fn find_runs<S: Simd>(&mut self, cpu: S, found: &Found, end: usize) -> usize {
        let (eight, all, need) = (cpu.all(8), cpu.all(255), cpu.all(0xc0));
        let (mut starts, mut before) = ([0; CHUNK / 64], 0);
        let starts = &mut starts[..end.min(CHUNK) / 64];
        for (b, starts) in starts.iter_mut().enumerate() {
            let [mut longs, mut sames] = [[all; 4]; 2];
            for part in 0..64 / S::N {
                let at = b * 64 + part * S::N;
                let front = cpu.load(&found.front, at);
                let (offset, next) = (cpu.load_16(&found.offset, at), cpu.load_16(&found.offset, at + 1));
                let [same, _] = cpu.packed([cpu.equal_16(offset[0], next[0]), cpu.equal_16(offset[1], next[1])]);
                let same = cpu.in_order(same);
                let open = cpu.without(cpu.equal(cpu.max(front, need), front), same);
                let open = cpu.and(open, cpu.equal(cpu.load(&found.len, at), eight));
                longs[part] = cpu.or(cpu.equal(front, all), open);
                sames[part] = same;
            }
            let long = cpu.bits(longs);
            let goes_on = long & cpu.bits(sames);
            *starts = long & !(goes_on << 1 | before);
            before = goes_on >> 63;
        }
        ones(cpu.into(), starts, 4, &mut self.runs)
    }

    /// Finds out how far the matches of the runs go in both directions, but not behind `max`, and lists those that are better
    /// than all before from where they begin on. The list begins with an empty one.
    #[inline(always)]
    fn extend<S: Simd>(&mut self, cpu: S, found: &Found, from: usize, count: usize, max: usize) {
        // The last match for each offset, or for one of those that have the same lowest bits: where it ends, and its offset
        let mut newest = [[0, u16::MAX]; 64];
        let (mut all, mut best, mut steps) = (1, 0, 0);
        for &start in &self.runs[..count] {
            let start = start as usize % CHUNK;
            let offset = found.offset[start];
            let newest = &mut newest[offset as usize % 64];
            let mut long = Long { start, end: start + found.len[start] as usize, offset };
            let min = (offset as usize + 1).saturating_sub(from);
            loop {
                let goes_on;
                (long, goes_on) = grow(cpu, &found.window, from, long, [min, max]);
                steps += 1;
                if !goes_on || steps > STEPS {
                    break;
                }
                if newest[1] == offset && newest[0] as usize >= start {
                    // This is only one more part of a match that is known already.
                    long.end = newest[0] as usize;
                    break;
                }
            }
            *newest = [long.end as u16, offset];
            let (start, end) = (long.start, long.end.min(max));
            // Each byte is worth some bits, and each bit of the offset costs one, again for every 256 bytes or so.
            let bits = 16 - offset.leading_zeros() as usize;
            let score = (1 << 16) + end * 3 - bits * (1 + end.saturating_sub(start) / 256);
            let keep = (score > best) & (end >= start + LONG) & (all < MAX - 1);
            self.list[all % MAX] = Long { start, end, offset }.pack();
            best = if keep { score } else { best };
            all += keep as usize;
        }
        self.count = all;
    }

    /// Keeps only the matches that begin in front of all later ones, and finds out for each tile what happens in it.
    #[inline(always)]
    fn schedule(&mut self, size: usize) {
        self.starts.fill(0);
        self.last.fill(0);
        let (mut first, mut next, mut events) = (self.count, size, 0);
        for i in (1..self.count).rev() {
            no_unrolling();
            let packed = self.list[i % MAX];
            let Long { start, end, offset } = Long::unpack(packed);
            if start >= next {
                continue;
            }
            first -= 1;
            self.list[first % MAX] = packed;
            self.starts[start / 64 % (CHUNK / 64)] |= 1 << (start % 64);
            // It is possible up to here, where the next one is better or less than 16 bytes of it are left.
            let to = next.min((end + 1).saturating_sub(LONG));
            next = start;
            let mut from = start;
            while from < to && events < EVENTS {
                no_unrolling();
                let (lane, begin) = (from / ROWS, from / ROWS * ROWS);
                let last = (to - 1).min(begin + ROWS - 1);
                let row = last - begin;
                let event = Event {
                    row: row as u8,
                    lane: lane as u8,
                    rows: (last - from) as u8,
                    end: (end - begin) as u16,
                    offset,
                };
                let tile = &mut self.last[row / TILE % (ROWS / TILE)];
                (self.events[events], self.before[events]) = (event.pack(), *tile);
                events += 1;
                *tile = events as u16;
                from = last + 1;
            }
        }
        self.first = first;
        self.list[(first - 1) % MAX] = 0;
        let mut sum = 0;
        for (in_front, starts) in self.in_front.iter_mut().zip(&self.starts) {
            no_unrolling();
            *in_front = sum;
            sum += starts.count_ones() as u16;
        }
    }

    /// Does something for whatever happens in a tile.
    #[inline(always)]
    pub(super) fn events(&self, tile: usize, mut f: impl FnMut(Event)) {
        let mut next = self.last[tile] as usize;
        while next > 0 {
            let i = (next - 1) % EVENTS;
            f(Event::unpack(self.events[i]));
            next = self.before[i] as usize;
        }
    }

    /// Offset - 1 and end of the last long match that begins at a position or in front of it. If there is none, the end is 0.
    #[inline(always)]
    pub(super) fn last_from(&self, at: usize) -> (u16, usize) {
        let (group, bit) = (at / 64 % (CHUNK / 64), at % 64);
        let number = self.in_front[group] as usize + (self.starts[group] << (63 - bit)).count_ones() as usize;
        let long = Long::unpack(self.list[(self.first + number).wrapping_sub(1) % MAX]);
        (long.offset, long.end)
    }
}
