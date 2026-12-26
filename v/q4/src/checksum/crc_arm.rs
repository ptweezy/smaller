//! CRC-32 on 64-bit ARM, with the CRC32 instructions and by folding with PMULL
//!
//! On ARM's own cores, a chain of CRC32X takes eight bytes per cycle, and folding as many, in other units. So one loop
//! does both at once: every other block of 64 bytes goes through the CRC32 instructions, the ones between are folded.
//! The CRC of a block is the state before the next one, whose first four bytes take it. That makes 13 bytes per cycle
//! on a Neoverse N2 or V3. Since each block starts from zero, it doesn't matter either that some cores, like those of
//! Apple and Qualcomm, take three cycles for a CRC32X.
//!
//! But Apple's also start four PMULLs per cycle. With Apple's systems, the loop has sixteen sums instead, and only folds.
use super::keys;
use super::plain;
use crate::mem::load128;
use core::arch::aarch64::*;

/// Continues a CRC with the CRC32 instructions, two words at a time. The first bytes, up to a multiple of eight, go at
/// the top of a word, with the state on its first four bytes; what is left of the state if they are fewer goes on after
/// them.
#[target_feature(enable = "crc")]
#[inline(never)]
fn words(crc: u32, data: &[u8]) -> u32 {
    let mut s = !crc;
    let (head, words) = data.as_rchunks::<8>();
    if !head.is_empty() {
        let bits = 8 * head.len() as u32;
        let first = match data.first_chunk::<8>() {
            Some(w) => u64::from_le_bytes(*w),
            None => {
                core::hint::cold_path();
                plain::small(head)
            }
        };
        s = __crc32d(0, (first ^ s as u64).wrapping_shl(bits.wrapping_neg())) ^ (s as u64 >> bits) as u32;
    }
    let (single, pairs) = words.as_rchunks::<2>();
    if let [w] = single {
        s = __crc32d(s, u64::from_le_bytes(*w));
    }
    for [v, w] in pairs {
        s = __crc32d(__crc32d(s, u64::from_le_bytes(*v)), u64::from_le_bytes(*w));
    }
    !s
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

#[cfg(not(target_vendor = "apple"))]
use both::{MIN, long};
#[cfg(target_vendor = "apple")]
use sums::{MIN, long};

/// Both units at once
#[cfg(not(target_vendor = "apple"))]
mod both {
    use super::*;

    /// The shortest input for both: with fewer bytes, the CRC32 instructions alone are as fast on a Neoverse N2.
    pub(super) const MIN: usize = 256;

    /// They move a chunk by 32 bytes, and by two blocks of 64 bytes.
    static K: [[u64; 2]; 2] = [keys::fold64(256), keys::fold64(1024)];

    /// The product with this is the lower half of the last sum, for sums whose CRC is a given state: the CRC32
    /// instructions multiply by x^33, and the upper half after it is worth another x^64.
    const BACK: u32 = keys::xpow(-33 - 64);

    /// Continues a CRC, for inputs of `MIN` bytes or more.
    #[target_feature(enable = "neon,aes,crc")]
    #[inline(never)]
    pub(super) fn long(crc: u32, data: &[u8]) -> u32 {
        // As a float, a state goes over with one FMOV instead of two instructions.
        let low = |s: u32| vreinterpretq_u64_f64(vcombine_f64(vcreate_f64(s as u64), vcreate_f64(0)));
        let (head, blocks) = data.as_rchunks::<64>();
        let (odd, pairs) = blocks.as_rchunks::<2>();
        let s = !if head.is_empty() { crc } else { words(crc, head) };
        let mut x = if let [b] = odd {
            let [p, q, r, t] = core::array::from_fn(|k| load(&b.as_chunks::<16>().0[k]));
            [veorq_u64(p, low(s)), q, r, t]
        } else {
            let zero = vdupq_n_u64(0);
            [zero, zero, zero, vreinterpretq_u64_p128(vmull_p64(s as u64, BACK as u64))]
        };
        for [a, b] in pairs {
            let mut s = 0;
            for w in a.as_chunks::<8>().0 {
                s = __crc32d(s, u64::from_le_bytes(*w));
            }
            for (x, c) in x.iter_mut().zip(b.as_chunks::<16>().0) {
                *x = xor(load(c), fold(*x, &K[1]));
            }
            x[0] = veorq_u64(x[0], low(s));
        }
        let [p, q, r, t] = x;
        let mut s = 0;
        for x in [xor(r, fold(p, &K[0])), xor(t, fold(q, &K[0]))] {
            s = __crc32d(__crc32d(s, vgetq_lane_u64::<0>(x)), vgetq_lane_u64::<1>(x));
        }
        !s
    }
}

/// Folding alone
#[cfg(target_vendor = "apple")]
mod sums {
    use super::*;

    /// The shortest input for folding: eight chunks
    pub(super) const MIN: usize = 128;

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

    /// The shortest input for sixteen sums: with fewer bytes, the eight that they are folded to in the end take longer
    /// than they save.
    const PAIRS_MIN: usize = 1024;

    /// Continues a CRC, for inputs of `MIN` bytes or more: eight chunks at a time, or sixteen. The chunks after the last
    /// whole group of eight move all eight once more, by the same distance, and everything moves onto the last chunk in
    /// the end, which goes through the CRC32 instructions.
    ///
    /// The loops load all their chunks first. The CPU runs a PMULL and an EOR as one instruction if the EOR writes the
    /// same register, and with a chunk at a time, the compiler takes the chunk's register for one in four of them.
    #[target_feature(enable = "neon,aes,crc")]
    pub(super) fn long(crc: u32, data: &[u8]) -> u32 {
        let (head, chunks) = data.as_rchunks::<16>();
        let s = !words(crc, head);
        let (groups, tail) = chunks.as_chunks::<8>();
        let Some((g, groups)) = groups.split_first() else { return words(!s, chunks.as_flattened()) };
        let mut a = g.map(|c| load(&c));
        a[0] = veorq_u64(a[0], vsetq_lane_u64::<0>(s as u64, vdupq_n_u64(0)));
        // From `PAIRS_MIN` bytes on, sixteen sums take the groups in pairs, since eight would wait for their
        // multiplications. The second eight start with the group after the first.
        let mut groups = groups;
        if data.len() >= PAIRS_MIN
            && let Some((g, more)) = groups.split_first()
        {
            let mut b = g.map(|c| load(&c));
            let (pairs, single) = more.as_chunks::<2>();
            for [g, h] in pairs {
                let (g, h) = (g.map(|c| load(&c)), h.map(|c| load(&c)));
                for (a, c) in a.iter_mut().zip(g) {
                    *a = xor(c, fold(*a, &K[9]));
                }
                for (b, c) in b.iter_mut().zip(h) {
                    *b = xor(c, fold(*b, &K[9]));
                }
            }
            for (a, b) in a.iter_mut().zip(b) {
                *a = xor(b, fold(*a, &K[8]));
            }
            groups = single;
        }
        for g in groups {
            for (a, c) in a.iter_mut().zip(g.map(|c| load(&c))) {
                *a = xor(c, fold(*a, &K[8]));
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
        let x = xor(a[7], veorq_u8(x, veorq_u8(veorq_u8(f(4), f(5)), f(6))));
        !__crc32d(__crc32d(0, vgetq_lane_u64::<0>(x)), vgetq_lane_u64::<1>(x))
    }
}

simd_fn! { Crc = "crc";
/// Continues a CRC. The functions for this take the CRC itself and not its complement, the state, so that each one can
/// end with a jump to the next.
pub(super) fn crc_crc32(crc: u32, data: &[u8]) -> u32 {
    words(crc, data)
} }

simd_fn! { Pmull = "neon,aes,crc";
/// Continues a CRC.
pub(super) fn crc_pmull(crc: u32, data: &[u8]) -> u32 {
    if data.len() < MIN { words(crc, data) } else { long(crc, data) }
} }
