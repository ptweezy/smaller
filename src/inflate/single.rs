//! Decodes the symbols of a block one after the other.
use super::DecompressError::{self, BadData, NoSpace, Truncated};
use super::input::{Input, position};
use super::tables::*;
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;

/// Where the output goes
pub(super) struct Output<'a> {
    /// The buffer can be larger than what the caller has room for.
    pub(super) data: &'a mut [u8],
    pub(super) at: usize,
    /// The most bytes that fit into the caller's buffer
    pub(super) max: usize,
}

/// Why [`fast`] has stopped
#[derive(PartialEq)]
enum Stop {
    /// There isn't enough input or room for the output left.
    Limit,
    /// The block has ended.
    End,
    /// The next symbol needs [`careful`].
    Rare,
}
/// A round of the loops writes up to so many bytes, if there is no match of more than 16 bytes: two entries with up to 3
/// literals, as far as the compiler knows, or 7 literals, and the 16 bytes that are always copied.
const ROUND: usize = 7 + 16;
/// With so much room behind the end of the output, everything goes the fast way: longer matches write up to 31 bytes
/// more than they have.
pub(super) const ROOM: usize = 7 + 32;
/// Look up what comes after a match before it is clear that there is one. If the CPU has guessed wrong, it is at least there
/// already, but if there is a literal, that was for nothing. On Neoverse N2, this costs more than it saves.
const EARLY: bool = cfg!(any(target_arch = "x86", target_arch = "x86_64"));

/// Decodes up to the end of the block. After `NoSpace`, it can go on with a larger `out.max`, and after `Truncated`, with more input if
/// this was a piece: `s` and `out` are in front of a symbol that isn't decoded yet, which could be the end.
#[inline(never)]
pub(super) fn decode(t: View, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
    if t.litlen.is_empty() {
        return Err(BadData); // It never is. If `fast` had to find that out, there would be two loops here.
    }
    loop {
        let stop = fast(t, s, out);
        // `fast` can go past the real ends of the input and the output, but it stops right after the output's. If it is past
        // both, the stream isn't complete, and there may be too little room for it as well.
        if s.pos > s.end {
            if s.more {
                go_back(t, s, out);
            }
            return Err(Truncated);
        }
        if out.at > out.max {
            return Err(NoSpace);
        }
        if stop == Stop::End || careful(t, s, out)? {
            return Ok(());
        }
    }
}

/// Goes back to the last symbol that is there as a whole, after `fast` has gone past the end of a piece. After a match, `fast` always
/// asks whether that has happened. So behind the last place that wasn't past the end, only literals can still be complete, and those
/// are in the output already.
#[inline(never)]
fn go_back(t: View, s: &mut Input, out: &mut Output) {
    (out.at, s.pos) = s.before;
    loop {
        let b = s.peek();
        let look_up = |b: u64| t.litlen[b as usize & (t.litlen.len() - 1)];
        let e = look_up(b);
        let literals = e >> 6 & 3;
        let pos = s.pos + (e & 63) as u64;
        if e & NO_OFFSET == 0 || literals == 3 || pos > s.end {
            // Behind the end, all bits are 0. If the entry starts with the same literal when they are 1, that is there as a whole.
            let other = look_up(b | !0 << (s.end - s.pos).min(63));
            let has_one = |e: u32| matches!(e >> 6 & 3, 1 | 2);
            s.half = has_one(e) && has_one(other) && (e ^ other) >> 16 & 0xff == 0;
            return;
        }
        (s.pos, out.at) = (pos, out.at + literals as usize);
    }
}

/// Decodes one litlen entry, so one or two symbols, with all checks. Returns whether the block has ended.
#[cold]
#[inline(never)]
fn careful(t: View, s: &mut Input, out: &mut Output) -> Result<bool, DecompressError> {
    let b = s.peek();
    let x = t.step(b);
    let pos = s.pos + x.bits as u64;
    let start = out.at;
    let at = start + x.num_literals;
    let end = at + x.len;
    let error = if pos > s.end {
        Truncated
    } else if x.len != 0 && x.offset.wrapping_sub(1) >= at {
        BadData
    } else if end > out.max {
        NoSpace
    } else {
        (s.pos, out.at) = (pos, end);
        let mut text = x.entry >> 16;
        for i in start..end {
            no_unrolling();
            if i >= at {
                text = out.data[i.wrapping_sub(x.offset)] as u32;
            }
            out.data[i] = text as u8;
            text >>= 8;
        }
        return Ok(start == end);
    };
    if error != NoSpace {
        s.before = (out.at, s.pos);
        go_back(t, s, out);
    }
    Err(error)
}

