//! Decodes the symbols of a block one after the other.
use super::DecompressError::{self, BadData, NoSpace, Truncated};
use super::input::Input;
use super::tables::*;
use crate::common::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;
use core::hint::select_unpredictable;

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
    /// The next symbol needs [`one_step`].
    Rare,
}
/// A round of the loops writes up to so many bytes, if there is no match of more than 16 bytes: two entries with up to 3
/// literals, as far as the compiler knows, or 7 literals, and the 16 bytes that are always copied.
const ROUND: usize = 7 + 16;
/// With so much room behind the end of the output, everything goes the fast way: longer matches write up to 31 bytes
/// more than they have.
pub(super) const ROOM: usize = 7 + 32;

/// Decodes up to the end of the block.
pub(super) fn decode(t: View, s: &mut Input, out: &mut Output) -> Result<(), DecompressError> {
    loop {
        let stop = fast(t, s, out);
        // `fast` can go past the real ends of the input and the output, but it stops right after the output's. If it is past
        // both, the stream isn't complete, and there may be too little room for it as well.
        if s.pos > s.end {
            return Err(Truncated);
        }
        if out.at > out.max {
            return Err(NoSpace);
        }
        if stop == Stop::End {
            return Ok(());
        }
        if s.is_near_end() && s.enter_tail() {
            continue;
        }
        loop {
            if one_step(t, s, out)? {
                return Ok(());
            }
            if out.at + ROUND <= out.data.len() {
                break;
            }
            // This goes on to the end of the output.
            if s.is_near_end() {
                s.enter_tail();
            }
        }
    }
}

/// Decodes one litlen entry, so one or two symbols, with all checks. Returns whether the block has ended.
#[cold]
#[inline(never)]
fn one_step(t: View, s: &mut Input, out: &mut Output) -> Result<bool, DecompressError> {
    let bad = |pos: u64| if pos + MAX_CODELEN as u64 > s.end { Truncated } else { BadData };
    let x = t.step(s.peek()).map_err(|n| bad(s.pos + n as u64))?;
    let pos = s.pos + x.bits as u64;
    if pos > s.end {
        return Err(Truncated);
    }
    s.pos = pos;
    if x.end {
        return Ok(true);
    }
    let at = out.at + x.num_literals;
    if x.offset > at {
        return Err(BadData);
    }
    if at + x.len > out.max {
        return Err(NoSpace);
    }
    out.data[out.at..at].copy_from_slice(&x.literals[..x.num_literals]);
    if x.offset >= x.len {
        out.data.copy_within(at - x.offset..at - x.offset + x.len, at);
    } else {
        for i in at..at + x.len {
            no_unrolling();
            out.data[i] = out.data[i - x.offset];
        }
    }
    out.at = at + x.len;
    Ok(false)
}

