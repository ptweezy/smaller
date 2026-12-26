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
use crate::mem::{Fixed128, load128};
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

/// A chunk in 64-bit lanes. The sums are kept in them, while their products are joined as bytes, because the compiler
/// joins two XORs of the same type into one EOR3, and Apple's cores are faster with a PMULL and an EOR of its result,
/// which they run as one instruction.
#[target_feature(enable = "neon")]
#[inline]
fn load(c: &[u8; 16]) -> uint64x2_t {
    vreinterpretq_u64_u8(load128(c))
}

/// Moves the chunk `x` by the distance of the keys `k`, onto `y`.
#[target_feature(enable = "neon,aes")]
#[inline]
fn onto(x: uint64x2_t, k: uint64x2_t, y: uint64x2_t) -> uint64x2_t {
    let lo = vmull_p64(vgetq_lane_u64::<0>(x), vgetq_lane_u64::<0>(k));
    let hi = vmull_high_p64(vreinterpretq_p64_u64(x), vreinterpretq_p64_u64(k));
    veorq_u64(y, vreinterpretq_u64_u8(veorq_u8(vreinterpretq_u8_p128(lo), vreinterpretq_u8_p128(hi))))
}

/// The four chunks of a block
type Four = [uint64x2_t; 4];
#[target_feature(enable = "neon")]
#[inline]
fn four(b: &[u8; 64]) -> Four {
    core::array::from_fn(|i| load(&b.as_chunks::<16>().0[i]))
}
#[target_feature(enable = "neon,aes")]
#[inline]
fn all_onto(x: Four, k: uint64x2_t, y: Four) -> Four {
    let ([x0, x1, x2, x3], [y0, y1, y2, y3]) = (x, y);
    [onto(x0, k, y0), onto(x1, k, y1), onto(x2, k, y2), onto(x3, k, y3)]
}

/// The keys for `d` bytes, 64 at most
#[target_feature(enable = "neon")]
#[inline]
fn keys_for(d: usize) -> uint64x2_t {
    let zero = vdupq_n_u32(0);
    let lo = vreinterpretq_u64_u32(vsetq_lane_u32::<0>(T.keys[d + 8], zero));
    let hi = vreinterpretq_u64_u32(vsetq_lane_u32::<0>(T.keys[d], zero));
    vzip1q_u64(lo, hi)
}
/// A state on the first four bytes of a chunk. As a float, it goes over with one FMOV.
#[target_feature(enable = "neon")]
#[inline]
fn low(s: u32) -> uint64x2_t {
    vreinterpretq_u64_f64(vcombine_f64(vcreate_f64(s as u64), vcreate_f64(0)))
}

/// All constants in one place, so that the code needs one address
#[repr(C)]
struct Tables {
    /// The keys for the distances that are always the same: 64, 48, 32 and 16 bytes, and 16 and 32 back
    fixed: [Fixed128; 7],
    /// From the byte `64 - r` on, the first `r` are ones, and the others zeros.
    masks: [u8; 128],
    /// `keys[d + 8]` and `keys[d]` move the low and the high half of a chunk by `d` bytes.
    keys: [u32; 73],
}
static T: Tables = Tables {
    fixed: [
        Fixed128(keys::fold64(512)),
        Fixed128(keys::fold64(384)),
        Fixed128(keys::fold64(256)),
        Fixed128(keys::fold64(128)),
        Fixed128(keys::fold64(-128)),
        Fixed128(keys::fold64(-256)),
        Fixed128(keys::fold64(512 * (ROUND.0 + ROUND.1) as i64)),
    ],
    masks: {
        let mut t = [0; 128];
        let mut i = 0;
        while i < 64 {
            t[i] = 0xff;
            i += 1;
        }
        t
    },
    keys: {
        let mut t = [0; 73];
        let mut d = 0;
        while d < 73 {
            t[d] = keys::xpow(8 * d as i64 - 33);
            d += 1;
        }
        t
    },
};
/// Up to 16 bytes: those before the last eight at the top of a word, with the state on the first four bytes
#[target_feature(enable = "crc")]
#[inline]
fn tiny(crc: u32, data: &[u8]) -> u32 {
    let n = data.len();
    let s = !crc;
    let bits = 8 * n as u32;
    let left = bits.wrapping_neg();
    if n > 8 {
        let (Some(a), Some(b)) = (data.first_chunk(), data.last_chunk()) else { return 0 };
        let c = __crc32d(0, (u64::from_le_bytes(*a) ^ s as u64).wrapping_shl(left));
        !__crc32d(c ^ ((s >> 1) as u64).wrapping_shr(bits.wrapping_sub(1)) as u32, u64::from_le_bytes(*b))
    } else if n >= 4 {
        let (Some(a), Some(b)) = (data.first_chunk(), data.last_chunk()) else { return 0 };
        let w = (u32::from_le_bytes(*a) as u64).wrapping_shl(left) | (u32::from_le_bytes(*b) as u64) << 32;
        !__crc32d(0, w ^ (s as u64).wrapping_shl(left))
    } else {
        let mut s = s;
        if let Some(a) = data.first_chunk() {
            s = __crc32h(s, u16::from_le_bytes(*a));
        }
        if n & 1 != 0 {
            s = __crc32b(s, data[n - 1]);
        }
        !s
    }
}

