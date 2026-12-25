//! Candidates for matches: where the same bytes were last, and how many of them are the same
use super::simd::*;
use super::*;

/// Each hash value can be an index.
const ENTRIES: usize = 1 << 16;
/// Where in the window the same bytes were last, for each hash value
pub(super) type Table = [u16; ENTRIES];
/// The look-ups are done for so many positions at a time.
pub(super) const PIECE: usize = 1024;
/// So many bytes in front of a position get compared, too, and as many from the position on.
pub(super) const FRONT: usize = 8;

/// What a table begins with: a position that is too far away for those in front of it, and one like all others later on
const NOTHING: u16 = 0x0808;

/// One entry for each position of a chunk and for those that its last segment may look at, and room behind them
pub(super) type List<T> = [T; CHUNK + MORE + 64];
/// Numbers of 16 bits for the positions of a piece, four in each of these, the first one in the lowest bits
pub(super) type Fours = [u64; PIECE / 4];
/// The bytes of a piece, and those behind it. Few of these get used, but their number is a power of 2 without the last ones.
pub(super) type Bytes = [u8; 2 * PIECE + 32];
/// Something about every other position of a piece, and of some behind it
pub(super) type Half = [u16; PIECE + 16];

zeroable! {
    /// The input, and what is known about each position of a chunk
    pub(super) struct Found {
        /// The bytes of the window begin at [`FRONT`]. In front of them are its last ones once more, and behind them its
        /// first ones.
        pub(super) window: Window,
        /// More entries than this one are of no use for this stream, as a power of 2.
        pub(super) enough: u32,
        /// The hash values, for even and for odd positions
        hash: [Half; 2],
        /// Where the same bytes were last
        pub(super) last: Fours,
        /// Which of the bytes there are the same, from [`FRONT`] bytes in front of the position on
        pub(super) equal: Fours,
        /// The offset of the longest match of each position - 1
        pub(super) offset: List<u16>,
        /// How many of its bytes are the same, up to 8
        pub(super) len: List<u8>,
        /// Which bytes in front of the position are the same, too: the highest bit is for the nearest one. If there is no match,
        /// it's 0.
        pub(super) front: List<u8>,
    }
}

impl Found {
    /// Before the first chunk of a stream with so many bytes
    #[inline(never)]
    pub(super) fn start(&mut self, tables: &mut [Table], rounds: &[Round], len: usize) {
        self.enough = len.max(128).ilog2() + 1;
        for (table, &(used, bits)) in tables.iter_mut().zip(rounds) {
            no_unrolling();
            if used > 0 {
                table[..(1 << self.enough.min(bits as u32)).min(ENTRIES)].fill(NOTHING);
            }
        }
    }

    /// Copies the next chunk of the input, which begins at `from`, into the window.
    #[inline(never)]
    pub(super) fn next(&mut self, segment: &Segment, from: usize) -> Chunk {
        let input = segment.input;
        let chunk = Chunk::new(from, segment.base + from, input.len() - from);
        // The bytes in front of it are read, too, and those behind it.
        let first = chunk.position % WINDOW;
        let bytes = &input[from - FRONT..input.len().min(from + chunk.size + AHEAD)];
        let (new, rest) = self.window[first..].split_at_mut(bytes.len());
        new.copy_from_slice(bytes);
        // Behind the end of the input are only zeros for the rest of the chunk.
        rest[..ROWS + 64].fill(0);
        // Bytes can be read across the window's end, wherever they begin.
        if first < AHEAD {
            self.window.copy_within(FRONT..FRONT + AHEAD, FRONT + WINDOW);
        }
        if first + CHUNK + AHEAD > WINDOW {
            self.window.copy_within(WINDOW..WINDOW + FRONT + AHEAD, 0);
        }
        chunk
    }