/// Decodes as long as there is so much input and room for output that nothing has to be checked.
fn fast(t: View, s: &mut Input, out: &mut Output) -> Stop {
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return fast_loops(Neon::get(), t, s, out);
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = Avx2::get() {
        return fast_avx2(cpu, t, s, out);
    }
    #[cfg(not(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")))]
    fast_loops((), t, s, out)
}
#[inline(always)]
fn fast_loops(cpu: impl Cpu, t: View, s: &mut Input, out: &mut Output) -> Stop {
    match t {
        View::Static => static_loop(cpu, s, out),
        View::Dynamic(t) => fast_loop(cpu, t, s, out),
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    fn fast_avx2(t: View, s: &mut Input, out: &mut Output) -> Stop {
        match Avx2::get() {
            Some(cpu) => fast_loops(cpu, t, s, out),
            None => Stop::Limit,
        }
    }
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
static REPEAT: [[u8; 16]; 17] = {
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

/// [`fast`] for static blocks. Most of their literals have codes of 8 bits, so all of them up to the next other symbol are
/// decoded at once.
#[inline(always)]
fn static_loop(cpu: impl Cpu, s: &mut Input, out: &mut Output) -> Stop {
    let data = s.data;
    let Output { data: out, at: out_at, max } = out;
    let (Some(last), Some(limit)) = (data.len().checked_sub(16), out.len().checked_sub(ROUND)) else {
        return Stop::Limit;
    };
    let limit = limit.min(*max);
    let (mut at, mut pos) = (*out_at, s.pos);

    let stop = loop {
        let byte = (pos >> 3) as usize;
        if byte > last || at > limit {
            break Stop::Limit;
        }
        let next: &[u8; 16] = data[byte..].first_chunk().unwrap();
        let (now, later) = (load64(next, 0), load64(next, 4));
        let b = now >> (pos & 7);
        // The codes of these literals are 0x30 to 0xbf. So the first two bits aren't both 1, and if they are both 0, the
        // next two are both 1.
        let (second, third, fourth) = (b >> 1, b >> 2, b >> 3);
        let other = (b & second | !(b | second | third & fourth)) & 0x0101_0101_0101_0101;
        let bits = (other | 1 << 56).trailing_zeros(); // 8 for each literal
        let codes = b.reverse_bits().swap_bytes();
        let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
        put(window, 0, codes.wrapping_sub(0x3030_3030_3030_3030).to_le_bytes());

        // Now one other symbol, or a literal if there were 7 already. That needs up to 8 + 5 + 5 + 13 bits.
        let skip = (pos & 7) as u32 + bits;
        let b = select_unpredictable(skip & 32 != 0, later, now) >> (skip & 31);
        let e = STATIC_LITLEN[b as usize % 512];
        let used = e as u32 & 15;
        let c = b >> used;
        let o = STATIC_OFFSET[c as usize % 32];
        let done = (bits / 8) as usize;
        window[done] = (e >> 8) as u8;
        if e & STATIC_NO_OFFSET != 0 {
            pos += bits as u64;
            at += done;
            if e & STATIC_INVALID != 0 {
                break Stop::Rare;
            }
            pos += used as u64;
            if e & STATIC_END != 0 {
                break Stop::End;
            }
            at += 1;
            continue;
        }
        let len = (e >> 8) as usize + MIN_MATCH + (cpu.low_bits(b, used) >> static_code_bits(e)) as usize;
        let offset = ((o >> 16) + cpu.extra(c, o)) as usize;
        let to = at + done;
        let from = to.wrapping_sub(offset); // too large if the offset is
        let ok = o & LONG == 0 && from <= limit + 7;
        if unlikely(!ok || !cpu.copy(out, at, done, offset, len)) {
            at = to;
            pos += bits as u64;
            break Stop::Rare;
        }
        at = to + len;
        pos += (bits + used + (o & 63)) as u64;
    };
    *out_at = at;
    s.pos = pos;
    stop
}

#[inline(always)]
fn fast_loop(cpu: impl Cpu, t: &Tables, s: &mut Input, out: &mut Output) -> Stop {
    let data = s.data;
    let Output { data: out, at: out_at, max } = out;
    let mask = ((1 << t.litlen_bits) - 1) & ((1 << LITLEN_BITS) - 1);
    let look_up = |b: u64| t.litlen[b as usize & mask];
    let (mut at, mut next) = (*out_at, (s.pos >> 3) as usize);
    let (Some(last), Some(limit)) = (data.len().checked_sub(8), out.len().checked_sub(ROUND)) else {
        return Stop::Limit;
    };
    let limit = limit.min(*max);
    if next > last {
        return Stop::Limit;
    }
    // The low 6 bits of `left` say how many bits of `buf` are valid at least. `next` is the byte that the bits behind those
    // come from.
    let mut buf = load64(data, next) >> (s.pos & 7);
    let mut left = 56 - (s.pos & 7) as u32;
    next += 7;
    let mut e = look_up(buf);
    // What most entries have in common, or 0; and how many bits the first few of those use
    let (flat, flat_literals) = (t.flat, (t.flat >> 6 & 3) as usize);
    let flat_bits: [u32; 5] = core::array::from_fn(|i| i as u32 * flat & 63);

    let stop = 'rounds: loop {
        if next > last {
            break Stop::Limit;
        }
        // Now all 64 bits are valid, although `left` only counts whole bytes.
        buf |= load64(data, next) << (left & 63);
        next += (!left >> 3 & 7) as usize;
        left |= 56;

        if flat != 0 {
            // Most entries use the same number of bits, so four of them can be looked up at once.
            if at > limit {
                break Stop::Limit;
            }
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            let differs = |e: u32| (e ^ flat) & FLAT_MASK != 0;
            let some = [e, look_up(buf >> flat_bits[1]), look_up(buf >> flat_bits[2]), look_up(buf >> flat_bits[3])];
            for (i, e) in some.iter().enumerate() {
                put(window, i * flat_literals, ((e >> 16) as u16).to_le_bytes());
            }
            let n = if likely(!some.iter().fold(false, |any, &e| any | differs(e))) {
                4
            } else {
                some.iter().position(|&e| differs(e)).unwrap_or(0)
            };
            buf >>= flat_bits[n];
            left = left.wrapping_sub(flat_bits[n]);
            at += n * flat_literals;
            e = look_up(buf);
            if n == 4 {
                continue;
            }
            // The next one is different. That can take more than what is left in `buf`.
            if next > last {
                break Stop::Limit;
            }
            buf |= load64(data, next) << (left & 63);
            next += (!left >> 3 & 7) as usize;
            left |= 56;
        }

        // Two entries without a match use up to 24 bits. One and a match use up to 12 + 12 + 5 + 8 + 13, and the next index
        // needs 12 more.
        for _ in 0..2 {
            if at > limit {
                break 'rounds Stop::Limit;
            }
            // Look up what comes after a literal and what comes after a match before it is clear which one this is. If the
            // CPU has guessed wrong, these are at least there already.
            let c = buf >> (e & 63);
            let o = t.offset[c as u8 as usize];
            let after_literal = look_up(c);
            let d = c >> (o & 63);
            let after_match = look_up(d);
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
            let (literals, min) = if literals == 3 { (0, MIN_MATCH) } else { (literals, 0) };
            let len = (e >> 24) as usize + min + cpu.extra(buf, e) as usize;
            let offset = ((o >> 16) + cpu.extra(c, o)) as usize;
            let to = at + literals;
            let from = to.wrapping_sub(offset); // too large if the offset is
            let ok = (e | o) & LONG == 0 && from <= limit + 7;
            if unlikely(!ok || !cpu.copy(out, at, literals, offset, len)) {
                break 'rounds Stop::Rare;
            }
            left = left.wrapping_sub(e).wrapping_sub(o);
            at = to + len;
            buf = d;
            e = after_match;
            continue 'rounds;
        }
    };
    *out_at = at;
    s.pos = 8 * next as u64 - (left & 63) as u64;
    stop
}
