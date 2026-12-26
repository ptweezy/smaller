//! The cheapest way through the candidates
//!
//! It is found from back to front: the best way from a position begins with the step for which the step's loss and the best
//! way from where it ends are the least together. All segments of a chunk do the same at the same time, so a row, that is
//! the same position in each segment, takes a few SIMD instructions for each kind of step, and no branches.
//!
//! Gains are what a way saves compared to the average (see [`Prices`]). So whatever comes after a segment has the gain 0,
//! and they stay small enough for 8 bits, if they get moved to the middle of that range every 16 rows.
use super::find::{Found, List};
use super::long::{Event, Longs};
use super::price::*;
use super::simd::*;
use super::*;

/// So many rows at a time are brought into the order that the path needs.
pub(super) const TILE: usize = 16;
pub(super) type Tile = [Row; TILE];

/// The largest gain of the rows behind a tile. In the tile, they can fall by 10 for each row, and rise by 4.
const MIDDLE: u8 = 176;

/// Steps are also kept as the length of the match - 1 in the lower half of a byte, and in the upper one how many positions behind
/// this one it was found. This stands for a long match.
const IS_LONG: u8 = 1;

zeroable! {
    pub(super) struct Path {
        /// The best step from each position: the length of the match - 1, 0 for a literal, or 255 if it ends behind the segment
        way: [Row; ROWS],
        /// The same steps with a half for where they were found: see [`IS_LONG`]
        codes: [Row; ROWS],
        /// Its gain, compared to that of the best way in the next 16 rows
        gain: [Row; ROWS + TILE],
        /// How far the gains have been moved in all, in each tile and those behind it
        moved: [[i16; LANES]; ROWS / TILE + 1],
        tiles: Tiles,
        state: State,
        /// The codes of the steps that are on the way, or 0
        chosen: List<u8>,
        /// For each tile and the end, how many of the next rows a match has already that began in front of them. 255 stands for
        /// all that there are.
        covered: [Row; ROWS / TILE + 1],
        /// The chosen codes in the order of their positions, and where the matches among them are
        steps: List<u8>,
        places: [u16; CHUNK + 64],
        /// Which of them are long matches
        long: [u16; CHUNK],
    }
}

zeroable! {
    /// What a tile needs
    struct Tiles {
        literal: Tile,
        matches: Tile,
        front: Tile,
        /// Long matches that become possible: their gains, or 0, their lengths - 1, and in how many more rows they are possible
        long: [Tile; 3],
    }
}

zeroable! {
    /// What a row hands on to the one in front of it
    struct State {
        /// The best match with 3 bytes or more: its gain, its length - 1, which bytes in front of it are the same, too, and how
        /// many rows behind this one it was found, times 16
        best: Row,
        len: Row,
        front: Row,
        ahead: Row,
        /// The long match that is possible here
        long: Row,
        long_len: Row,
        long_rows: Row,
    }
}

simd! {
    /// Finds the best way from each position to the end of its segment.
    pub(super) fn find(cpu, path: &mut Path, found: &Found, longs: &Longs, priced: &Priced, prices: &Prices) {
        let Path { way, codes, gain, moved, tiles: t, state: s, .. } = path;
        for state in [&mut s.best, &mut s.front, &mut s.long, &mut s.long_len, &mut s.long_rows] {
            *state = [0; LANES];
        }
        // Nobody knows how it goes on behind a segment. Bytes that a match already has are worth what they cost on average.
        for (i, row) in gain[ROWS..].iter_mut().enumerate() {
            no_unrolling();
            *row = [MIDDLE - (15 - i as u8) * prices.above; LANES];
        }
        moved[ROWS / TILE] = [0; LANES];
        for tile in (0..ROWS / TILE).rev() {
            let at = tile * TILE;
            let lists = [&priced.literal, &priced.matches, &found.front];
            for (list, tile) in lists.into_iter().zip([&mut t.literal, &mut t.matches, &mut t.front]) {
                no_unrolling();
                turn(cpu.into(), tile, list, at, ROWS, 16 * ROWS);
            }
            t.long.as_flattened_mut().as_flattened_mut().fill(0);
            longs.events(tile, |event| long_match(event, t, gain, moved, tile, prices));
            let gain = gain[at..].first_chunk_mut().unwrap();
            let [way, codes] = [&mut *way, codes].map(|rows| &mut rows.as_chunks_mut().0[tile]);
            one_tile(cpu, t, prices, gain, s, way, codes);
            let most = move_all(cpu, gain.first_chunk_mut().unwrap(), &mut s.best, &mut s.long);
            for lane in 0..LANES {
                moved[tile][lane] = moved[tile + 1][lane] + MIDDLE as i16 - most[lane] as i16;
            }
        }
    }
}

