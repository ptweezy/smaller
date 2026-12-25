//! The cheapest way through all matches
//!
//! It works like the one through a single match for each position, but a length is tried with the nearest match that has it, and
//! the long matches of two layers. At the end of each segment, it also looks at the first rows of the next one.
use super::super::path::{MIDDLE, TILE, Tile, turn};
use super::*;

/// The rows of a segment, and those behind it that are the first ones of the next one. Nobody knows how it goes on behind them,
/// but that matters less.
const ALL: usize = ROWS + MORE;

zeroable! {
    pub(super) struct Path {
        /// The loss of each literal, compared to the best step
        pub(super) literal: List<u8>,
        /// The best step from each position: the length of the match - 1, 0 for a literal, or 255 for a long match as far as it
        /// goes
        way: [Row; ALL],
        /// Where its match was found: how many positions behind this one, and in the upper half of the byte by which round
        source: [Row; ALL],
        /// The gain of the best way from each row of a tile, and from those behind it. All have moved so that the largest one
        /// behind the tile is [`MIDDLE`].
        gain: [Row; 2 * TILE],
        /// The gain of the best way from each row, moved by what `base` has for its tile
        gains: [Row; ALL],
        /// What to add to the gains of each tile, as numbers that can be negative
        base: [[u32; LANES]; ALL / TILE],
        /// What the tile needs, and what a row hands on to the one in front of it
        literals: Tile,
        matches: [Matches; FINDERS],
        best: [Best; ROUNDS],
        long: [LongMatch; LAYERS],
        /// The steps that are on the way, or 0
        chosen: List<u8>,
        /// For each tile and the end, how many of the next rows a match has already that began in front of them. 255 stands for
        /// all that there are.
        covered: [Row; ROWS / TILE + 1],
        /// Where matches begin and end, and their offsets - 1
        places: [u16; CHUNK + 64],
        ends: [u16; CHUNK],
        offsets: [u16; CHUNK],
    }
}

zeroable! {
    /// What a tile needs of the matches of a round, or of a layer of long ones: see [`Kept`]
    struct Matches {
        len: Tile,
        symbol: Tile,
        /// For the long ones, that's their gain in the first row that they get from the end on.
        front: Tile,
    }
}

zeroable! {
    /// The best match of a round that also fits the byte in front of it, for the row in front of it
    struct Best {
        gain: Row,
        /// Its length - 1, which bytes in front of it are the same, and where it was found
        len: Row,
        front: Row,
        source: Row,
    }
}

zeroable! {
    /// The long match of the row behind in a layer: its gain, and what [`Kept`] has as its length and symbol
    struct LongMatch {
        gain: Row,
        len: Row,
        symbol: Row,
    }
}

simd! {
    /// Finds the best way from each position to the end of its segment.
    pub(super) fn find(
        cpu,
        path: &mut Path,
        known: &Known,
        last: &[u8],
        prices: &Prices,
    ) {
        let Path { literal, way, source, gain, gains, base: base_of, literals, matches, best, long, .. } = path;
        let (rounds, layers) = matches.split_at_mut(LONGS);
        let (rounds, best) = (&mut rounds[..last.len()], &mut best[..last.len()]);
        for best in best.iter_mut() {
            no_unrolling();
            best.gain = [0; LANES];
        }
        for long in long.iter_mut() {
            no_unrolling();
            long.len = [0; LANES];
        }
        // Behind these rows, bytes are worth what they cost on average. The more of them a long match has, the smaller all numbers
        // have to be.
        let mut base = [0; LANES];
        for (lane, base) in base.iter_mut().enumerate() {
            for layer in 0..LAYERS {
                no_unrolling();
                if known.kept[LONGS + layer].len[lane * ROWS + ALL - 1] > 0 {
                    let gain = long_gain(gains, base_of, known, prices, lane, ALL - 1, layer);
                    *base = (gain - MIDDLE as i32).max(*base as i32) as u32;
                }
            }
        }
        for (i, row) in gain[TILE..].iter_mut().enumerate() {
            no_unrolling();
            *row = base.map(|base| (MIDDLE - (15 - i as u8) * prices.above).saturating_sub(base.min(255) as u8));
        }
        for tile in (0..ALL / TILE).rev() {
            let at = tile * TILE;
            let turned = |to: &mut Tile, from: &List<u8>| turn(cpu.into(), to, from, at, ROWS, 16 * ROWS);
            turned(literals, literal);
            for (to, from) in rounds.iter_mut().zip(&known.kept) {
                no_unrolling();
                turned(&mut to.len, &from.len);
                turned(&mut to.symbol, &from.symbol);
                turned(&mut to.front, &from.front);
            }
            for layer in 0..LAYERS {
                no_unrolling();
                let (to, from) = (&mut layers[layer], &known.kept[LONGS + layer]);
                turned(&mut to.len, &from.len);
                turned(&mut to.symbol, &from.symbol);
                let LongMatch { len, symbol, .. } = &long[layer];
                let (mut behind_len, mut behind_symbol) = (len, symbol);
                for (r, (len, symbol)) in to.len.iter().zip(&to.symbol).enumerate().rev() {
                    no_unrolling();
                    // Where a long match is another one than in the row behind
                    let mut new = [cpu.all(0); 4];
                    for part in 0..LANES / S::N {
                        let [len, behind] = [len, behind_len].map(|row| cpu.row(row, part));
                        let [symbol, last] = [symbol, behind_symbol].map(|row| cpu.row(row, part));
                        new[part] = cpu.without(is_long(cpu, len), is_same(cpu, len, symbol, behind, last));
                    }
                    (behind_len, behind_symbol) = (len, symbol);
                    let mut new = cpu.bits(new);
                    while new != 0 {
                        let lane = new.trailing_zeros() as usize % LANES;
                        new &= new - 1;
                        let gain = long_gain(gains, base_of, known, prices, lane, at + r, layer);
                        to.front[r][lane] = (gain - base[lane] as i32).clamp(0, 255) as u8;
                    }
                }
            }
            let [way, source] = [&mut *way, &mut *source].map(|rows| &mut rows.as_chunks_mut().0[tile]);
            one_tile(cpu, prices, literals, last, rounds, layers, gain, best, long, way, source);
            gains[at..at + TILE].copy_from_slice(&gain[..TILE]);
            base_of[tile] = base;
            let states = best.iter_mut().map(|best| &mut best.gain).chain(long.iter_mut().map(|long| &mut long.gain));
            let [up, down] = move_all(cpu, gain, states);
            for (base, (up, down)) in base.iter_mut().zip(up.into_iter().zip(down)) {
                *base = base.wrapping_add(down as u32).wrapping_sub(up as u32);
            }
        }
    }
}