simd_fn! { Crc = "crc";
/// Continues a CRC.
pub(super) fn crc_crc32(crc: u32, data: &[u8]) -> u32 {
    words(crc, data)
} }

/// The CRC of a chunk
#[target_feature(enable = "neon,crc")]
#[inline]
fn end(x: uint64x2_t) -> u32 {
    !__crc32d(__crc32d(0, vgetq_lane_u64::<0>(x)), vgetq_lane_u64::<1>(x))
}

/// A round of the loop for long inputs: so many blocks go through the CRC32 instructions, and so many are folded.
#[cfg(target_vendor = "apple")]
const ROUND: (usize, usize) = (0, 4);
#[cfg(not(target_vendor = "apple"))]
const ROUND: (usize, usize) = (1, 2);
/// The shortest input for it
const BULK_MIN: usize = if cfg!(target_vendor = "apple") { 768 } else { 512 };

simd_fn! { Pmull = "neon,aes,crc";
/// Continues a CRC.
pub(super) fn crc_pmull(crc: u32, data: &[u8]) -> u32 {
    let n = data.len();
    if n <= 16 {
        return tiny(crc, data);
    }
    let Some(last) = data.last_chunk::<16>() else { return 0 };
    let state = low(!crc);
    if n <= 64 {
        let r = n - 16;
        let masks = T.masks[64 - r..].first_chunk::<48>().unwrap().as_chunks::<16>().0;
        let at = |i: usize| {
            let c = data.get(i.min(r)..).and_then(|d| d.first_chunk()).unwrap_or(last);
            vreinterpretq_u64_u8(vandq_u8(load128(c), load128(&masks[i / 16])))
        };
        let y = onto(at(32), T.fixed[5].load(), onto(at(16), T.fixed[4].load(), veorq_u64(at(0), state)));
        return end(onto(y, keys_for(r), load(last)));
    }
    let t = (n - 1) % 64 + 1;
    let (Some(a), Some(m)) = (data.first_chunk::<64>(), T.masks[64 - t..].first_chunk::<64>()) else { return 0 };
    let Some((b, blocks)) = data[t..].as_chunks::<64>().0.split_first() else { return 0 };
    let mut a: Four = core::array::from_fn(|i| {
        vreinterpretq_u64_u8(vandq_u8(load128(&a.as_chunks::<16>().0[i]), load128(&m.as_chunks::<16>().0[i])))
    });
    a[0] = veorq_u64(a[0], state);
    let mut x = all_onto(a, keys_for(t), four(b));
    // The long loop wants whole rounds, and before them the blocks that its other sums start with.
    let few = if n < BULK_MIN { blocks.len() } else { (blocks.len() + ROUND.0 + 1) % (ROUND.0 + ROUND.1) };
    let Some((few, rest)) = blocks.split_at_checked(few) else { return 0 };
    let k = T.fixed[0].known();
    for b in few {
        x = all_onto(x, k, four(b));
    }
    #[cfg(target_vendor = "apple")]
    if let Some(([p, q, r], blocks)) = rest.split_first_chunk() {
        let (mut y, mut z, mut w) = (four(p), four(q), four(r));
        let k = T.fixed[6].known();
        for [p, q, r, t] in blocks.as_chunks().0 {
            x = all_onto(x, k, four(p));
            y = all_onto(y, k, four(q));
            z = all_onto(z, k, four(r));
            w = all_onto(w, k, four(t));
        }
        let k = T.fixed[0].load();
        x = all_onto(all_onto(all_onto(x, k, y), k, z), k, w);
    }
    #[cfg(not(target_vendor = "apple"))]
    if let Some(([p], blocks)) = rest.split_first_chunk() {
        let (mut y,) = (four(p),);
        let k = T.fixed[6].known();
        for [a, p, q] in blocks.as_chunks().0 {
            let mut s = 0;
            for w in a.as_chunks::<8>().0 {
                s = __crc32d(s, u64::from_le_bytes(*w));
            }
            x = all_onto(x, k, four(p));
            y = all_onto(y, k, four(q));
            x[0] = veorq_u64(x[0], low(s));
        }
        let k = T.fixed[0].load();
        x = all_onto(x, k, y);
    }
    let x = onto(x[0], T.fixed[1].load(), onto(x[1], T.fixed[2].load(), onto(x[2], T.fixed[3].load(), x[3])));
    end(x)
} }