    /// Finds candidates for the next chunk of the input, which begins at `from`. If it's all in front of `useful`, it only gets
    /// into the window.
    #[inline(never)]
    pub(super) fn chunk(
        &mut self,
        cpu: Cpu,
        tables: &mut [Table; 4],
        rounds: &Rounds,
        segment: &Segment,
        from: usize,
        useful: usize,
    ) -> Chunk {
        let chunk = self.next(segment, from);
        if from + chunk.size <= useful {
            return chunk;
        }
        let first = chunk.position % WINDOW;
        // The last position gets compared with the one behind it, so that one belongs to them, too.
        let size = (chunk.end() + 1).min(CHUNK);
        for to in (0..size).step_by(PIECE) {
            let (at, count) = (first + to, (size - to).min(PIECE));
            for (number, (&(used, bits), table)) in rounds.iter().zip(&mut *tables).enumerate() {
                no_unrolling();
                if used == 0 {
                    break;
                }
                let (long, bits) = (used == LONG_STRING, self.enough.min(bits as u32));
                if long {
                    prof!(hash, long_hashes(cpu, self, count, STEP, bits));
                } else {
                    prof!(hash, hashes(cpu, self, at, count + 4 * STEP, used, bits));
                }
                prof!(look_up, look_up(cpu, self, table, at, 0, count));
                prof!(offsets, matches(cpu, self, number > 0, long, at, to, count));
            }
        }
        chunk
    }

    /// Whether these bytes of the chunk at this position really are the same as those in front of them
    pub(super) fn is_match(&self, position: usize, start: usize, end: usize, offset: u16) -> bool {
        let byte = |i: usize| self.window[FRONT + if i < WINDOW + AHEAD { i } else { i - WINDOW }];
        let offset = offset as usize + 1;
        offset <= position + start
            && offset <= WINDOW_SIZE
            && (start..end).all(|i| {
                let at = position % WINDOW + i;
                byte(at) == byte(if at >= offset { at - offset } else { at + WINDOW - offset })
            })
    }
}

simd! {
    /// Where in a table the 3 to 8 bytes at each position belong: the highest bits of a sum of products. If there are 7 or 8,
    /// one or two of them don't count.
    pub(super) fn hashes(cpu, found: &mut Found, first: usize, count: usize, used: u8, bits: u32) {
        let bytes = found.window[FRONT + first..].first_chunk().unwrap();
        let [a, b, c] = [0x7a35, 0xb2ad, if used > 4 { 0x91e7 } else { 0 }].map(|x| cpu.all_16(x));
        let (second, third) = (used as usize / 4 + 1, used as usize - 2);
        for at in (0..count).step_by(S::N) {
            // Every two bytes are a number already, for every other position.
            for (odd, hash) in found.hash.iter_mut().enumerate() {
                let word = |n: usize| cpu.load_bytes(bytes, at + odd + n);
                let sum = cpu.add_16(cpu.times_16(word(0), a), cpu.times_16(word(second), b));
                let sum = cpu.add_16(sum, cpu.times_16(word(third), c));
                cpu.store_half(hash, at / 2, cpu.shifted_16(sum, 16 - bits));
            }
        }
    }
}

/// This many bytes stand for a round with about 18 of them, right after one with 6 or 7.
pub(super) const LONG_STRING: u8 = 18;
/// Its hash values come from those of positions that are twice as many bytes from each other.
const STEP: usize = 3;

simd! {
    /// Makes hash values for longer strings out of those that the last round had, from three of them each that are twice as many
    /// bytes apart as `step` says. The candidates of short strings are near, but often there's a longer match farther away,
    /// above all in records with the same few names and numbers.
    pub(super) fn long_hashes(cpu, found: &mut Found, count: usize, step: usize, bits: u32) {
        let factors = [0x7a35, 0xb2ad, 0x91e7].map(|x| cpu.all_16(x));
        for hash in &mut found.hash {
            for at in (0..count.div_ceil(2)).step_by(S::N / 2) {
                let [a, b, c] = [0, 1, 2].map(|n| cpu.times_16(cpu.load_half(hash, at + n * step), factors[n]));
                cpu.store_half(hash, at, cpu.shifted_16(cpu.add_16(cpu.add_16(a, b), c), 16 - bits));
            }
        }
    }
}

