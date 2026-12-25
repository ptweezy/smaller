//! Matches of 16 bytes and more
//!
//! Neighbouring positions of a long match mostly have the same candidate, but where a part of it was seen again later on,
//! they have others. So wherever a candidate begins that could be long, this looks how far it really goes in both
//! directions. How good they are compared to each other depends on where they end and on their offsets, so it is the same
//! everywhere, and only the best ones matter at each position. They become [`LAYERS`] more rounds, as if these had found them
//! there.
use super::super::long::{Long, grow};
use super::*;

/// So many long matches in a chunk are enough: that's one for each 4 bytes.
const MAX: usize = CHUNK / 4;

zeroable! {
    /// The long matches of a chunk
    pub(super) struct Longs {
        /// Where runs of positions begin that have the same candidate, which could be a long match: a bit for each position
        starts: [[u64; CHUNK / 64]; ROUNDS],
        /// The matches, as [`Long`]s: from where it begins on, each one is better than all before.
        list: [u64; MAX],
    }
}

simd! {
    /// Finds the long matches of a chunk among the candidates of the rounds. `left` is how much of the input there is from the
    /// chunk's beginning on.
    pub(super) fn find(cpu, longs: &mut Longs, found: &Found, known: &mut Known, rounds: &[Round], chunk: &Chunk, left: usize) {
        let Known { kept, end, .. } = known;
        let (kept, layers) = kept.split_at_mut(LONGS);
        // Rounds with shorter strings hardly find any that these don't find.
        let first = rounds.iter().take_while(|round| round.0 < 7).count().min(rounds.len().max(1) - 1);
        let (kept, starts) = (&kept[first..rounds.len()], &mut longs.starts);
        for (kept, starts) in kept.iter().zip(starts) {
            no_unrolling();
            find_runs(cpu, kept, starts);
        }
        let count = longs.extend(cpu, &found.window, kept, chunk, left.min(chunk.size + MAX_MATCH));
        longs.spread(count, layers, end, chunk.end() + MORE);
    }
}

/// Finds out where runs of positions begin that have the same candidate. All those that could be part of a longer one are left
/// out where they can't: a position only counts if 16 bytes are the same. If these are the ones in front of it and behind it,
/// and the next one has another match, nobody knows yet how far this one goes. Then 2 in front are enough: with less, there
/// would be many more runs, but only 0.1% less output.
#[inline(always)]
fn find_runs<S: Simd>(cpu: S, kept: &Kept, starts: &mut [u64; CHUNK / 64]) {
    let (seven, eight, all, need) = (cpu.all(7), cpu.all(8), cpu.all(255), cpu.all(0xc0));
    let mut before = 0;
    for (b, starts) in starts.iter_mut().enumerate() {
        let [mut longs, mut sames] = [[all; 4]; 2];
        for part in 0..64 / S::N {
            let at = b * 64 + part * S::N;
            let (front, len) = (cpu.load(&kept.front, at), cpu.load(&kept.len, at));
            let (offset, next) = (cpu.load_16(&kept.offset, at), cpu.load_16(&kept.offset, at + 1));
            let [same, _] = cpu.packed([cpu.equal_16(offset[0], next[0]), cpu.equal_16(offset[1], next[1])]);
            let same = cpu.in_order(same);
            let open = cpu.and(cpu.equal(cpu.max(front, need), front), cpu.equal(len, eight));
            let long = cpu.or(cpu.equal(front, all), cpu.without(open, same));
            longs[part] = cpu.or(cpu.and(long, cpu.above(len, seven)), cpu.above(len, cpu.all(LONG as u8 - 1)));
            sames[part] = same;
        }
        let long = cpu.bits(longs);
        let goes_on = long & cpu.bits(sames);
        *starts = long & !(goes_on << 1 | before);
        before = goes_on >> 63;
    }
}

impl Longs {
    /// Finds out how far the matches of the runs go in both directions, but not behind `max`, and lists those that are better
    /// than all before from where they begin on. Returns how many there are.
    #[inline(always)]
    fn extend<S: Simd>(&mut self, cpu: S, window: &Window, kept: &[Kept], chunk: &Chunk, max: usize) -> usize {
        // The last match for each offset, or for one of those that have the same lowest bits: where it ends, and its offset
        let mut newest = [[0, u16::MAX]; 64];
        let (mut count, mut best, mut steps) = (0, 0, 0);
        for block in 0..chunk.end().min(CHUNK) / 64 {
            let mut left = self.starts.iter().zip(kept).fold(0, |all, (starts, _)| all | starts[block]);
            while left != 0 {
                let first = left & left.wrapping_neg();
                left -= first;
                for (starts, kept) in self.starts.iter().zip(kept) {
                    if starts[block] & first == 0 {
                        continue;
                    }
                    let start = block * 64 + first.trailing_zeros() as usize;
                    let offset = kept.offset[start];
                    let newest = &mut newest[offset as usize % 64];
                    if newest[1] == offset && newest[0] as usize >= start + LONG {
                        continue;
                    }
                    let mut long = Long { start, end: start + 8, offset };
                    loop {
                        let goes_on;
                        (long, goes_on) = grow(cpu, window, chunk.position, long, max);
                        steps += 1;
                        // Files need less than so many for a chunk. Without a limit, repeats with many changes would take ten
                        // times as long.
                        if !goes_on || steps > CHUNK / 2 {
                            break;
                        }
                        if newest[1] == offset && newest[0] as usize >= start {
                            // This is only one more part of a match that is known already.
                            long.end = newest[0] as usize;
                            break;
                        }
                    }
                    *newest = [long.end as u16, offset];
                    // The match may not begin before the chunk, nor its copy before the stream.
                    let first = (offset as usize + 1).saturating_sub(chunk.position);
                    let (start, end) = (long.start.max(first), long.end.min(max));
                    // Each byte is worth some bits, and each bit of the offset costs one, again for every 256 bytes or so.
                    let bits = 16 - offset.leading_zeros() as usize;
                    let score = (1 << 16) + end * 3 - bits * (1 + end.saturating_sub(start) / 256);
                    let keep = (score > best) & (end >= start + LONG) & (count < MAX - 1);
                    self.list[count % MAX] = Long { start, end, offset }.pack();
                    best = if keep { score } else { best };
                    count += keep as usize;
                }
            }
        }
        count
    }

    /// Writes down the best matches for each position up to `size`.
    #[inline(always)]
    fn spread(&self, count: usize, layers: &mut [Kept], ends: &mut [List<u16>; LAYERS], size: usize) {
        for to in layers.iter_mut() {
            no_unrolling();
            to.len[..size].fill(0);
        }
        let (mut first, mut number, mut next) = (size, 0, [size; LAYERS]);
        // The last one is the best one, then comes the one before it, and so on.
        for &long in self.list[..count.min(MAX)].iter().rev() {
            no_unrolling();
            let Long { start, end, offset } = Long::unpack(long);
            if start >= first {
                continue;
            }
            let (symbol, layer) = (offset_symbol(offset as u32) as u8, number % LAYERS);
            let (to, ends) = (&mut layers[layer], &mut ends[layer]);
            // At least 16 bytes of it have to be left.
            for at in start..next[layer].min((end + 1).saturating_sub(LONG)) {
                no_unrolling();
                (to.offset[at], to.symbol[at], ends[at]) = (offset, symbol, end as u16);
                to.len[at] = (end - at - 1).min(255) as u8;
            }
            (first, next[layer]) = (start, start);
            number += 1;
        }
    }
}