/// Decodes as long as there is so much input and room for output that nothing has to be checked.
fn fast(t: View, s: &mut Input, out: &mut Output) -> Stop {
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
fn fast_plain(t: View, s: &mut Input, out: &mut Output) -> Stop {
    fast_loop((), t, s, out)
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    fn fast_avx2(cpu: Avx2, t: View, s: &mut Input, out: &mut Output) -> Stop { fast_loop(cpu, t, s, out) }
}

/// What the loops do differently on some CPUs
trait Cpu: Copy {
    /// Copies a match to `out[at + done..]`. There is room for [`ROUND`] bytes at `at`, `done` is up to 7, and the match
    /// starts at least 16 bytes in front of the end of `out`. It writes up to 31 bytes more than `len`, and returns false
    /// if there may not be enough room for that.
    #[inline(always)]
    fn copy(self, out: &mut [u8], at: usize, done: usize, offset: usize, len: usize) -> bool {
        let (mut at, mut offset, end) = (at + done, offset, at + done + len);
        loop {
            let part: [u8; 16] = *out[at - offset..].first_chunk().unwrap();
            put(out, at, part);
            at += offset.min(16);
            if likely(at >= end) {
                return true;
            }
            if at + 16 > out.len() {
                return false;
            }
            // The bytes repeat, so that they are also right at twice the distance.
            offset <<= (offset < 16) as usize;
        }
    }
    /// The lowest `n & 63` bits of v
    #[inline(always)]
    fn low_bits(self, v: u64, n: u32) -> u64 {
        v & ((1 << (n & 63)) - 1)
    }
    /// The extra bits of an entry (see [`extra`])
    #[inline(always)]
    fn extra(self, b: u64, e: u32) -> u32 {
        (self.low_bits(b, e) >> (e >> 9 & 15)) as u32
    }
}
/// Plain code
#[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
impl Cpu for () {}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
impl Cpu for Avx2 {
    #[inline(always)]
    fn copy(self, out: &mut [u8], at: usize, done: usize, offset: usize, len: usize) -> bool {
        copy_patterns(out, at, done, offset, len, |part, by| shuffle_avx2(self, part, by))
    }
    #[inline(always)]
    fn low_bits(self, v: u64, n: u32) -> u64 {
        low_bits_avx2(self, v, n)
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    fn shuffle_avx2(part: [u8; 16], by: &[u8; 16]) -> [u8; 16] {
        use crate::mem::{load128, store128};
        let mut part = part;
        let v = core::arch::x86_64::_mm_shuffle_epi8(load128(&part), load128(by));
        store128(&mut part, v);
        part
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    // The mask is the only one that doesn't make the compiler do this before it shifts by the same number.
    fn low_bits_avx2(v: u64, n: u32) -> u64 { core::arch::x86_64::_bzhi_u64(v, n & !0xc0) }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
impl Cpu for Neon {
    #[inline(always)]
    fn copy(self, out: &mut [u8], at: usize, done: usize, offset: usize, len: usize) -> bool {
        copy_patterns(out, at, done, offset, len, |part, by| shuffle_neon(self, part, by))
    }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
    fn shuffle_neon(part: [u8; 16], by: &[u8; 16]) -> [u8; 16] {
        use crate::mem::{load128, store128};
        let mut part = part;
        let v = core::arch::aarch64::vqtbl1q_u8(load128(&part), load128(by));
        store128(&mut part, v);
        part
    }
}

/// Row n: where to take 16 bytes from so that the first n of them repeat
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
pub(super) static REPEAT: [[u8; 16]; 17] = {
    let mut t = [[0; 16]; 17];
    let mut i = 16;
    while i < 17 * 16 {
        t[i / 16][i % 16] = (i % 16 % (i / 16)) as u8;
        i += 1;
    }
    t
};

/// [`Cpu::copy`] for CPUs that can make 16 bytes with any period at once
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
#[inline(always)]
fn copy_patterns(
    out: &mut [u8],
    at: usize,
    done: usize,
    offset: usize,
    len: usize,
    shuffle: impl Fn([u8; 16], &[u8; 16]) -> [u8; 16],
) -> bool {
    let mut to = at + done;
    let part = shuffle(*out[to - offset..].first_chunk().unwrap(), &REPEAT[offset.min(16)]);
    let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
    put(window, done, part);
    if likely(len <= 16) {
        return true;
    }
    let end = to + len;
    if end + 32 > out.len() {
        return false;
    }
    if offset >= 32 {
        while to < end {
            let part: [u8; 32] = *out[to - offset..].first_chunk().unwrap();
            put(out, to, part);
            to += 32;
        }
        return true;
    }
    // Only the first `step` bytes of this are right. The next part overwrites the others.
    let (part, step): ([u8; 32], _) = if offset < 16 {
        (*[part; 2].as_flattened().first_chunk().unwrap(), 16 - 16 % offset)
    } else {
        (*out[to - offset..].first_chunk().unwrap(), offset)
    };
    while to < end {
        put(out, to, part);
        to += step;
    }
    true
}

/// In the result of [`at_once`]: what comes next can be a literal, too.
const ALL: u32 = 1 << 31;
/// Decodes several literals at once in a block that has nearly nothing else, or in a static one. Returns how many bits they use and how
/// many there are. `buf` has at least 57 bits. In static blocks, `nines` says that some of the literals probably have 9 bits.
#[inline(never)]
fn at_once(t: &View, nines: bool, buf: u64, window: &mut [u8; ROUND]) -> (u32, u32) {
    let look_up = |b: u64| t.litlen[b as usize & (t.litlen.len() - 1)];
    if t.flat != EIGHTS {
        // Most entries use the same number of bits, so four of them can be looked up at once.
        let (used, literals) = (t.flat & 63, t.flat >> 6 & 3);
        let (mut n, mut is_same) = (0, true);
        for i in 0..4 {
            let e = look_up(buf >> (i * used & 63));
            put(window, (i * literals) as usize, ((e >> 16) as u16).to_le_bytes());
            is_same &= (e ^ t.flat) & FLAT_MASK == 0;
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
fn fast_loop(cpu: impl Cpu, t: View, s: &mut Input, out: &mut Output) -> Stop {
    let all = s.data;
    let Output { data: out, at: out_at, max } = out;
    let (mut at, mut next) = (*out_at, (s.pos >> 3) as usize);
    let Some(data) = all.get(..s.near) else { return Stop::Limit };
    let (Some(last), Some(limit)) = (data.len().checked_sub(8), out.len().checked_sub(ROUND)) else {
        return Stop::Limit;
    };
    // The compiler knows what this means: no index that has been masked can be too large.
    let Some(mask) = t.litlen.len().checked_sub(1) else { return Stop::Limit };
    let look_up = |b: u64| t.litlen[b as usize & mask];
    let limit = limit.min(*max);
    let Some(first) = all.get(next..).and_then(|d| d.first_chunk()) else { return Stop::Limit };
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
                    None => break $rounds Stop::Limit,
                }
            };
            buf |= more << (left & 63);
            next += (!left >> 3 & 7) as usize;
            left |= 56;
        };
    }

    let stop = 'rounds: loop {
        refill!('rounds);

        if t.flat != 0 {
            // First, as many literals as possible at once
            if at > limit {
                break Stop::Limit;
            }
            let (bits, literals) = at_once(&t, nines, buf, out[at..].first_chunk_mut().unwrap());
            let is_all = literals & ALL != 0;
            let literals = (literals & !ALL) as usize;
            buf >>= bits & 63;
            left = left.wrapping_sub(bits);
            at += literals;
            e = look_up(buf);
            if is_all {
                continue;
            }
            nines = bits & 7 != 0 || e & SPECIAL != SPECIAL;
            // The next one is different. That can take more than what is left in `buf`.
            refill!('rounds);
        }

        // Two entries without a match use up to 24 bits. One and a match use up to 12 + 12 + 5 + 8 + 13, and the next index
        // needs 12 more.
        for _ in 0..2 {
            if at > limit {
                break 'rounds Stop::Limit;
            }
            // Look up what comes after a literal before it is clear whether this is one. If the CPU has guessed wrong, it is at
            // least there already.
            let c = buf >> (e & 63);
            let after_literal = look_up(c);
            let look_up_match = || {
                let o = t.offset[c as u8 as usize];
                let d = c >> (o & 63);
                (o, d, look_up(d))
            };
            let early = if EARLY { look_up_match() } else { (0, 0, 0) };
            let literals = (e >> 6 & 3) as usize;
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            put(window, 0, ((e >> 16) as u16).to_le_bytes());

            if e & NO_OFFSET != 0 {
                if literals == 3 {
                    if e & LONG != 0 {
                        break 'rounds Stop::Rare;
                    }
                    left = left.wrapping_sub(e);
                    break 'rounds Stop::End;
                }
                left = left.wrapping_sub(e);
                at += literals;
                buf = c;
                e = after_literal;
                continue;
            }
            let (mut o, mut d, mut after_match) = if EARLY { early } else { look_up_match() };
            let (literals, min) = if literals == 3 { (0, MIN_MATCH) } else { (literals, 0) };
            let mut len = (e >> 24) as usize + min + cpu.extra(buf, e) as usize;
            let (mut c, mut used) = (c, e);
            if unlikely(e & LONG != 0) {
                // Some extra bits of the length weren't in the index.
                let missing = e >> 16 & 7;
                len =
                    (e >> 24) as usize + min + ((cpu.low_bits(buf >> LITLEN_BITS, missing) as usize) << (e >> 19 & 7));
                used = LITLEN_BITS as u32 + missing;
                c = buf >> used;
                o = t.offset[c as u8 as usize];
                d = c >> (o & 63);
                after_match = look_up(d);
            }
            let offset = ((o >> 16) + cpu.extra(c, o)) as usize;
            let to = at + literals;
            let from = to.wrapping_sub(offset); // too large if the offset is
            let ok = o & LONG == 0 && from <= limit + 7;
            if unlikely(!ok || !cpu.copy(out, at, literals, offset, len)) {
                break 'rounds Stop::Rare;
            }
            left = left.wrapping_sub(used).wrapping_sub(o);
            at = to + len;
            buf = d;
            e = after_match;
            continue 'rounds;
        }
    };
    *out_at = at;
    s.pos = position(next, left);
    stop
}
