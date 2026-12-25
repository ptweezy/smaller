//! CRC-32 on 64-bit ARM: the CRC32 instructions for short inputs, folding with PMULL for longer ones
//!
//! The bytes before the first point from which a multiple of 16 is left go through the CRC32 instructions, and so
//! does the last chunk after everything has been folded onto it. In between, eight chunks are folded at a time. The
//! chunks after the last whole group of eight move all eight once more, by the same distance.
use super::keys;
use super::plain;
use crate::mem::load128;
use core::arch::aarch64::*;

/// `K[m]` moves a chunk by `16 m` bytes, `K[9]` by 256.
static K: [[u64; 2]; 10] = {
    let mut t = [[0; 2]; 10];
    let mut m = 0;
    while m < 9 {
        t[m] = keys::fold64(128 * m as i64);
        m += 1;
    }
    t[9] = keys::fold64(8 * 256);
    t
};

/// The shortest input for sixteen sums: with fewer bytes, the eight that they are folded to in the end take longer than
/// they save.
const PAIRS_MIN: usize = 1024;

/// Continues the CRC state `s` with the CRC32 instructions, eight bytes at a time. The first 1 to 8 bytes go at the
/// top of a word, with the state on their first four bytes; what is left of the state if they are fewer goes on after
/// them.
#[target_feature(enable = "crc")]
#[inline]
fn words(s: u32, data: &[u8]) -> u32 {
    let Some(r) = data.len().checked_sub(1).map(|n| n % 8 + 1) else { return s };
    let first = match data.first_chunk::<8>() {
        Some(&w) => u64::from_le_bytes(w),
        None => plain::small(data),
    } << (64 - 8 * r);
    let mut s = __crc32d(0, first ^ (s as u64) << (64 - 8 * r)) ^ ((s as u64) >> (8 * r.min(4))) as u32;
    for w in data[r..].as_chunks::<8>().0 {
        s = __crc32d(s, u64::from_le_bytes(*w));
    }
    s
}

/// A chunk in 64-bit lanes. The sums of chunks are kept in them, while `fold` gives bytes, because the compiler joins
/// two XORs of the same type into one EOR3, and Apple's cores are faster with a PMULL and an EOR of its result, which
/// they run as one instruction.
#[target_feature(enable = "neon")]
#[inline]
fn load(c: &[u8; 16]) -> uint64x2_t {
    vreinterpretq_u64_u8(load128(c))
}

/// a ^ b
#[target_feature(enable = "neon")]
#[inline]
fn xor(a: uint64x2_t, b: uint8x16_t) -> uint64x2_t {
    veorq_u64(a, vreinterpretq_u64_u8(b))
}

/// Moves the chunk `x` by the distance of the keys `k`.
#[target_feature(enable = "neon,aes")]
#[inline]
fn fold(x: uint64x2_t, k: &[u64; 2]) -> uint8x16_t {
    let k = vreinterpretq_u64_u8(load128(k));
    let lo = vmull_p64(vgetq_lane_u64::<0>(x), vgetq_lane_u64::<0>(k));
    let hi = vmull_high_p64(vreinterpretq_p64_u64(x), vreinterpretq_p64_u64(k));
    veorq_u8(vreinterpretq_u8_p128(lo), vreinterpretq_u8_p128(hi))
}

/// The shortest input for folding
const FOLD_MIN: usize = 32;

/// The state `s` on the first four bytes of a chunk
#[target_feature(enable = "neon")]
#[inline]
fn with_state(c: &[u8; 16], s: u32) -> uint64x2_t {
    veorq_u64(load(c), vsetq_lane_u64::<0>(s as u64, vdupq_n_u64(0)))
}

/// The CRC state from a last chunk with everything before it folded in
#[target_feature(enable = "neon,crc")]
#[inline]
fn reduce(x: uint64x2_t) -> u32 {
    __crc32d(__crc32d(0, vgetq_lane_u64::<0>(x)), vgetq_lane_u64::<1>(x))
}