/// The 8 bytes in front of a position and those from it on, up to M in all, or as many up to 31 bytes farther on. M may be up to
/// [`AHEAD`] - 31.
#[inline(always)]
pub(super) fn bytes_at<const M: usize>(window: &Window, at: u16, shift: usize) -> &[u8; M] {
    window[at as usize + shift % 32..].first_chunk().unwrap()
}

/// The same for a position of a piece, which begins with these bytes
#[inline(always)]
pub(super) fn own_bytes(bytes: &[u8; PIECE + 16], at: usize) -> &[u8; 16] {
    bytes[at % PIECE..].first_chunk().unwrap()
}

/// Four numbers in one, the first one in the lowest bits
#[inline(always)]
fn four([a, b, c, d]: [u16; 4]) -> u64 {
    (a as u32 | (b as u32) << 16) as u64 | ((c as u32 | (d as u32) << 16) as u64) << 32
}

simd! {
    /// Finds where in the window each hash value was last, and compares the bytes. The table remembers the last position.
    /// The bytes that it compares can also begin a few bytes later.
    pub(super) fn look_up(cpu, found: &mut Found, table: &mut Table, first: usize, shift: usize, count: usize) {
        let Found { window, hash: [even, odd], last, equal, .. } = found;
        let (window, bytes) = (&*window, window[first + shift..].first_chunk().unwrap());
        for i in 0..count.div_ceil(4).min(PIECE / 4) {
            let at = (first + 4 * i) as u16;
            let mut replace = |hash: u16, n: u16| core::mem::replace(&mut table[hash as usize], at.wrapping_add(n));
            let (a, b) = (replace(even[2 * i], 0), replace(odd[2 * i], 1));
            let (c, d) = (replace(even[2 * i + 1], 2), replace(odd[2 * i + 1], 3));
            last[i] = four([a, b, c, d]);
            let own = [0, 1, 2, 3].map(|n| own_bytes(bytes, 4 * i + n));
            equal[i] = cpu.same(own, [a, b, c, d].map(|at| bytes_at(window, at, shift)));
        }
    }
}

simd! {
    /// Takes the candidate that a round has found for each position of a piece. If others are `known`, it has to be longer, but
    /// if nobody has seen where they end, that of a `long` string is the better one.
    fn matches(cpu, found: &mut Found, known: bool, long: bool, first: usize, to: usize, count: usize) {
        let Found { last, equal, offset: offsets, len: lens, front: fronts, .. } = found;
        // The positions - 1 make offsets - 1.
        let (first, [low, high]) = (cpu.all_16((first as u16).wrapping_sub(1)), cpu.numbers());
        let mut at = [cpu.add_16(first, low), cpu.add_16(first, high)];
        let (step, two, long) = (cpu.all_16(S::N as u16), cpu.all(MIN_MATCH as u8 - 1), cpu.all(long as u8));
        for i in (0..count).step_by(S::N) {
            let (position, equal) = (cpu.fours(last, i), cpu.fours(equal, i));
            let offset = [cpu.sub_16(at[0], position[0]), cpu.sub_16(at[1], position[1])];
            at = [cpu.add_16(at[0], step), cpu.add_16(at[1], step)];
            // Nothing is the same if it is too far away.
            let equal = [cpu.if_small_16(equal[0], offset[0]), cpu.if_small_16(equal[1], offset[1])];
            let ([front, bytes], to) = (cpu.packed(equal), to + i);
            let len = cpu.low_ones(bytes);
            let (mut best, mut most, mut in_front) = (offset, len, cpu.and(front, cpu.above(len, two)));
            if known {
                let (old, old_len) = (cpu.load_16(offsets, to), cpu.in_order(cpu.load(lens, to)));
                let take = cpu.above(len, cpu.minus(old_len, long));
                let both = cpu.twice(take);
                best = [cpu.choose(both[0], offset[0], old[0]), cpu.choose(both[1], offset[1], old[1])];
                most = cpu.max(len, old_len);
                in_front = cpu.choose(take, in_front, cpu.in_order(cpu.load(fronts, to)));
            }
            cpu.store_16(offsets, to, best);
            cpu.store(lens, to, cpu.in_order(most));
            cpu.store(fronts, to, cpu.in_order(in_front));
        }
    }
}