/// Puts a long match that becomes possible into its tile.
#[inline(always)]
fn long_match(
    event: Event,
    t: &mut Tiles,
    gain: &[Row; ROWS + TILE],
    moved: &[[i16; LANES]; ROWS / TILE + 1],
    tile: usize,
    prices: &Prices,
) {
    let (row, lane, end) = (event.row as usize, event.lane as usize % LANES, event.end as usize);
    let to = end.min(ROWS + TILE - 1);
    let gain = gain[to][lane] as i16 + moved[tile + 1][lane] - moved[to / TILE][lane];
    // More makes no difference, because the result is limited, too.
    let more = (end - row - LONG).min(1 << 11);
    let gain = gain + more as i16 * prices.average as i16;
    let gain = gain - prices.length[LONG] as i16 - prices.offset(event.offset) as i16;
    let len = if end < ROWS { (end - row - 1) as u8 } else { 255 };
    let [gains, lens, rows] = &mut t.long;
    (gains[row % TILE][lane], lens[row % TILE][lane]) = (gain.clamp(1, 255) as u8, len);
    rows[row % TILE][lane] = event.rows;
}

/// What is known about a length of matches
struct Length<V> {
    loss: V,
    /// What stands for a match in a byte is above this if it's long enough.
    limit: V,
    /// What stands for this length in a step
    step: V,
}

/// Tries matches with this length: `end` is the gain where they end. `most` and `step` are the best of longer ones.
#[inline(always)]
fn try_length<S: Simd>(cpu: S, matches: S::V, end: S::V, length: &Length<S::V>, [most, step]: [S::V; 2]) -> [S::V; 2] {
    let gain = cpu.and(cpu.minus(end, length.loss), cpu.above(matches, length.limit));
    let most = cpu.max(most, gain);
    // If no length is possible, all gains are 0. Then the last one is chosen, which has to be the shortest.
    [most, cpu.choose(cpu.equal(most, gain), length.step, step)]
}

/// Finds the best way from each position of a tile.
#[inline(always)]
fn one_tile<S: Simd>(
    cpu: S,
    t: &Tiles,
    prices: &Prices,
    gain: &mut [Row; 2 * TILE],
    s: &mut State,
    way: &mut Tile,
    codes: &mut Tile,
) {
    let (none, one, price, is_long) = (cpu.all(0), cpu.all(1), cpu.all(PRICE), cpu.all(IS_LONG));
    let (best_step, average) = (cpu.all(prices.best), cpu.all(prices.average));
    let [three, four, five, six, seven, eight] = [3, 4, 5, 6, 7, 8].map(|len| Length {
        loss: cpu.all(prices.length[len as usize]),
        limit: cpu.all(with_len(len).wrapping_sub(1)),
        step: cpu.all(len - 1),
    });
    let (more, nothing) = (cpu.table(&prices.more), cpu.all(NOTHING));
    for part in 0..LANES / S::N {
        let (mut most, mut len, mut front) = (cpu.row(&s.best, part), cpu.row(&s.len, part), cpu.row(&s.front, part));
        let mut ahead = cpu.row(&s.ahead, part);
        let (mut long, mut long_len) = (cpu.row(&s.long, part), cpu.row(&s.long_len, part));
        let mut long_rows = cpu.row(&s.long_rows, part);
        for r in (0..TILE).rev() {
            let gain: &mut [Row; TILE] = gain[r..].first_chunk_mut().unwrap();
            // At least 1, so that a gain of 0 can stand for a step that isn't possible.
            let mut best = cpu.max(cpu.minus(cpu.row(&gain[1], part), cpu.row(&t.literal[r], part)), one);

            let new = cpu.row(&t.matches[r], part);
            let found = try_length(cpu, new, cpu.row(&gain[8], part), &eight, [none; 2]);
            let found = try_length(cpu, new, cpu.row(&gain[7], part), &seven, found);
            let found = try_length(cpu, new, cpu.row(&gain[6], part), &six, found);
            let found = try_length(cpu, new, cpu.row(&gain[5], part), &five, found);
            let found = try_length(cpu, new, cpu.row(&gain[4], part), &four, found);
            let [gain_new, kind] = try_length(cpu, new, cpu.row(&gain[3], part), &three, found);
            let gain_new = cpu.minus(gain_new, cpu.and(new, price));
            // The one before has one more byte if that is the same.
            (len, ahead) = (cpu.add(len, one), cpu.add(ahead, cpu.all(16)));
            let gain_old = cpu.minus(cpu.plus(most, cpu.look_up_16(more, len)), nothing);
            let gain_old = cpu.and(gain_old, cpu.negative(front));
            let now = cpu.max(gain_old, gain_new);
            let is_new = cpu.equal(now, gain_new);
            best = cpu.max(best, now);
            let is_match = cpu.equal(best, now);
            let step = cpu.and(is_match, cpu.choose(is_new, kind, len));
            let code = cpu.or(step, cpu.without(cpu.and(ahead, is_match), is_new));

            // If the one before can't go on, it's of no use any more.
            let front_old = cpu.add(front, front);
            let take = cpu.or(is_new, cpu.equal(cpu.negative(front_old), none));
            most = cpu.choose(take, gain_new, gain_old);
            front = cpu.choose(take, cpu.row(&t.front[r], part), front_old);
            len = cpu.choose(take, kind, len);
            ahead = cpu.without(ahead, take);

            let over = cpu.equal(long_rows, none);
            long = cpu.or(cpu.without(cpu.plus(long, average), over), cpu.row(&t.long[0][r], part));
            long_len = cpu.or(cpu.without(cpu.plus(long_len, one), over), cpu.row(&t.long[1][r], part));
            long_rows = cpu.or(cpu.minus(long_rows, one), cpu.row(&t.long[2][r], part));
            best = cpu.max(best, long);
            let take_long = cpu.equal(best, long);

            cpu.set_row(&mut gain[0], part, cpu.plus(best, best_step));
            cpu.set_row(&mut way[r], part, cpu.choose(take_long, long_len, step));
            cpu.set_row(&mut codes[r], part, cpu.choose(take_long, is_long, code));
        }
        cpu.set_row(&mut s.best, part, most);
        cpu.set_row(&mut s.len, part, len);
        cpu.set_row(&mut s.front, part, front);
        cpu.set_row(&mut s.ahead, part, ahead);
        cpu.set_row(&mut s.long, part, long);
        cpu.set_row(&mut s.long_len, part, long_len);
        cpu.set_row(&mut s.long_rows, part, long_rows);
    }
}

