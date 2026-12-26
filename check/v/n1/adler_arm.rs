//! Adler-32 on 64-bit ARM, with the dot product instructions or with NEON alone
//!
//! Of n bytes x_0, x_1, ..., a gets the sum, and b gets n times the old a and the sum of (n - i) x_i. That's what the
//! bytes weigh within their block, and the number of bytes after the block. Multiplications add up the first part. For
//! the second one, the sum of all bytes so far goes into another sum before each block, as often as it has to count.
use super::plain::{self, MOD};
use crate::mem::load128;
use core::arch::aarch64::*;

/// The weights 128 down to 1
static WEIGHTS: [u8; 128] = {
    let mut t = [0; 128];
    let mut i = 0;
    while i < 128 {
        t[i] = 128 - i as u8;
        i += 1;
    }
    t
};

/// Goes on from a and b with some blocks of N bytes, 128 KB at most: `s` has the sum of the bytes, `before` those before
/// each block, and `p` the products with the weights.
#[target_feature(enable = "neon")]
#[inline]
fn add<const N: usize>(a: u32, b: u32, blocks: usize, s: uint32x4_t, before: uint32x4_t, p: uint32x4_t) -> (u32, u32) {
    // 2^16 is 15 modulo `MOD`. That makes a less than 2^17, from less than 2^26, and b less than 2^30, from less than 2^42.
    let less = |x: u64| (x >> 16) as u32 * 15 + x as u16 as u32;
    let b = b as u64 + N as u64 * (blocks as u64 * a as u64 + vaddlvq_u32(before)) + vaddlvq_u32(p);
    (less(a as u64 + vaddvq_u32(s) as u64), less(b))
}

/// The Adler-32 of a and b. As a function, it is there only once.
#[inline(never)]
fn join(a: u32, b: u32) -> u32 {
    b % MOD << 16 | a % MOD
}

/// Goes on from a and b with blocks of 128 bytes, to the end of the input. It is a function of its own, so that short
/// inputs don't wait for it to save the registers that it uses.
#[target_feature(enable = "neon,dotprod")]
#[inline(never)]
fn long(mut a: u32, mut b: u32, blocks: &[[u8; 128]]) -> u32 {
    let (zero, ones) = (vdupq_n_u32(0), vdupq_n_u8(1));
    let w: [uint8x16_t; 8] = core::array::from_fn(|k| load128(&WEIGHTS.as_chunks::<16>().0[k]));
    // With 1024 blocks, the sums stay below 2^32 in each lane: 32 · 255 · 1023 · 1024 / 2 < 2^32.
    for chunk in blocks.chunks(1024) {
        let (mut s, mut before, mut p) = (zero, zero, [zero; 8]);
        for g in chunk {
            before = vaddq_u32(before, s);
            // No product waits for those of the block before, and only one addition does.
            let mut t = zero;
            for ((p, c), w) in p.iter_mut().zip(g.as_chunks::<16>().0).zip(&w) {
                let x = load128(c);
                *p = vdotq_u32(*p, x, *w);
                t = vdotq_u32(t, x, ones);
            }
            s = vaddq_u32(s, t);
        }
        let p = p.iter().fold(zero, |t, p| vaddq_u32(t, *p));
        (a, b) = add::<128>(a, b, chunk.len(), s, before, p);
    }
    join(a, b)
}

