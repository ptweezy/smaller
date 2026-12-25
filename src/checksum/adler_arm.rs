//! Adler-32 on 64-bit ARM, 64 bytes at a time: with NEON alone, and with the dot product instructions
//!
//! The same sums as on x86 (see `adler_x86.rs`), in blocks of four vectors with the weights 64 down to 1. The last
//! block is the last 64 bytes, with those that the blocks before it have taken masked away, which leaves the right
//! weights for the others.
use super::WEIGHTS;
use super::plain::{self, MOD};
use crate::mem::load128;
use core::arch::aarch64::*;

/// The weights for the four vectors of a block
#[target_feature(enable = "neon")]
#[inline]
fn weights() -> [uint8x16_t; 4] {
    let w = WEIGHTS.as_chunks::<16>().0;
    [load128(&w[0]), load128(&w[1]), load128(&w[2]), load128(&w[3])]
}

/// The four vectors of a block
#[target_feature(enable = "neon")]
#[inline]
fn block(g: &[u8; 64]) -> [uint8x16_t; 4] {
    let x = g.as_chunks::<16>().0;
    [load128(&x[0]), load128(&x[1]), load128(&x[2]), load128(&x[3])]
}

/// The last `n <= 64` bytes from the last 64, the others masked away: those are the ones with weights up to `n`.
#[target_feature(enable = "neon")]
#[inline]
fn tail(end: &[u8; 64], n: usize, w: &[uint8x16_t; 4]) -> [uint8x16_t; 4] {
    let (x, n) = (block(end), vdupq_n_u8(n as u8));
    [0, 1, 2, 3].map(|k| vandq_u8(x[k], vcleq_u8(w[k], n)))
}

/// The sums of the bytes of a block in pairs of places: 16-bit lanes that each get eight bytes
#[target_feature(enable = "neon")]
#[inline]
fn byte_sums(x: &[uint8x16_t; 4]) -> uint16x8_t {
    vpadalq_u8(vpadalq_u8(vpadalq_u8(vpaddlq_u8(x[0]), x[1]), x[2]), x[3])
}

/// Continues an Adler-32 with blocks of 64 bytes: `start` makes the sums for the bytes at each place of a block,
/// `add` adds a block to them, and `finish` multiplies them by the weights and adds them up. The last block is the
/// last 64 bytes, of which only those after the other blocks count; there are 1 to 64 of them. `CHUNK` blocks at most
/// go into the sums at a time.
#[target_feature(enable = "neon")]
#[inline]
fn adler64<S: Copy, const CHUNK: usize>(
    adler: u32,
    data: &[u8],
    w: &[uint8x16_t; 4],
    start: impl Fn() -> S,
    add: impl Fn(&mut S, &[uint8x16_t; 4]),
    finish: impl Fn(S) -> u64,
) -> u32 {
    let Some(end) = data.last_chunk::<64>() else { return plain::adler(adler, data) };
    let (mut a, mut b) = ((adler & 0xffff) as u64, (adler >> 16) as u64);
    let n = (data.len() - 1) % 64 + 1;
    let (mut blocks, _) = data[..data.len() - n].as_chunks::<64>();
    let zero = vdupq_n_u32(0);
    loop {
        let (chunk, more) = blocks.split_at(blocks.len().min(CHUNK));
        // The byte sums so far and those before each block, and the sums for each place
        let (mut s1, mut s2, mut p) = (zero, zero, start());
        for g in chunk {
            let x = block(g);
            s2 = vaddq_u32(s2, s1);
            s1 = vpadalq_u16(s1, byte_sums(&x));
            add(&mut p, &x);
        }
        // The last chunk ends with the last t bytes at the top of a block, as on x86 (`adler256`).
        let t = if more.is_empty() { n } else { 0 };
        let x = tail(end, t, w);
        add(&mut p, &x);
        let s = vaddlvq_u32(s1);
        b += (64 * chunk.len() + t) as u64 * a + 64 * vaddlvq_u32(s2) + t as u64 * s + finish(p);
        a += s + vaddlvq_u16(byte_sums(&x)) as u64;
        (a, b) = (a % MOD as u64, b % MOD as u64);
        if more.is_empty() {
            return (b << 16 | a) as u32;
        }
        blocks = more;
    }
}

simd_fn! { Neon = "neon";
/// Continues an Adler-32 with NEON alone, which all 64-bit ARM CPUs have. The bytes at each place add up in 16-bit
/// lanes, which stay below 2^16 with 256 blocks and one more for the last bytes: 257 · 255 < 2^16.
pub(super) fn adler_neon(adler: u32, data: &[u8]) -> u32 {
    let w = weights();
    let start = || [vdupq_n_u16(0); 8];
    let add = |p: &mut [uint16x8_t; 8], x: &[uint8x16_t; 4]| {
        for k in 0..4 {
            p[2 * k] = vaddw_u8(p[2 * k], vget_low_u8(x[k]));
            p[2 * k + 1] = vaddw_high_u8(p[2 * k + 1], x[k]);
        }
    };
    let finish = |p: [uint16x8_t; 8]| {
        let mut d = vdupq_n_u32(0);
        for k in 0..4 {
            let (lo, hi) = (vmovl_u8(vget_low_u8(w[k])), vmovl_high_u8(w[k]));
            d = vmlal_u16(d, vget_low_u16(p[2 * k]), vget_low_u16(lo));
            d = vmlal_high_u16(d, p[2 * k], lo);
            d = vmlal_u16(d, vget_low_u16(p[2 * k + 1]), vget_low_u16(hi));
            d = vmlal_high_u16(d, p[2 * k + 1], hi);
        }
        vaddlvq_u32(d)
    };
    adler64::<_, 256>(adler, data, &w, start, add, finish)
} }

simd_fn! { Dotprod = "neon,dotprod";
/// Continues an Adler-32 with the dot product, whose sums of each lane stay below 2^32 for 1024 blocks.
pub(super) fn adler_dotprod(adler: u32, data: &[u8]) -> u32 {
    let w = weights();
    let start = || [vdupq_n_u32(0); 4];
    // Each vector of a block has its own sums, so that no sum waits for the one before.
    let add = |d: &mut [uint32x4_t; 4], x: &[uint8x16_t; 4]| {
        for k in 0..4 {
            d[k] = vdotq_u32(d[k], x[k], w[k]);
        }
    };
    let finish = |d: [uint32x4_t; 4]| vaddlvq_u32(vaddq_u32(vaddq_u32(d[0], d[1]), vaddq_u32(d[2], d[3])));
    adler64::<_, 1024>(adler, data, &w, start, add, finish)
} }