simd! {
    /// Turns columns of 16 bytes into rows, or rows into columns, for 16 of them that are `step` bytes from each other, and
    /// 16 others that begin `next` bytes behind these. The results of both are the halves of the same rows.
    #[inline(never)]
    pub(super) fn turn(cpu, to: &mut Tile, from: &List<u8>, at: usize, step: usize, next: usize) {
        for part in 0..LANES / S::N {
            let column = |i: usize| cpu.two_parts(from, at + part * next + i * step, at + next + i * step);
            // Mixes the two halves of some registers like cards. After this has been done four times with all 16 columns, they are rows.
            macro_rules! mix {
                ($x:ident $half:literal: $($i:literal)*) => {
                    let pairs = [$(cpu.mixed($x[$i], $x[$i + $half])),*];
                    $x = [$(pairs[$i][0], pairs[$i][1]),*];
                };
            }
            if cfg!(target_arch = "aarch64") {
                macro_rules! columns {
                    ($($i:literal)*) => { [$(column($i)),*] };
                }
                let mut x = columns!(0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);
                mix!(x 8: 0 1 2 3 4 5 6 7);
                mix!(x 8: 0 1 2 3 4 5 6 7);
                mix!(x 8: 0 1 2 3 4 5 6 7);
                mix!(x 8: 0 1 2 3 4 5 6 7);
                for (to, x) in to.iter_mut().zip(x) {
                    cpu.set_row(to, part, x);
                }
                continue;
            }
            // The first time makes two halves which need nothing of each other, so that 16 registers are enough for the rest.
            for i in 0..8 {
                no_unrolling();
                let [low, high] = cpu.mixed(column(i), column(i + 8));
                cpu.set_row(&mut to[i], part, low);
                cpu.set_row(&mut to[i + 8], part, high);
            }
            for half in to.as_chunks_mut::<8>().0 {
                no_unrolling();
                let mut x = half.each_ref().map(|row| cpu.row(row, part));
                mix!(x 4: 0 1 2 3);
                mix!(x 4: 0 1 2 3);
                mix!(x 4: 0 1 2 3);
                for (to, x) in half.iter_mut().zip(x) {
                    cpu.set_row(to, part, x);
                }
            }
        }
    }
}

