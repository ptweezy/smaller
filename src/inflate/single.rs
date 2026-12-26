//! Decodes the symbols of a block one after the other.
use super::DecompressError::{self, BadData, NoSpace, Truncated};
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
use super::copy;
use super::input::{Input, position};
use super::tables::*;
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;
use core::hint::cold_path;
use core::mem::replace;

/// Where the output goes
pub(super) struct Output<'a> {
    /// The buffer can be larger than what the caller has room for.
    pub(super) data: &'a mut [u8],
    pub(super) at: usize,
    /// The most bytes that fit into the caller's buffer
    pub(super) max: usize,
}

/// A round of the loops writes up to so many bytes, if there is no match of more than 16 bytes: two entries with up to 3
/// literals, as far as the compiler knows, or 7 literals, and the 16 bytes that are always copied.
const ROUND: usize = 7 + 16;
/// The fast ways to copy a match can change up to so many bytes from its start on.
pub(super) const MATCH_ROOM: usize = MAX_MATCH.next_multiple_of(64);
/// With so much room behind the end of the output, everything goes the fast way.
pub(super) const ROOM: usize = 7 + MATCH_ROOM;

/// Decodes up to the end of the block. After `NoSpace`, it can go on with a larger `out.max`, and after `Truncated`, with more input if
/// this was a piece: `s` and `out` are in front of a symbol that isn't decoded yet, which could be the end.
#[inline(never)]
pub(super) fn decode(t: View, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
    if t.litlen.is_empty() {
        return Err(BadData); // It never is. If `fast` had to find that out, there would be two loops here.
    }
    loop {
        let (pos, at) = fast(t, s, out);
        (s.pos, out.at) = (pos & !ENDED, at);
        // `fast` can go past the real ends of the input and the output, but it stops right after the output's. If it is past
        // both, the stream isn't complete, and there may be too little room for it as well.
        if s.pos > s.end {
            if !s.more {
                return Err(Truncated);
            }
            // From the last place in this piece that wasn't past the end, only what is there as a whole counts.
            (out.at, s.pos) = s.before;
        } else if out.at > out.max {
            return Err(NoSpace);
        } else if pos & ENDED != 0 {
            return Ok(());
        }
        if careful(t, s, out)? {
            return Ok(());
        }
    }
}

/// Decodes one litlen entry, so one or two symbols, with all checks. Returns whether the block has ended.
#[cold]
#[inline(never)]
fn careful(t: View, s: &mut Input, out: &mut Output) -> Result<bool, DecompressError> {
    let b = s.peek();
    let left = s.end - s.pos;
    let error = match step(&t, b, left, out.data, out.at, out.max) {
        Ok((bits, end)) => {
            s.pos += bits as u64;
            return Ok(replace(&mut out.at, end) == end);
        }
        Err(NoSpace) => return Err(NoSpace),
        Err(error) => error,
    };
    // Behind the end, all bits are 0. If the entry starts with the same literal when they are 1, that is there as a whole. `fast` has
    // written it already.
    let ones = !0 << left.min(63);
    let [e, other] = [b, b | ones].map(|b| t.litlen[b as usize & (t.litlen.len() - 1)]);
    let has_one = |e: u32| matches!(e >> 6 & 3, 1 | 2);
    s.half = has_one(e) && has_one(other) && (e ^ other) >> 16 & 0xff == 0;
    Err(error)
}

/// Decodes the litlen entry at the lowest bit of `b`, which has `left` bits. Returns how many of them that has used, and where the
/// output ends then. If the block ends there, this is still `at`.
#[cold]
#[inline(never)]
fn step(t: &View, b: u64, left: u64, out: &mut [u8], at: usize, max: usize) -> Result<(u32, usize), DecompressError> {
    let x = t.step(b);
    let to = at + x.num_literals;
    let end = to + x.len;
    if x.bits as u64 > left {
        return Err(Truncated);
    }
    if x.len != 0 && x.offset.wrapping_sub(1) >= to {
        return Err(BadData);
    }
    if end > max {
        return Err(NoSpace);
    }
    let mut text = x.entry >> 16;
    for i in at..to {
        no_unrolling();
        out[i] = text as u8;
        text >>= 8;
    }
    copy_plain(out, to, x.offset, x.len);
    Ok((x.bits, end))
}