/// Continues the CRC state `s`, for inputs of `FOLD_MIN` bytes or more. It is a function of its own, so that shorter
/// ones don't wait for it to save the registers that it uses.
#[target_feature(enable = "neon,aes,crc")]
#[inline(never)]
fn crc_fold(s: u32, data: &[u8]) -> u32 {
    let (head, rest) = data.split_at(data.len() % 16);
    let s = words(s, head);
    let (chunks, _) = rest.as_chunks::<16>();
    let (groups, tail) = chunks.as_chunks::<8>();
    let Some((g, groups)) = groups.split_first() else {
        // Fewer than eight chunks, two at least: all move onto the last one at once, each by its own distance.
        let Some(((first, chunks), last)) = chunks.split_last().and_then(|(l, c)| Some((c.split_first()?, l))) else {
            return plain::crc(s, rest);
        };
        let n = chunks.len() + 1;
        let mut x = xor(load(last), fold(with_state(first, s), &K[n]));
        for (i, c) in chunks.iter().enumerate() {
            x = xor(x, fold(load(c), &K[n - 1 - i]));
        }
        return reduce(x);
    };
    let mut a = g.map(|c| load(&c));
    a[0] = with_state(&g[0], s);
    // From `PAIRS_MIN` bytes on, sixteen sums take the groups in pairs, since eight would wait for their
    // multiplications. The second eight start with the group after the first.
    let mut groups = groups;
    if rest.len() >= PAIRS_MIN
        && let Some((g, more)) = groups.split_first()
    {
        let mut b = g.map(|c| load(&c));
        let (pairs, single) = more.as_chunks::<2>();
        for [g, h] in pairs {
            for (a, c) in a.iter_mut().zip(g) {
                *a = xor(load(c), fold(*a, &K[9]));
            }
            for (b, c) in b.iter_mut().zip(h) {
                *b = xor(load(c), fold(*b, &K[9]));
            }
        }
        for (a, b) in a.iter_mut().zip(b) {
            *a = xor(b, fold(*a, &K[8]));
        }
        groups = single;
    }
    for g in groups {
        for (a, c) in a.iter_mut().zip(g) {
            *a = xor(load(c), fold(*a, &K[8]));
        }
    }
    // The r chunks after the last group are the last r of the last eight chunks. The eight sums move over them, and
    // take them.
    let r = tail.len();
    if let Some(last) = chunks.last_chunk::<8>()
        && r != 0
    {
        let keep = vcreate_u8(!(u64::MAX >> (8 * r)));
        let k = &K[r];
        let m = [
            vdupq_lane_u8::<0>(keep),
            vdupq_lane_u8::<1>(keep),
            vdupq_lane_u8::<2>(keep),
            vdupq_lane_u8::<3>(keep),
            vdupq_lane_u8::<4>(keep),
            vdupq_lane_u8::<5>(keep),
            vdupq_lane_u8::<6>(keep),
            vdupq_lane_u8::<7>(keep),
        ];
        for ((a, c), m) in a.iter_mut().zip(last).zip(m) {
            *a = xor(vreinterpretq_u64_u8(vandq_u8(load128(c), m)), fold(*a, k));
        }
    }
    // All onto the last chunk, the XORs in a tree
    let f = |i: usize| fold(a[i], &K[7 - i]);
    let x = veorq_u8(veorq_u8(f(0), f(1)), veorq_u8(f(2), f(3)));
    reduce(xor(a[7], veorq_u8(x, veorq_u8(veorq_u8(f(4), f(5)), f(6)))))
}

simd_fn! { Crc = "crc";
/// Continues the CRC state `s`.
pub(super) fn crc_crc32(s: u32, data: &[u8]) -> u32 {
    words(s, data)
} }

simd_fn! { Pmull = "neon,aes,crc";
/// Continues the CRC state `s`.
pub(super) fn crc_pmull(s: u32, data: &[u8]) -> u32 {
    if data.len() < FOLD_MIN { words(s, data) } else { crc_fold(s, data) }
} }