/// The gain of all that a long match has from a row on, which is at least [`LONG`] bytes, without that of the best step
#[inline(never)]
fn long_gain(
    gains: &[Row; ALL],
    base: &[[u32; LANES]; ALL / TILE],
    known: &Known,
    prices: &Prices,
    lane: usize,
    row: usize,
    layer: usize,
) -> i32 {
    let at = lane * ROWS + row;
    let len = known.end[layer][at] as usize - at;
    let end = row + len;
    let there = if end < ALL {
        gains[end][lane] as i32 + base[end / TILE][lane] as i32
    } else {
        MIDDLE as i32 + (end - ALL) as i32 * prices.above as i32 - 15 * prices.above as i32
    };
    let loss = prices.length[LONG] as i32 + prices.offset(known.kept[LONGS + layer].offset[at]) as i32;
    there + (len - LONG) as i32 * prices.average as i32 - loss
}

/// Whether this is a long match, and not 0
#[inline(always)]
fn is_long<S: Simd>(cpu: S, len: S::V) -> S::V {
    cpu.equal(cpu.max(len, cpu.all(LONG as u8 - 1)), len)
}

/// Whether the row behind has the same match, or at least one with the same end and price
#[inline(always)]
fn is_same<S: Simd>(cpu: S, len: S::V, symbol: S::V, behind: S::V, last: S::V) -> S::V {
    cpu.and(cpu.equal(len, cpu.plus(behind, cpu.all(1))), cpu.equal(symbol, last))
}

