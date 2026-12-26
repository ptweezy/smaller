//! CRC-32 on 64-bit ARM, with the CRC32 instructions and by folding with PMULL
use super::keys;
use crate::mem::{Fixed128, load128};
use core::arch::aarch64::*;

#[repr(C)]
struct Tables {
    /// Keys that move a chunk by 48, 32 and 16 bytes
    chunks: [Fixed128; 3],
    /// Those of the loop for long inputs
    round: Fixed128,
}
static T: Tables = {
    const fn by(bytes: i64) -> Fixed128 {
        Fixed128(keys::fold64(8 * bytes))
    }
    Tables { chunks: [by(48), by(32), by(16)], round: by(128) }
};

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
type Four = [uint64x2_t; 4];
/// The four chunks of a block
#[target_feature(enable = "neon")]
#[inline]
fn four(b: &[u8; 64]) -> Four {
    let c = b.as_chunks::<16>().0;
    [load(&c[0]), load(&c[1]), load(&c[2]), load(&c[3])]
}
#[target_feature(enable = "neon,aes")]
#[inline]
fn all_onto(x: Four, k: uint64x2_t, y: Four) -> Four {
    let ([x0, x1, x2, x3], [y0, y1, y2, y3]) = (x, y);
    [onto(x0, k, y0), onto(x1, k, y1), onto(x2, k, y2), onto(x3, k, y3)]
}
/// A state in the first four bytes of a chunk. As a float, it goes over with one instruction.
#[target_feature(enable = "neon")]
#[inline]
fn low(s: u32) -> uint64x2_t {
    vreinterpretq_u64_f64(vcombine_f64(vcreate_f64(s as u64), vcreate_f64(0)))
}
#[target_feature(enable = "neon")]
#[inline]
fn from_memory(s: u32) -> uint64x2_t {
    vreinterpretq_u64_u32(vsetq_lane_u32::<0>(s, vdupq_n_u32(0)))
}
/// The CRC of the last chunk
#[target_feature(enable = "neon,crc")]
#[inline]
fn end(x: uint64x2_t) -> u32 {
    !__crc32d(__crc32d(0, vgetq_lane_u64::<0>(x)), vgetq_lane_u64::<1>(x))
}

/// Continues a CRC with up to 16 bytes, with the CRC32 instructions alone.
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
        return !__crc32d(c ^ ((s >> 1) as u64).wrapping_shr(bits.wrapping_sub(1)) as u32, u64::from_le_bytes(*b));
    }
    if let (Some(a), Some(b)) = (data.first_chunk(), data.last_chunk()) {
        let w = (u32::from_le_bytes(*a) as u64).wrapping_shl(left) | (u32::from_le_bytes(*b) as u64) << 32;
        return !__crc32d(0, w ^ (s as u64).wrapping_shl(left));
    }
    let mut s = s;
    if let Some(w) = data.first_chunk() {
        s = __crc32h(s, u16::from_le_bytes(*w));
    }
    if n % 2 != 0
        && let Some(b) = data.last()
    {
        s = __crc32b(s, *b);
    }
    !s
}

/// Continues the CRC state `s` with eight bytes or more.
#[target_feature(enable = "crc")]
#[inline]
fn chain(s: u32, data: &[u8]) -> u32 {
    let mut s = s;
    let (head, words) = data.as_rchunks::<8>();
    if !head.is_empty()
        && let Some(first) = data.first_chunk()
    {
        let bits = 8 * head.len() as u32;
        let w = (u64::from_le_bytes(*first) ^ s as u64).wrapping_shl(bits.wrapping_neg());
        s = __crc32d(0, w) ^ (s as u64 >> bits) as u32;
    }
    let (single, pairs) = words.as_rchunks::<2>();
    if let [w] = single {
        s = __crc32d(s, u64::from_le_bytes(*w));
    }
    for [v, w] in pairs {
        s = __crc32d(__crc32d(s, u64::from_le_bytes(*v)), u64::from_le_bytes(*w));
    }
    s
}

simd_fn! { Crc = "crc";
/// Continues a CRC with the CRC32 instructions alone.
pub(super) fn crc_crc32(crc: u32, data: &[u8]) -> u32 {
    if data.len() <= 16 { tiny(crc, data) } else { !chain(!crc, data) }
} }

/// The shortest input for both
pub(super) const MIN: usize = 225;

simd_fn! { Pmull = "neon,aes,crc";
/// Continues a CRC, for inputs of `MIN` bytes or more.
#[inline(never)]
pub(super) fn crc_pmull(crc: u32, data: &[u8]) -> u32 {
    let c = data.len().wrapping_sub(MIN) % 128 + 33;
    let Some((head, blocks)) = data.split_at_checked(c) else { return 0 };
    let Some((b, rounds)) = blocks.split_first_chunk() else { return 0 };
    let mut s = chain(!crc, head);
    let mut x = four(b);
    let k = T.round.known();
    x[0] = veorq_u64(x[0], low(s));
    for r in rounds.as_chunks::<128>().0 {
        let Some((a, b)) = r.split_last_chunk() else { return 0 };
        s = 0;
        for w in a.as_chunks::<8>().0 {
            s = __crc32d(s, u64::from_le_bytes(*w));
        }
        x = all_onto(x, k, four(b));
        x[0] = veorq_u64(x[0], from_memory(core::hint::black_box(s)));
    }
    end(onto(x[0], T.chunks[0].load(), onto(x[1], T.chunks[1].load(), onto(x[2], T.chunks[2].load(), x[3]))))
} }
