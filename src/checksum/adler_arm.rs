//! Adler-32 on 64-bit ARM, with the dot product instructions or with NEON alone
//!
//! Of n bytes x_0, x_1, ..., a gets the sum, and b gets n times the old a and the sum of (n - i) x_i. That's what the
//! bytes weigh within their block, and the number of bytes after the block. Multiplications add up the first part. For
//! the second one, the sum of all bytes so far goes into another sum before each block, as often as it has to count.
use super::plain::MOD;
use crate::common::{load32, load64, no_unrolling};
use crate::mem::{Fixed128, load128, short_loop};
use core::arch::aarch64::*;

/// The weights 16 down to 1
static WEIGHTS: Fixed128 = Fixed128([0x090a_0b0c_0d0e_0f10, 0x0102_0304_0506_0708]);

#[target_feature(enable = "neon")]
#[inline]
fn weights() -> uint8x16_t {
    vreinterpretq_u8_u64(WEIGHTS.load())
}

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
    // From the last 16 bytes of a block to the first ones
    let mut w = [weights(); 8];
    for k in 1..8 {
        w[k] = vaddq_u8(w[k - 1], vdupq_n_u8(16));
    }
    // With 1024 blocks, the sums stay below 2^32 in each lane: 32 · 255 · 1023 · 1024 / 2 < 2^32.
    for chunk in blocks.chunks(1024) {
        let (mut s, mut before, mut p) = (zero, zero, [zero; 8]);
        for g in chunk {
            before = vaddq_u32(before, s);
            // No product waits for those of the same block, and only one addition waits for the block before.
            let mut t = zero;
            for ((p, c), w) in p.iter_mut().zip(g.as_chunks::<16>().0).zip(w.iter().rev()) {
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
/// those after them. `dot(p, x, w)` adds the products of the bytes of x and w to the four sums p, and `sum(s, x)` adds the
/// bytes to s. `SHORT` says that the loop has only a few instructions with them.
#[target_feature(enable = "neon")]
#[inline]
fn start<const SHORT: bool>(
    adler: u32,
    first: &[u8; 16],
    odd: &[u8],
    dot: impl Fn(uint32x4_t, uint8x16_t, uint8x16_t) -> uint32x4_t,
    sum: impl Fn(uint32x4_t, uint8x16_t) -> uint32x4_t,
) -> (u32, u32) {
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let Some((_, more)) = odd.split_first() else { return (a, b) };
    let w = weights();
    let n = vqsubq_u8(w, vdupq_n_u8(odd.len().wrapping_neg() as u8 % 16));
    let (zero, x) = (vdupq_n_u32(0), load128(first));
    let (mut p, mut s, mut before) = (dot(zero, x, n), sum(zero, vandq_u8(x, vtstq_u8(n, n))), zero);
    let chunks = more.as_rchunks::<16>().1;
    // With `SHORT`, the check comes first, so that there is nothing left to do between `short_loop` and the loop.
    if !SHORT || !chunks.is_empty() {
        if SHORT {
            short_loop(chunks);
        }
        for c in chunks {
            let x = load128(c);
            before = vaddq_u32(before, s);
            p = dot(p, x, w);
            s = sum(s, x);
        }
    }
    b += odd.len() as u32 * a + vaddvq_u32(vaddq_u32(p, vshlq_n_u32::<4>(before)));
    a += vaddvq_u32(s);
    (a, b)
}

simd_fn! { Neon = "neon";
/// Continues an Adler-32 with fewer than 16 bytes. They go at the end of a vector, where they have the right weights.
pub(super) fn adler_short(adler: u32, data: &[u8]) -> u32 {
    let n = data.len();
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    if n < 4 {
        for &x in data {
            a += x as u32;
            b += a;
            no_unrolling();
        }
    } else {
        let bits = 8 * n as u32;
        let (first, last) = if n >= 8 {
            // Two shifts, because one by 64 for n = 8 is none.
            (load64(data, 0).wrapping_shl(!bits) << 1, load64(data, n - 8))
        } else {
            (0, (load32(data, 0) as u64).wrapping_shl(bits.wrapping_neg()) | (load32(data, n - 4) as u64) << 32)
        };
        let x = vreinterpretq_u8_u64(vcombine_u64(vcreate_u64(first), vcreate_u64(last)));
        let w = weights();
        b += n as u32 * a + vaddlvq_u16(vmlal_high_u8(vmull_u8(vget_low_u8(x), vget_low_u8(w)), x, w));
        a += vaddlvq_u8(x) as u32;
    }
    join(a, b)
} }

simd_fn! { Dotprod = "neon,dotprod";
/// Continues an Adler-32 of 16 bytes or more with the dot product.
pub(super) fn adler_dotprod(adler: u32, data: &[u8]) -> u32 {
    let Some(first) = data.first_chunk() else { return adler };
    // With fewer than two blocks, the call takes longer than it saves.
    let (odd, blocks) = data.split_at(if data.len() < 256 { data.len() } else { data.len() % 128 });
    let blocks = blocks.as_chunks().0;
    let (a, b) = start::<true>(adler, first, odd, |p, x, w| vdotq_u32(p, x, w), |s, x| vdotq_u32(s, x, vdupq_n_u8(1)));
    if blocks.is_empty() { join(a, b) } else { long(a, b, blocks) }
} }

simd_fn! { Neon = "neon";
/// Continues an Adler-32 of 16 bytes or more with NEON alone, which all 64-bit ARM CPUs have.
pub(super) fn adler_neon(adler: u32, data: &[u8]) -> u32 {
    let Some(first) = data.first_chunk() else { return adler };
    let zero = vdupq_n_u32(0);
    let (odd, blocks) = data.as_rchunks::<64>();
    let (mut a, mut b) = start::<false>(
        adler,
        first,
        odd,
        |p, x, w| vpadalq_u16(p, vmlal_high_u8(vmull_u8(vget_low_u8(x), vget_low_u8(w)), x, w)),
        |s, x| vpadalq_u16(s, vpaddlq_u8(x)),
    );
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
        let mut p = zero;
        // The last eight places have the weights 8 to 1, and those before them eight more each time.
        let mut w = vmovl_high_u8(weights());
        let eight = vdupq_laneq_u16::<0>(w);
        for x in places.into_iter().rev() {
            p = vmlal_high_u16(vmlal_u16(p, vget_low_u16(x), vget_low_u16(w)), x, w);
            w = vaddq_u16(w, eight);
        }
        (a, b) = add::<64>(a, b, chunk.len(), s, before, p);
    }
    join(a, b)
} }