/// Moves the gains of a tile so that the largest is [`MIDDLE`], and returns what was the largest.
#[inline(always)]
fn move_all<S: Simd>(cpu: S, gain: &mut Tile, best: &mut Row, long: &mut Row) -> Row {
    let (middle, mut out) = (cpu.all(MIDDLE), [0; LANES]);
    // The compiler would write down all rounds if it knew how many there are.
    let gain = core::hint::black_box(&mut gain[..]);
    for part in 0..LANES / S::N {
        let mut most = cpu.all(0);
        for row in gain.iter() {
            no_unrolling();
            most = cpu.max(most, cpu.row(row, part));
        }
        let (up, down) = (cpu.minus(middle, most), cpu.minus(most, middle));
        let moved = |row: &Row| cpu.minus(cpu.plus(cpu.row(row, part), up), down);
        cpu.set_row(best, part, moved(best));
        cpu.set_row(long, part, moved(long));
        for row in gain.iter_mut() {
            no_unrolling();
            cpu.set_row(row, part, moved(row));
        }
        cpu.set_row(&mut out, part, most);
    }
    out
}

simd! {
    /// Follows the best way from `at` until it leaves the chunk, and adds its matches to the list. The block begins at `base`,
    /// and the input ends at `end`. Returns where it leaves the chunk.
    pub(super) fn walk(
        cpu,
        path: &mut Path,
        found: &Found,
        longs: &Longs,
        chunk: &Chunk,
        at: usize,
        base: usize,
        end: usize,
        lists: &mut Lists,
    ) -> usize {
        let leave = path.sweep(cpu, longs, chunk, at - chunk.from);
        let (first, add) = (lists.count.saturating_sub(1), chunk.from.wrapping_sub(base));
        path.list(cpu, found, longs, chunk, add as u32, lists);
        lists.cut((end - base) as u32);
        for i in first..if cfg!(debug_assertions) { lists.count } else { 0 } {
            let (start, end, offset) = (lists.start[i] as usize, lists.end[i] as usize, lists.offset[i]);
            // It may have begun in the last chunk.
            let [start, end] = [start, end].map(|x| x.wrapping_sub(add) as isize);
            let good =
                end <= 0 || found.is_match(chunk.position, start.max(0) as usize, end as usize, offset as u16 - 1);
            assert!(good, "{start} to {end}, offset {offset}");
        }
        // If a match ends right in front of the chunk's last byte, that one is a literal, and it's done.
        end.min(chunk.from + leave.max(chunk.size))
    }
}

impl Path {
    /// Follows the best way through all segments at the same time.
    ///
    /// At first nobody knows where a segment's way begins, because that depends on the segment in front of it. So this
    /// guesses, and goes over the rows again where that was wrong. Ways that begin at different places soon meet.
    #[inline(always)]
    fn sweep<S: Simd>(&mut self, cpu: S, longs: &Longs, chunk: &Chunk, at: usize) -> usize {
        let (tiles, lanes) = (ROWS / TILE, chunk.end() / ROWS);
        let mut first = [0; LANES];
        let mut again = false;
        loop {
            let mut now = first;
            for tile in 0..tiles {
                no_unrolling();
                if again && self.covered[tile] == now {
                    break;
                }
                self.covered[tile] = now;
                let [way, codes] = [&self.way, &self.codes].map(|rows| &rows.as_chunks().0[tile]);
                let chosen = &mut self.chosen.as_chunks_mut::<LANES>().0.as_chunks_mut().0[tile];
                follow(cpu, way, codes, &mut now, chosen);
                if tile + 1 == tiles {
                    self.covered[tiles] = now;
                }
            }
            again = true;
            let (mut leave, mut right) = (at, true);
            for (lane, first) in first.iter_mut().enumerate().take(lanes) {
                no_unrolling();
                // A match that ends in the last row counts as if it ended behind it.
                let enter = leave.saturating_sub(lane * ROWS).min(255) as u8;
                right &= enter == *first;
                *first = enter;
                if enter < 255 {
                    leave = (lane + 1) * ROWS + self.behind(longs, lane);
                }
            }
            if right {
                return leave;
            }
        }
    }

    /// How many bytes behind a segment the last match in it has
    #[inline(always)]
    fn behind(&self, longs: &Longs, lane: usize) -> usize {
        let some = self.covered[ROWS / TILE][lane];
        if some < 255 {
            return some as usize;
        }
        // It's a long one.
        let mut row = ROWS - 1;
        while row > 0 && self.chosen[row * LANES + lane] == 0 {
            no_unrolling();
            row -= 1;
        }
        let (_, end) = longs.last_from(lane * ROWS + row);
        end.saturating_sub((lane + 1) * ROWS)
    }

