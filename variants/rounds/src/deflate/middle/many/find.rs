//! What each round of look-ups finds, and what is known about it
use super::*;

/// For the hash values of long strings, those of so many positions behind a piece are needed, too.
const BEHIND: usize = 32;
// Each round for strings of more than 8 bytes makes its values from those of the round before.
const _: () = {
    let mut level = 0;
    while level < LEVELS.len() {
        let rounds = LEVELS[level].rounds;
        let (mut i, mut short) = (1, rounds[0].0);
        while i < rounds.len() {
            let (used, before) = (rounds[i].0, rounds[i - 1].0);
            assert!(used > before && (used <= 8 || (used - before) % 4 == 0 && used <= 3 * before));
            short = if used <= 8 { used } else { short };
            i += 1;
        }
        assert!(rounds[0].0 <= 8 && (rounds[i - 1].0 - short) as usize <= BEHIND && i <= ROUNDS);
        level += 1;
    }
};

zeroable! {
    /// The matches that a round has found for the positions of a chunk
    pub(super) struct Kept {
        /// Their offsets - 1, and the symbols of these
        pub(super) offset: List<u16>,
        pub(super) symbol: List<u8>,
        /// How many bytes are the same, as far as they were compared, or 0 if there is no match
        pub(super) len: List<u8>,
        /// Which bytes in front of the position are the same, too: the highest bit is for the nearest one. If there is no
        /// match, it's 0.
        pub(super) front: List<u8>,
    }
}

zeroable! {
    /// The matches of a chunk
    pub(super) struct Known {
        /// What each round has found, and from [`LONGS`] on the long matches
        pub(super) kept: [Kept; FINDERS],
        /// Where the long match of each position ends in each layer, if there is one
        pub(super) end: [List<u16>; LAYERS],
        /// Which of the bytes from 8 to 24 behind each position of a piece are the same as those of its candidate
        more: Fours,
    }
}

impl Known {
    /// Finds candidates for the next chunk of the input, which begins at `from`. If it's all in front of `useful`, it only gets
    /// into the window.
    #[inline(never)]
    pub(super) fn chunk(
        &mut self,
        cpu: Cpu,
        found: &mut Found,
        tables: &mut [Table; ROUNDS],
        rounds: &[Round],
        segment: &Segment,
        from: usize,
        useful: usize,
    ) -> Chunk {
        let chunk = found.next(segment, from);
        if from + chunk.size <= useful {
            return chunk;
        }
        let first = chunk.position % WINDOW;
        // The last position gets compared with the one behind it, so that one belongs to them, too.
        let size = (chunk.end() + 1).min(CHUNK);
        for to in (0..size).step_by(PIECE) {
            let (at, count) = (first + to, (size - to).min(PIECE));
            let (mut before, mut all) = (0, rounds.iter().peekable());
            for (table, kept) in tables.iter_mut().zip(&mut self.kept) {
                no_unrolling();
                let Some(&(used, bits)) = all.next() else { break };
                let bits = found.enough.min(bits as u32);
                if used > 8 {
                    prof!(hash, long_hashes(cpu, found, count + BEHIND, (used - before) as usize / 4, bits));
                } else {
                    prof!(hash, hashes(cpu, found, at, count + BEHIND, used, bits));
                }
                before = used;
                // Up to 16 bytes from a position on count one by one, but only for the last round that may have so many.
                let far = used < 16 && all.peek().is_none_or(|next| next.0 > 9);
                prof!(look_up, look_up(cpu, found, table, at, if used < 16 { 0 } else { FRONT }, count));
                if far {
                    prof!(look_up, compare(cpu, found, &mut self.more, at, count));
                }
                prof!(offsets, matches(cpu, found, &self.more, kept, used, far, at, to, count));
            }
        }
        // The last segment also looks at what is behind it, where nothing is known yet.
        for kept in &mut self.kept[..rounds.len()] {
            no_unrolling();
            kept.len[chunk.end()..][..MORE].fill(0);
            kept.front[chunk.end()..][..MORE].fill(0);
        }
        chunk
    }
}

simd! {
    /// Compares 16 more bytes with those of the candidates.
    fn compare(cpu, found: &Found, more: &mut Fours, first: usize, count: usize) {
        let Found { window, last, .. } = found;
        let bytes = window[first + 16..].first_chunk().unwrap();
        for (i, (more, &last)) in more.iter_mut().zip(last).enumerate().take(count.div_ceil(4)) {
            let own = [0, 1, 2, 3].map(|n| own_bytes(bytes, 4 * i + n));
            *more = cpu.same(own, [0, 1, 2, 3].map(|n| bytes_at(window, (last >> (16 * n)) as u16, 16)));
        }
    }
}

simd! {
    /// Finds out what is the same for each position of a piece, and keeps it.
    fn matches(
        cpu,
        found: &Found,
        more: &Fours,
        kept: &mut Kept,
        used: u8,
        far: bool,
        first: usize,
        to: usize,
        count: usize,
    ) {
        let Found { last, equal, .. } = found;
        let Kept { offset: offsets, symbol: symbols, len: lens, front: fronts } = kept;
        // The positions - 1 make offsets - 1.
        let (first, [low, high]) = (cpu.all_16((first as u16).wrapping_sub(1)), cpu.numbers());
        let mut at = [cpu.add_16(first, low), cpu.add_16(first, high)];
        let (step, eight, all) = (cpu.all_16(S::N as u16), cpu.all(8), cpu.all(255));
        // Of longer strings, all bytes have to be the same.
        let least = cpu.all(if used > 8 { used.min(16) } else { MIN_MATCH as u8 } - 1);
        for i in (0..count).step_by(S::N) {
            let (position, equal) = (cpu.fours(last, i), cpu.fours(equal, i));
            let offset = [cpu.sub_16(at[0], position[0]), cpu.sub_16(at[1], position[1])];
            at = [cpu.add_16(at[0], step), cpu.add_16(at[1], step)];
            // Nothing is the same if it is too far away.
            let equal = [cpu.if_small_16(equal[0], offset[0]), cpu.if_small_16(equal[1], offset[1])];
            let ([mut front, bytes], to) = (cpu.packed(equal), to + i);
            let mut len = cpu.low_ones(bytes);
            if used >= 16 {
                // These were the 16 bytes from the position on.
                len = cpu.and(cpu.equal(cpu.and(front, bytes), all), cpu.all(16));
                front = cpu.all(0);
            } else if far {
                let [next, last] = cpu.packed(cpu.fours(more, i));
                let next = cpu.add(cpu.low_ones(next), cpu.and(cpu.low_ones(last), cpu.equal(next, all)));
                len = cpu.add(len, cpu.and(next, cpu.equal(len, eight)));
            }
            let is_match = cpu.above(len, least);
            cpu.store_16(offsets, to, offset);
            cpu.store(symbols, to, cpu.symbols(offset));
            cpu.store(lens, to, cpu.in_order(cpu.and(len, is_match)));
            cpu.store(fronts, to, cpu.in_order(cpu.and(front, is_match)));
        }
    }
}