/// Finds the best way from each position of a tile.
#[inline(always)]
fn one_tile<S: Simd>(
    cpu: S,
    prices: &Prices,
    literals: &Tile,
    last: &[u8],
    rounds: &[Matches],
    layers: &[Matches],
    gain: &mut [Row; 2 * TILE],
    best_matches: &mut [Best],
    long_matches: &mut [LongMatch; LAYERS],
    way: &mut Tile,
    source: &mut Tile,
) {
    let (none, one, fifteen) = (cpu.all(0), cpu.all(1), cpu.all(LONG as u8 - 1));
    let (more, nothing) = (cpu.table(&prices.more), cpu.all(NOTHING));
    for part in 0..LANES / S::N {
        let row = |row: &Row| cpu.row(row, part);
        for r in (0..TILE).rev() {
            let gain: &mut [Row; LONG + 1] = gain[r..].first_chunk_mut().unwrap();
            // At least 1, so that a gain of 0 can stand for a step that isn't possible.
            let mut best = cpu.max(cpu.minus(row(&gain[1]), row(&literals[r])), one);
            let (mut step, mut from) = (none, none);
            // The next length to look at, and that - 1
            let (mut len, mut less) = (MIN_MATCH, cpu.all(MIN_MATCH as u8 - 1));
            let mut number = none;
            for ((&last, matches), state) in last.iter().zip(rounds).zip(&mut *best_matches) {
                no_unrolling();
                let known = row(&matches.len[r]);
                let (mut new, mut new_len) = (none, none);
                while len <= (last as usize).min(LONG) {
                    no_unrolling();
                    // The way with a match of so many bytes, without the price of the offset
                    let way = cpu.minus(row(&gain[len]), cpu.all(prices.length[len]));
                    let way = cpu.and(way, cpu.above(known, less));
                    new = cpu.max(new, way);
                    new_len = cpu.choose(cpu.equal(new, way), less, new_len);
                    (len, less) = (len + 1, cpu.add(less, one));
                }
                let new = cpu.minus(new, cpu.look_up_32(&prices.offset, row(&matches.symbol[r])));
                // The match from the row behind has one more byte here.
                let old_len = cpu.plus(row(&state.len), one);
                let index = cpu.without(old_len, cpu.above(old_len, fifteen));
                let old = cpu.minus(cpu.plus(row(&state.gain), cpu.look_up_16(more, index)), nothing);
                // If it can't, it never counts again.
                let front = row(&state.front);
                let goes_on = cpu.negative(front);
                let (old, old_front) = (cpu.and(old, goes_on), cpu.and(cpu.add(front, front), goes_on));
                // The better one is handed on, if it can go on.
                let most = cpu.max(old, new);
                let is_new = cpu.equal(most, new);
                let len = cpu.choose(is_new, new_len, old_len);
                let place = cpu.choose(is_new, number, cpu.add(row(&state.source), one));
                cpu.set_row(&mut state.gain, part, most);
                cpu.set_row(&mut state.len, part, len);
                // One without any gain has no bytes in front of it: with more bytes, it would seem to have some again.
                let new_front = cpu.without(row(&matches.front[r]), cpu.equal(new, none));
                cpu.set_row(&mut state.front, part, cpu.choose(is_new, new_front, old_front));
                cpu.set_row(&mut state.source, part, place);
                best = cpu.max(best, most);
                let is_new = cpu.equal(best, most);
                (step, from) = (cpu.choose(is_new, len, step), cpu.choose(is_new, place, from));
                number = cpu.add(number, cpu.all(16));
            }
            for (layer, (matches, state)) in layers.iter().zip(&mut *long_matches).enumerate() {
                no_unrolling();
                let (len, symbol) = (row(&matches.len[r]), row(&matches.symbol[r]));
                let same = is_same(cpu, len, symbol, row(&state.len), row(&state.symbol));
                let one_more = cpu.plus(row(&state.gain), cpu.all(prices.average));
                let all = cpu.and(cpu.choose(same, one_more, row(&matches.front[r])), is_long(cpu, len));
                for (to, x) in [&mut state.gain, &mut state.len, &mut state.symbol].into_iter().zip([all, len, symbol])
                {
                    cpu.set_row(to, part, x);
                }
                best = cpu.max(best, all);
                let is_new = cpu.equal(best, all);
                let place = cpu.all(((LONGS + layer) << 4) as u8);
                (step, from) = (cpu.choose(is_new, len, step), cpu.choose(is_new, place, from));
            }
            cpu.set_row(&mut gain[0], part, cpu.plus(best, cpu.all(prices.best)));
            cpu.set_row(&mut way[r], part, step);
            cpu.set_row(&mut source[r], part, from);
        }
    }
}

/// Moves the gains of a tile behind it so that the largest is [`MIDDLE`], and those of the matches with them. Returns by how much
/// they went up and down.
#[inline(always)]
fn move_all<'a, S: Simd>(cpu: S, gain: &mut [Row; 2 * TILE], matches: impl Iterator<Item = &'a mut Row>) -> [Row; 2] {
    let middle = cpu.all(MIDDLE);
    let (gain, behind) = gain.split_at_mut(TILE);
    let [mut up, mut down] = [[0; LANES]; 2];
    for part in 0..LANES / S::N {
        let mut most = cpu.all(0);
        for row in gain.iter() {
            no_unrolling();
            most = cpu.max(most, cpu.row(row, part));
        }
        cpu.set_row(&mut up, part, cpu.minus(middle, most));
        cpu.set_row(&mut down, part, cpu.minus(most, middle));
    }
    let moved = |from: &Row, to: &mut Row| {
        for part in 0..LANES / S::N {
            cpu.set_row(to, part, cpu.minus(cpu.plus(cpu.row(from, part), cpu.row(&up, part)), cpu.row(&down, part)));
        }
    };
    for (from, to) in gain.iter().zip(behind) {
        no_unrolling();
        moved(from, to);
    }
    for row in matches {
        no_unrolling();
        moved(&{ *row }, row);
    }
    [up, down]
}