    /// Lists the matches on the way of a chunk that begins at `at`.
    #[inline(always)]
    #[allow(unused_variables)] // If the target has no `Simd`, the compiler knows that `into` never returns.
    fn list<S: Simd>(&mut self, cpu: S, found: &Found, longs: &Longs, chunk: &Chunk, at: u32, lists: &mut Lists) {
        for tile in 0..ROWS / TILE {
            let columns = &mut self.tiles.literal;
            turn(cpu.into(), columns, &self.chosen, tile * TILE * LANES, LANES, 16);
            for (lane, both) in columns.iter().enumerate() {
                no_unrolling();
                let [low, high] = both.as_chunks::<16>().0 else { unreachable!() };
                *part_mut(&mut self.steps, lane * ROWS + tile * TILE) = *low;
                *part_mut(&mut self.steps, (16 + lane) * ROWS + tile * TILE) = *high;
            }
        }
        let mut masks = [0; CHUNK / 64];
        let masks = &mut masks[..chunk.end().min(CHUNK) / 64];
        for (b, mask) in masks.iter_mut().enumerate() {
            let mut equal = [cpu.all(0); 4];
            for part in 0..64 / S::N {
                equal[part] = cpu.equal(cpu.load(&self.steps, 64 * b + part * S::N), cpu.all(0));
            }
            *mask = !cpu.bits(equal);
        }
        let more = ones(cpu.into(), masks, 10, &mut self.places);
        let from = lists.count.min(LIST);
        let (starts, ends, offsets) = (&mut lists.start[from..], &mut lists.end[from..], &mut lists.offset[from..]);
        let mut long = 0;
        let to = starts.iter_mut().zip(ends.iter_mut()).zip(offsets.iter_mut());
        for (i, (&place, ((start, end), offset))) in self.places[..more].iter().zip(to).enumerate() {
            let here = place as usize % CHUNK;
            let code = self.steps[here];
            *start = at.wrapping_add(place as u32);
            *end = start.wrapping_add((code % 16) as u32 + 1);
            *offset = found.offset[here + (code >> 4) as usize] as u32 + 1;
            self.long[long % CHUNK] = i as u16;
            long += (code == IS_LONG) as usize;
        }
        for &i in &self.long[..long.min(CHUNK)] {
            no_unrolling();
            let i = i as usize % CHUNK;
            let (offset, end) = longs.last_from(self.places[i] as usize);
            if i < ends.len() {
                (ends[i], offsets[i]) = (at.wrapping_add(end as u32), offset as u32 + 1);
            }
        }
        lists.count = (lists.count + more).min(LIST);
    }

    /// Where the best step from a position ends, and the offset of the match - 1
    #[cfg(test)]
    pub(super) fn step(&self, found: &Found, longs: &Longs, at: usize) -> (usize, u16) {
        let code = self.codes[at % ROWS][at / ROWS];
        let end = at + (code % 16) as usize + 1;
        match code {
            0 => (end, 0),
            IS_LONG => {
                let (offset, end) = longs.last_from(at);
                (end, offset)
            }
            code => (end, found.offset[at + (code >> 4) as usize]),
        }
    }
}

/// Follows the way through a tile. `now` says how many of the next rows a match has already.
#[inline(always)]
fn follow<S: Simd>(cpu: S, way: &Tile, codes: &Tile, now: &mut Row, chosen: &mut Tile) {
    let (none, one, all) = (cpu.all(0), cpu.all(1), cpu.all(255 - TILE as u8));
    // All parts of a row are done at once, because the next row has to wait for each of them.
    let mut covered = [cpu.row(now, 0), cpu.row(now, LANES / S::N - 1)];
    for ((way, code), chosen) in way.iter().zip(codes).zip(chosen.iter_mut()) {
        for part in 0..LANES / S::N {
            let is_free = cpu.equal(covered[part], none);
            cpu.set_row(chosen, part, cpu.and(cpu.row(code, part), is_free));
            covered[part] = cpu.or(cpu.minus(covered[part], one), cpu.and(cpu.row(way, part), is_free));
        }
    }
    for part in 0..LANES / S::N {
        // What stands for all rows has become less, but no match in the segment has so many left. If it has just begun and ends one
        // row in front of the segment's end, then that row becomes a literal.
        let is_all = cpu.equal(cpu.max(covered[part], all), covered[part]);
        cpu.set_row(now, part, cpu.or(covered[part], is_all));
    }
}