/// In a position in the input: the block has ended there.
const ENDED: u64 = 1 << 63;
/// Decodes as long as there is so much input and room for output that nothing has to be checked, up to the end of the block or another
/// entry that is left to [`careful`]. Returns where that is in the input, maybe with [`ENDED`], and in the output. (While it runs,
/// these aren't worth registers.)
fn fast(t: View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return fast_loop(Neon::get(), t, s, out);
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = Avx2::get() {
        return fast_avx2(cpu, cpu, t, s, out);
    }
    #[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
    fast_plain(t, s, out)
}
/// This would need so many registers in its caller that small streams would take longer on other CPUs.
#[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
#[inline(never)]
fn fast_plain(t: View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    fast_loop((), t, s, out)
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    fn fast_avx2(cpu: Avx2, t: View, s: &mut Input, out: &mut Output) -> (u64, usize) { fast_loop(cpu, t, s, out) }
}

/// Copies a match, as far as there is room.
#[inline(never)]
pub(super) fn copy_plain(out: &mut [u8], to: usize, offset: usize, len: usize) {
    let (mut at, end, mut distance) = (to, to + len, offset);
    while at < end {
        no_unrolling();
        let Some(part) = out.get_mut(at.wrapping_sub(distance)..at + 16) else {
            // too near to the end
            for i in at..end.min(out.len()) {
                no_unrolling();
                out[i] = out[i.wrapping_sub(offset)];
            }
            return;
        };
        let bytes: [u8; 16] = *part.first_chunk().unwrap();
        *part.last_chunk_mut().unwrap() = bytes;
        at += distance.min(16);
        // The bytes repeat, so that they are also right at twice the distance.
        distance <<= (distance < 16) as usize;
    }
}