simd! {
    /// Follows the best way from `at` until it leaves the chunk, and adds its matches to the list. The block begins at `base`,
    /// and the input ends at `end`. Returns where it leaves the chunk.
    pub(super) fn walk(
        cpu,
        path: &mut Path,
        known: &Known,
        chunk: &Chunk,
        at: usize,
        base: usize,
        end: usize,
        lists: &mut Lists,
    ) -> usize {
        let leave = path.sweep(cpu, known, chunk, at - chunk.from);
        let count = path.list(cpu, known, chunk);
        let add = chunk.from.wrapping_sub(base);
        lists.add(path.places[..count].iter().zip(path.ends.iter().zip(&path.offsets)), add as u32);
        lists.cut((end - base) as u32);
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
    fn sweep<S: Simd>(&mut self, cpu: S, known: &Known, chunk: &Chunk, at: usize) -> usize {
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
                let chosen = &mut self.chosen.as_chunks_mut::<LANES>().0.as_chunks_mut().0[tile];
                follow(cpu, &self.way.as_chunks().0[tile], &mut now, chosen);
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
                    leave = (lane + 1) * ROWS + self.behind(known, lane);
                }
            }
            if right {
                return leave;
            }
        }
    }

    /// How many bytes behind a segment the last match in it has
    #[inline(always)]
    fn behind(&self, known: &Known, lane: usize) -> usize {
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
        let layer = (self.source[row][lane] >> 4) as usize % LAYERS;
        (known.end[layer][lane * ROWS + row] as usize).saturating_sub((lane + 1) * ROWS)
    }

    /// Finds out where the matches on the way begin and end, and their offsets. Returns how many there are.
    #[inline(always)]
    #[allow(unused_variables)] // If the target has no `Simd`, the compiler knows that `into` never returns.
    fn list<S: Simd>(&mut self, cpu: S, known: &Known, chunk: &Chunk) -> usize {
        let mut masks = [0; CHUNK / 64];
        for tile in 0..ROWS / TILE {
            let columns = &mut self.literals;
            turn(cpu.into(), columns, &self.chosen, tile * TILE * LANES, LANES, 16);
            for (i, row) in columns.iter().enumerate() {
                no_unrolling();
                // Each row has 16 positions of two lanes.
                let mut equal = [cpu.all(0); 4];
                for part in 0..LANES / S::N {
                    equal[part] = cpu.equal(cpu.row(row, part), cpu.all(0));
                }
                let matches = !cpu.bits(equal);
                for (half, lane) in [i, i + 16].into_iter().enumerate() {
                    let mask = matches >> (16 * half) & 0xffff;
                    masks[lane * ROWS / 64 + tile / 4] |= mask << (tile % 4 * 16);
                }
            }
        }
        let masks = &masks[..chunk.end().min(CHUNK) / 64];
        let Path { way, source, places, ends, offsets, .. } = self;
        let count = ones(cpu.into(), masks, 10, places);
        for (&place, (end, offset)) in places[..count].iter().zip(ends.iter_mut().zip(offsets)) {
            no_unrolling();
            (*end, *offset) = step(way, source, known, place as usize % CHUNK);
        }
        count
    }

    /// The same for the tests, also if it's a literal
    #[cfg(test)]
    pub(super) fn step(&self, known: &Known, at: usize) -> (usize, u16) {
        if self.way[at % ROWS][at / ROWS] == 0 {
            return (at + 1, 0);
        }
        let (end, offset) = step(&self.way, &self.source, known, at);
        (end as usize, offset)
    }
}

/// Where the best step from a position ends, if it's a match, and its offset - 1
#[inline(always)]
fn step(way: &[Row; ALL], source: &[Row; ALL], known: &Known, at: usize) -> (u16, u16) {
    let (row, lane) = (at % ROWS, at / ROWS % LANES);
    let (len, source) = (way[row][lane], source[row][lane] as usize);
    let end = if len == 255 { known.end[(source >> 4) % LAYERS][at] } else { (at + len as usize + 1) as u16 };
    (end, known.kept[source >> 4].offset[at + source % 16])
}

/// Follows the way through a tile. `now` says how many of the next rows a match has already.
#[inline(always)]
fn follow<S: Simd>(cpu: S, way: &Tile, now: &mut Row, chosen: &mut Tile) {
    let (none, one, all) = (cpu.all(0), cpu.all(1), cpu.all(255));
    for part in 0..LANES / S::N {
        let mut covered = cpu.row(now, part);
        for (way, chosen) in way.iter().zip(chosen.iter_mut()) {
            let step = cpu.and(cpu.row(way, part), cpu.equal(covered, none));
            cpu.set_row(chosen, part, step);
            covered = cpu.or(cpu.sub(cpu.minus(covered, one), cpu.equal(covered, all)), step);
        }
        cpu.set_row(now, part, covered);
    }
}