/// Starts from `adler` with the odd bytes at the front of an input, fewer than 256. The first 1 to 16 of them come from
/// the `first` 16 bytes of the input, and the others follow 16 at a time. The weights of n bytes are n to 1, and 0 for
/// those after them. `dot(p, x, w)` adds the products of the bytes of x and w to the four sums p.
#[target_feature(enable = "neon")]
#[inline]
fn start(
    adler: u32,
    first: &[u8; 16],
    odd: &[u8],
    dot: impl Fn(uint32x4_t, uint8x16_t, uint8x16_t) -> uint32x4_t,
) -> (u32, u32) {
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let Some((_, more)) = odd.split_first() else { return (a, b) };
    let (ones, w) = (vdupq_n_u8(1), load128(&WEIGHTS.as_chunks::<16>().0[7]));
    let n = vqsubq_u8(w, vdupq_n_u8(odd.len().wrapping_neg() as u8 % 16));
    let (zero, x) = (vdupq_n_u32(0), load128(first));
    let (mut p, mut s, mut before) = (dot(zero, x, n), dot(zero, x, vminq_u8(n, ones)), zero);
    for c in more.as_rchunks::<16>().1 {
        let x = load128(c);
        before = vaddq_u32(before, s);
        p = dot(p, x, w);
        s = dot(s, x, ones);
    }
    b += odd.len() as u32 * a + vaddvq_u32(vaddq_u32(p, vshlq_n_u32::<4>(before)));
    a += vaddvq_u32(s);
    (a, b)
}

simd_fn! { Dotprod = "neon,dotprod";
/// Continues an Adler-32 with the dot product.
pub(super) fn adler_dotprod(adler: u32, data: &[u8]) -> u32 {
    let Some(first) = data.first_chunk() else { return plain::adler(adler, data) };
    // With fewer than two blocks, the call takes longer than it saves.
    let (odd, blocks) = data.split_at(if data.len() < 256 { data.len() } else { data.len() % 128 });
    let blocks = blocks.as_chunks().0;
    let (a, b) = start(adler, first, odd, |p, x, w| vdotq_u32(p, x, w));
    if blocks.is_empty() { join(a, b) } else { long(a, b, blocks) }
} }

simd_fn! { Neon = "neon";
/// Continues an Adler-32 with NEON alone, which all 64-bit ARM CPUs have.
pub(super) fn adler_neon(adler: u32, data: &[u8]) -> u32 {
    let Some(first) = data.first_chunk() else { return plain::adler(adler, data) };
    let zero = vdupq_n_u32(0);
    let (odd, blocks) = data.as_rchunks::<64>();
    let (mut a, mut b) = start(adler, first, odd, |p, x, w| {
        vpadalq_u16(vpadalq_u16(p, vmull_u8(vget_low_u8(x), vget_low_u8(w))), vmull_high_u8(x, w))
    });
    // The bytes at each place of a block add up in 16-bit lanes, which stay below 2^16 with 256 blocks.
    for chunk in blocks.chunks(256) {
        let (mut s, mut before, mut places) = (zero, zero, [vdupq_n_u16(0); 8]);
        for g in chunk {
            before = vaddq_u32(before, s);
            let mut t = vdupq_n_u16(0);
            for ([lo, hi], c) in places.as_chunks_mut::<2>().0.iter_mut().zip(g.as_chunks::<16>().0) {
                let x = load128(c);
                *lo = vaddw_u8(*lo, vget_low_u8(x));
                *hi = vaddw_high_u8(*hi, x);
                t = vpadalq_u8(t, x);
            }
            s = vpadalq_u16(s, t);
        }
        // Within a block, it goes on in the same way: before each eight places, all bytes so far count eight times.
        let (mut t, mut p, mut lo, mut hi) = (zero, zero, zero, zero);
        for x in places {
            p = vaddq_u32(p, t);
            t = vpadalq_u16(t, x);
            lo = vaddw_u16(lo, vget_low_u16(x));
            hi = vaddw_high_u16(hi, x);
        }
        // The weights within the eight are 4 to 1, and 4 more in the first half.
        let w = vmovl_high_u16(vmovl_high_u8(load128(&WEIGHTS.as_chunks::<16>().0[7])));
        let p = vaddq_u32(vshlq_n_u32::<3>(p), vmlaq_u32(vshlq_n_u32::<2>(lo), vaddq_u32(lo, hi), w));
        (a, b) = add::<64>(a, b, chunk.len(), s, before, p);
    }
    join(a, b)
} }