/// What the loops do differently on some CPUs
trait Cpu: Copy {
    /// Whether the loop also has what makes it faster, but larger
    const LARGE: bool;
    /// Only for the larger one: the first `offset` of these bytes again and again
    #[inline(always)]
    fn repeat(self, part: [u8; 16], _offset: usize) -> [u8; 16] {
        part
    }
    /// Copies a match as far as there is room, or only what it has behind its first 16 bytes. Up to [`MATCH_ROOM`] bytes can change.
    #[inline(always)]
    fn copy(self, out: &mut [u8], to: usize, offset: usize, len: usize) {
        copy_plain(out, to, offset, len);
    }
    /// The lowest `n & 63` bits of v
    #[inline(always)]
    fn low_bits(self, v: u64, n: u32) -> u64 {
        v & ((1 << (n & 63)) - 1)
    }
    /// The extra bits of an entry (see [`extra`])
    #[inline(always)]
    fn extra(self, b: u64, e: u32) -> usize {
        // (`& 15` would be right for all entries, but it takes one more instruction.)
        (self.low_bits(b, e) >> (e >> 9 & 63)) as usize
    }
}
/// Plain code
#[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
impl Cpu for () {
    const LARGE: bool = false;
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
impl Cpu for Avx2 {
    const LARGE: bool = true;
    #[inline(always)]
    fn repeat(self, part: [u8; 16], offset: usize) -> [u8; 16] {
        copy::repeat_lanes(self, part, offset)
    }
    #[inline(always)]
    fn copy(self, out: &mut [u8], to: usize, offset: usize, len: usize) {
        copy::near_match_lanes(self, out, to, offset, len);
    }
    #[inline(always)]
    fn low_bits(self, v: u64, n: u32) -> u64 {
        low_bits_avx2(self, v, n)
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    // The mask is the only one that doesn't make the compiler do this before it shifts by the same number.
    fn low_bits_avx2(v: u64, n: u32) -> u64 { core::arch::x86_64::_bzhi_u64(v, n & !0xc0) }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
impl Cpu for Neon {
    const LARGE: bool = true;
    #[inline(always)]
    fn repeat(self, part: [u8; 16], offset: usize) -> [u8; 16] {
        copy::repeat_lanes(self, part, offset)
    }
    #[inline(always)]
    fn copy(self, out: &mut [u8], to: usize, offset: usize, len: usize) {
        copy::near_match_lanes(self, out, to, offset, len);
    }
}

/// In the result of [`at_once`]: what comes next can be a literal, too.
const ALL: u32 = 1 << 31;
/// Decodes several literals at once in a block that has nearly nothing else, or in a static one. Returns how many bits they use and how
/// many there are. `buf` has at least 57 bits. In static blocks, `nines` says that some of the literals probably have 9 bits.
#[inline(never)]
fn at_once(litlen: &[u32], flat: u32, nines: bool, buf: u64, window: &mut [u8; ROUND]) -> (u32, u32) {
    let look_up = |b: u64| litlen[b as usize & (litlen.len() - 1)];
    if flat != EIGHTS {
        // Most entries use the same number of bits, so four of them can be looked up at once.
        let (used, literals) = (flat & 63, flat >> 6 & 3);
        let (mut n, mut is_same) = (0, true);
        for i in 0..4 {
            let e = look_up(buf >> (i * used & 63));
            put(window, (i * literals) as usize, ((e >> 16) as u16).to_le_bytes());
            is_same &= (e ^ flat) & FLAT_MASK == 0;
            n += is_same as u32;
        }
        // If the CPU has guessed this, the next ones don't have to wait.
        if likely(is_same) {
            return (4 * used, 4 * literals | ALL);
        }
        return (n * used, n * literals);
    }
    if !nines {
        // The codes of 8 bits are 0x30 to 0xbf. So the first two bits aren't both 1, and if they are both 0, the next two are both 1.
        let (second, third, fourth) = (buf >> 1, buf >> 2, buf >> 3);
        let other = (buf & second | !(buf | second | third & fourth)) & 0x0101_0101_0101_0101;
        let codes = buf.reverse_bits().swap_bytes();
        put(window, 0, codes.wrapping_sub(0x3030_3030_3030_3030).to_le_bytes());
        if likely(other & ((1 << 56) - 1) == 0) {
            return (56, 7 | ALL);
        }
        let bits = other.trailing_zeros();
        return (bits, bits / 8);
    }
    // Codes from 0xc0 on are 8 lengths of 8 bits, and then the literals of 9 bits. Those below 0x30 have 7 bits.
    let (both, any) = (buf & buf >> 1, buf | buf >> 1);
    let above = any >> 2 | buf >> 4;
    let nine = both & above;
    let other = !(any | both >> 2) | both & !above;
    // One bit is set: where the next literal starts.
    let (mut here, mut starts) = (1u64, 0);
    for literal in &mut window[..6] {
        no_unrolling();
        *literal = (look_up(buf >> (here.trailing_zeros() & 63)) >> 16) as u8;
        starts |= here;
        here = (here + (here & nine)) << 8;
    }
    let bits = (starts & other | here).trailing_zeros();
    (bits, bits / 8 | if bits >= 48 { ALL } else { 0 })
}

#[inline(always)]
fn fast_loop<C: Cpu>(cpu: C, t: View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    let (all, View { litlen, offset: offsets, flat, .. }) = (s.data, t);
    let Output { data: out, at, max } = out;
    let (mut at, mut next) = (*at, (s.pos >> 3) as usize);
    let nothing = (s.pos, at);
    let Some(data) = all.get(..s.near) else { return nothing };
    let (Some(last), Some(limit)) = (data.len().checked_sub(8), out.len().checked_sub(ROUND)) else {
        return nothing;
    };
    // The compiler knows what these mean: no index that has been masked can be too large, and neither can one up to `last_from` for
    // 16 bytes.
    let Some(mask) = litlen.len().checked_sub(1) else { return nothing };
    let look_up = |b: u64| litlen[b as usize & mask];
    let last_from = out.len() - 16;
    let limit = limit.min(*max);
    let Some(first) = all.get(next..).and_then(|d| d.first_chunk()) else { return nothing };
    // The low 6 bits of `left` say how many bits of `buf` are valid at least. `next` is the byte that the bits behind those
    // come from.
    let mut buf = u64::from_le_bytes(*first) >> (s.pos & 7);
    let mut left = 56 - (s.pos & 7) as u32;
    next += 7;
    let mut e = look_up(buf);
    // For static blocks: the last literals weren't all of 8 bits.
    let mut nines = false;

    /// Fills `buf`. Then all 64 bits are valid, although `left` only counts whole bytes.
    macro_rules! refill {
        ($rounds:lifetime) => {
            let more = if likely(next <= last) {
                load64(data, next)
            } else {
                match s.load_behind(at, next, left) {
                    Some(more) => more,
                    None => break $rounds false,
                }
            };
            buf |= more << (left & 63);
            next += (!left >> 3 & 7) as usize;
            left |= 56;
        };
    }

    let ended = 'rounds: loop {
        refill!('rounds);

        if C::LARGE && unlikely(flat != 0) {
            // First, as many literals as possible at once
            if at > limit {
                break false;
            }
            let (bits, literals) = at_once(litlen, flat, nines, buf, out[at..].first_chunk_mut().unwrap());
            buf >>= bits & 63;
            left = left.wrapping_sub(bits);
            at += (literals & !ALL) as usize;
            e = look_up(buf);
            if literals & ALL != 0 {
                continue;
            }
            nines = bits & 7 != 0 || e & SPECIAL != SPECIAL;
            // The next one is different. That can take more than what is left in `buf`.
            refill!('rounds);
        }

        if at > limit {
            break false;
        }
        // Two entries without a match use up to 24 bits. One and a match use up to 12 + 12 + 5 + 8 + 13, and the next index needs 12
        // more.
        let mut literals = (e >> 6 & 3) as usize;
        let mut c = buf >> (e & 63);
        let mut first = 0;
        'round: {
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            if e & (NO_OFFSET | LONG) != 0 {
                put(window, 0, ((e >> 16) as u16).to_le_bytes());
                if unlikely(literals == 3) {
                    break 'round;
                }
                left = left.wrapping_sub(e);
                first = literals;
                buf = c;
                e = look_up(c);
                c = buf >> (e & 63);
                literals = (e >> 6 & 3) as usize;
                if e & (NO_OFFSET | LONG) != 0 {
                    put(window, first, ((e >> 16) as u16).to_le_bytes());
                    if unlikely(literals == 3) {
                        break 'round;
                    }
                    left = left.wrapping_sub(e);
                    at += first + literals;
                    buf = c;
                    e = look_up(c);
                    continue 'rounds;
                }
            }
            // What the next round has to wait for comes first.
            let o = offsets[c as u8 as usize];
            let mut d = c >> (o & 63);
            let mut after = look_up(d);
            // Without a literal in front of the match, two bytes go where nobody has to wait for them.
            let (done, text) = if literals == 3 { (first, first + 16) } else { (first + literals, first) };
            put(window, text, ((e >> 16) as u16).to_le_bytes());
            let to = at + done;
            let mut end = at + first + literals + (e >> 24) as usize + cpu.extra(buf, e);
            let offset = (o >> 16) as usize + cpu.extra(c, o);
            let from = to.wrapping_sub(offset); // too large if the offset is
            if from > last_from {
                cold_path();
                break 'round;
            }
            if o & LONG != 0 {
                cold_path();
                break 'round;
            }
            left = left.wrapping_sub(e).wrapping_sub(o);
            let part = cpu.repeat(*out[from..].first_chunk().unwrap(), offset);
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            put(window, done, part);
            if end > to + if C::LARGE { 16 } else { offset.min(16) } {
                cold_path();
                // In data that repeats, the same match often follows again and again. (`bits` is 2 to 40.)
                let bits = e.wrapping_add(o) & 63;
                if C::LARGE && literals == 3 && (buf ^ d) << (bits.wrapping_neg() & 63) == 0 {
                    let len = (end - to) as u32;
                    // Behind them, there have to be enough bits for `e`.
                    let same = (buf ^ d).trailing_zeros().min((left & 63).saturating_sub(LITLEN_BITS as u32));
                    let n = (same / bits.max(1)).min(limit.saturating_sub(end) as u32 / len.max(1));
                    left = left.wrapping_sub(n * bits);
                    end += (n * len) as usize;
                    d >>= n * bits & 63;
                    after = look_up(d);
                }
                let far = offset as u16 as usize; // So the compiler knows that nothing overflows.
                if far >= 32
                    && let Some(mut rest) = out.get_mut(from..end + 63)
                {
                    while rest.len() >= far + 64 {
                        for i in [0, 32] {
                            let bytes: [u8; 32] = *rest[i..].first_chunk().unwrap();
                            *rest[far + i..].first_chunk_mut().unwrap() = bytes;
                        }
                        rest = &mut rest[64..];
                    }
                } else {
                    cpu.copy(out, to, offset, end - to);
                }
            }
            (at, buf, e) = (end, d, after);
            continue 'rounds;
        }
        // The end of the block, or `e` or the offset behind it isn't in the tables.
        cold_path();
        at += first;
        // Behind the end of the room, nothing counts as done, not even the end of the block. The next round stops in front of it.
        if e & UNKNOWN == END_OF_BLOCK && at <= limit {
            left = left.wrapping_sub(e);
            break true;
        }
        if first != 0 {
            continue; // More bits have to be valid, as many as at the start of a round.
        }
        let Ok((bits, end)) = step(&t, buf, 64, out, at, out.len()) else { break false };
        if end == at {
            break false;
        }
        left = left.wrapping_sub(bits);
        buf >>= bits & 63;
        at = end;
        e = look_up(buf);
    };
    (position(next, left) | (ended as u64) << 63, at)
}

#[cfg(test)]
mod tests {
    use crate::common::EOB;
    use crate::cpu::limit_cpu_features;
    use crate::{Decompressor, Format, StreamDecompressor};
    use alloc::vec::Vec;

    /// Pseudo-random numbers below `n`
    struct Random(u64);
    impl Random {
        fn below(&mut self, n: usize) -> usize {
            self.0 = self.0.wrapping_mul(0xd134_2543_de82_ef95).wrapping_add(1);
            ((self.0 >> 32) * n as u64 >> 32) as usize
        }
    }

    /// The input, bit by bit
    struct Bits(Vec<bool>);
    impl Bits {
        fn put(&mut self, v: usize, n: usize) {
            self.0.extend((0..n).map(|i| v >> i & 1 != 0));
        }
        /// Writes the symbol of a code with these lengths.
        fn symbol(&mut self, lens: &[u8], symbol: usize) {
            let n = lens[symbol];
            let shorter: usize = lens.iter().filter(|&&l| l != 0 && l < n).map(|&l| 1 << (n - l)).sum();
            let code = shorter + lens[..symbol].iter().filter(|&&l| l == n).count();
            self.0.extend((0..n).rev().map(|i| code >> i & 1 != 0));
        }
        fn bytes(&self) -> Vec<u8> {
            self.0.chunks(8).map(|b| b.iter().rev().fold(0, |v, &b| v << 1 | b as u8)).collect()
        }
    }

    /// The loop stops wherever there is no more room, and then goes on. That can be next to the end of a block.
    #[test]
    fn end_near_limits() {
        let lens: Vec<u8> =
            [(8, 144), (9, 112), (7, 24), (8, 8)].iter().flat_map(|&(n, num)| [n].repeat(num)).collect();
        let mut rng = Random(1);
        // The limits: a part of a block, and what the smaller window has room for
        let sizes = if cfg!(miri) { 4094..4100 } else { 3740..4120 };
        for size in sizes {
            let (mut s, mut out) = (Bits(Vec::new()), Vec::new());
            for is_last in [false, true] {
                s.put(is_last as usize | 1 << 1, 3);
                for _ in 0..if is_last { 5000 } else { size } {
                    let literal = rng.below(256);
                    s.symbol(&lens, literal);
                    out.push(literal as u8);
                }
                s.symbol(&lens, EOB);
            }
            let stream = s.bytes();
            for features in [0, !0] {
                limit_cpu_features(features);
                let mut found = alloc::vec![0; out.len()];
                assert!(Decompressor::new().decompress(Format::Raw, &stream, &mut found).is_ok(), "{size}");
                assert!(found == out, "{size}");
                let (mut d, mut rest, mut at) = (StreamDecompressor::new(Format::Raw), &stream[..], 0);
                while let Some(chunk) = d.next_chunk(&mut rest).unwrap() {
                    assert!(out[at..].starts_with(chunk), "{size}: behind {at}");
                    at += chunk.len();
                }
                assert_eq!((d.result(), at), (Ok(()), out.len()), "{size}");
            }
            limit_cpu_features(!0);
        }
    }

    /// The loop takes several matches at once if one follows itself again and again. Nothing else must be taken for one of them, and
    /// what comes behind them has to be found.
    #[test]
    fn repeated_matches() {
        /// Symbols, their first lengths and offsets, and the extra bits
        const LENGTHS: [[usize; 3]; 5] = [[258, 4, 0], [270, 23, 2], [280, 115, 4], [284, 227, 5], [285, 258, 0]];
        const OFFSETS: [[usize; 3]; 7] =
            [[0, 1, 0], [2, 3, 0], [5, 7, 1], [9, 25, 3], [13, 97, 5], [20, 1025, 9], [27, 12289, 12]];
        let mut rng = Random(1);
        let mut d = Decompressor::new();
        for round in 0..if cfg!(miri) { 3 } else { 300 } {
            // The lengths of the codes are 1, 2, 3 and so on, for the symbols in any order.
            let mut lens = [[0u8; 286], [0; 286]];
            let used = [&LENGTHS.map(|l| l[0])[..], &[97, 98, 0, EOB]].concat();
            for (lens, mut symbols) in lens.iter_mut().zip([used, OFFSETS.map(|o| o[0]).to_vec()]) {
                let most = symbols.len() - 1;
                for n in 1..=most + 1 {
                    lens[symbols.swap_remove(rng.below(symbols.len()))] = n.min(most) as u8;
                }
            }
            let [litlen, offset] = &lens;
            let mut s = Bits(Vec::new());
            s.put(1 | 2 << 1 | 29 << 3 | 29 << 8 | 15 << 13, 17);
            s.put(0, 9); // no symbols for repeated lengths, but the others have 4 bits
            (0..16).for_each(|_| s.put(4, 3));
            for &n in litlen.iter().chain(&offset[..30]) {
                s.symbol(&[4; 16], n as usize);
            }
            let (mut out, size) = (Vec::new(), rng.below(60_000));
            while out.len() < size {
                let [symbol, first, more] = LENGTHS[rng.below(LENGTHS.len())];
                let [offset_symbol, near, further] = OFFSETS[rng.below(OFFSETS.len())];
                let (a, b) = (rng.below(1 << more), rng.below(1 << further));
                if near + b > out.len() || rng.below(3) == 0 {
                    let literal = [97, 98, 0][rng.below(3)];
                    s.symbol(litlen, literal);
                    out.push(literal as u8);
                    continue;
                }
                for _ in 0..=rng.below(60) {
                    s.symbol(litlen, symbol);
                    s.put(a, more);
                    s.symbol(offset, offset_symbol);
                    s.put(b, further);
                    (0..first + a).for_each(|_| out.push(out[out.len() - near - b]));
                }
            }
            s.symbol(litlen, EOB);
            let stream = s.bytes();
            let mut found = alloc::vec![1; out.len()];
            assert!(d.decompress(Format::Raw, &stream, &mut found).is_ok(), "round {round}");
            assert!(found == out, "round {round}: at {:?}", (0..out.len()).find(|&i| found[i] != out[i]));
        }
    }
}
