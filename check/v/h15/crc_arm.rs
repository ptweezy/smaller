//! CRC-32 on 64-bit ARM, with the CRC32 instructions and by folding with PMULL
use super::keys;
use crate::mem::{Fixed128, load128};
use core::arch::aarch64::*;

/// Whether 17 to 64 bytes, and the first ones of a longer input, go through the CRC32 instructions: ARM's own cores take one CRC32X
/// after the other in one cycle each. Apple's take three, but start four PMULLs per cycle.
const CHAIN_SHORT: bool = !cfg!(target_vendor = "apple");
const CHAIN_HEAD: bool = !cfg!(target_vendor = "apple");
/// A round of the loop for long inputs: so many blocks go through the CRC32 instructions, and so many are folded.
const ROUND: (usize, usize) = if cfg!(target_vendor = "apple") { (1, 4) } else { (1, 1) };

#[repr(C)]
struct Tables {
    /// Keys that move a chunk by 64 j bytes, for j from 7 down to 1
    blocks: [Fixed128; 7],
    /// By 48, 32 and 16 bytes
    chunks: [Fixed128; 3],
    /// Back by 16 and 32 bytes
    back: [Fixed128; 2],
    /// Those of the loop for long inputs
    round: Fixed128,
    /// All bits of 64 bytes, and none of 64 more
    masks: [u8; 128],
    /// x^(8 d - 33) mod P. The entries `d + 8` and `d` are the keys that move a chunk by `d` bytes.
    keys: [u32; 73],
}
static T: Tables = {
    const fn by(bytes: i64) -> Fixed128 {
        Fixed128(keys::fold64(8 * bytes))
    }
    let mut masks = [0; 128];
    let mut keys = [0; 73];
    let mut i = 0;
    while i < 64 {
        masks[i] = 0xff;
        i += 1;
    }
    i = 0;
    while i < 73 {
        keys[i] = keys::xpow(8 * i as i64 - 33);
        i += 1;
    }
    Tables {
        blocks: [by(448), by(384), by(320), by(256), by(192), by(128), by(64)],
        chunks: [by(48), by(32), by(16)],
        back: [by(-16), by(-32)],
        round: by(64 * (ROUND.0 + ROUND.1) as i64),
        masks,
        keys,
    }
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
    let t = veorq_u8(vreinterpretq_u8_u64(y), vreinterpretq_u8_p128(lo));
    veorq_u64(vreinterpretq_u64_u8(t), vreinterpretq_u64_p128(hi))
}
/// The same with pairs of PMULL and EOR, which Apple's cores take for one operation
#[target_feature(enable = "neon,aes")]
#[inline]
fn pairs(x: uint64x2_t, k: uint64x2_t, y: uint64x2_t) -> uint64x2_t {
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
#[target_feature(enable = "neon,aes")]
#[inline]
fn by_two(x: Four, k: uint64x2_t, y: &[u8; 64]) -> Four {
    let c = y.as_chunks::<16>().0;
    let [x0, x1, x2, x3] = x;
    let a = [pairs(x0, k, load(&c[0])), pairs(x1, k, load(&c[1]))];
    let b = [pairs(x2, k, load(&c[2])), pairs(x3, k, load(&c[3]))];
    [a[0], a[1], b[0], b[1]]
}
/// The keys that move a chunk by `d` bytes
#[target_feature(enable = "neon")]
#[inline]
fn keys_for(d: usize) -> uint64x2_t {
    let k = T.keys[d..].first_chunk::<9>().unwrap();
    let one = |k: u32| vreinterpretq_u64_u32(vsetq_lane_u32::<0>(k, vdupq_n_u32(0)));
    vzip1q_u64(one(k[8]), one(k[0]))
}
/// A state in the first four bytes of a chunk. As a float, it goes over with one instruction.
#[target_feature(enable = "neon")]
#[inline]
fn low(s: u32) -> uint64x2_t {
    vreinterpretq_u64_f64(vcombine_f64(vcreate_f64(s as u64), vcreate_f64(0)))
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

/// Continues the CRC state `s` with the first `n` bytes of `data`, which has eight or more. The first one to eight of them go to the top
/// of a word, with the state on them, and what is left of the state if they are fewer than four goes on after them.
#[target_feature(enable = "crc")]
#[inline]
fn chain(s: u32, data: &[u8], n: usize) -> u32 {
    let r = n.wrapping_sub(1) % 8 + 1;
    let bits = 8 * r as u32;
    let Some(first) = data.first_chunk() else { return 0 };
    let Some(words) = data.get(r..n) else { return 0 };
    let mut s = __crc32d(0, (u64::from_le_bytes(*first) ^ s as u64) << (64 - bits)) ^ ((s >> 1) as u64 >> (bits - 1)) as u32;
    for w in words.as_chunks::<8>().0 {
        s = __crc32d(s, u64::from_le_bytes(*w));
    }
    s
}

simd_fn! { Crc = "crc";
/// For CPUs that have the CRC32 instructions, but not PMULL, like the Raspberry Pi 4
#[inline(never)]
pub(super) fn crc_crc32(crc: u32, data: &[u8]) -> u32 {
    if data.len() <= 16 { tiny(crc, data) } else { !chain(!crc, data, data.len()) }
} }

simd_fn! { Pmull = "neon,aes,crc";
/// Continues a CRC
pub(super) fn crc_pmull(crc: u32, data: &[u8]) -> u32 {
    let n = data.len();
    if n <= 16 {
        return tiny(crc, data);
    }
    let Some(last) = data.last_chunk::<16>() else { return 0 };
    if n <= 64 {
        if CHAIN_SHORT {
            return !chain(!crc, data, n);
        }
        let r = n - 16;
        let masks = T.masks[64 - r..].first_chunk::<48>().unwrap().as_chunks::<16>().0;
        let at = |i: usize| {
            let c = data.get(i.min(r)..).and_then(|d| d.first_chunk()).unwrap_or(last);
            vreinterpretq_u64_u8(vandq_u8(load128(c), load128(&masks[i / 16])))
        };
        let y = onto(at(32), T.back[1].load(), onto(at(16), T.back[0].load(), at(0)));
        // The state moves to the end by itself, so that a call that waits for it doesn't wait for all of this.
        let k = keys_for(r);
        let state = vmull_p64(!crc as u64, vgetq_lane_u64::<0>(k));
        return end(onto(y, k, veorq_u64(load(last), vreinterpretq_u64_p128(state))));
    }
    let t = (n - 1) % 64 + 1;
    let Some(blocks) = data.get(t..) else { return 0 };
    let Some((b, mut blocks)) = blocks.as_chunks::<64>().0.split_first() else { return 0 };
    let mut x = if CHAIN_HEAD {
        let [b0, b1, b2, b3] = four(b);
        [veorq_u64(b0, low(chain(!crc, data, t))), b1, b2, b3]
    } else {
        let Some(first) = data.first_chunk::<64>() else { return 0 };
        let masks = T.masks[64 - t..].first_chunk::<64>().unwrap();
        let ([a0, a1, a2, a3], [m0, m1, m2, m3]) = (four(first), four(masks));
        let and = |a, b| vandq_u64(a, b);
        all_onto([veorq_u64(and(a0, m0), low(!crc)), and(a1, m1), and(a2, m2), and(a3, m3)], keys_for(t), four(b))
    };
    if blocks.len() >= 8 {
        #[cfg(target_vendor = "apple")]
        if let Some(([p, q, r], rest)) = blocks.split_first_chunk() {
            let (mut y, mut z, mut w) = (four(p), four(q), four(r));
            let k = T.round.known();
            let (rounds, rest) = rest.as_chunks();
            let all_onto = |[x0, x1, x2, x3]: Four, k, [y0, y1, y2, y3]: Four| [pairs(x0, k, y0), pairs(x1, k, y1), pairs(x2, k, y2), pairs(x3, k, y3)];
            for [a, p, q, r, t] in rounds {
                let mut s = 0;
                for w in a.as_chunks::<8>().0 {
                    s = __crc32d(s, u64::from_le_bytes(*w));
                }
                let mut p = four(p);
                p[0] = veorq_u64(p[0], low(s));
                x = all_onto(x, k, p);
                y = by_two(y, k, q);
                z = by_two(z, k, r);
                w = by_two(w, k, t);
            }
            let [.., k3, k2, k1] = &T.blocks;
            x = all_onto(x, k3.load(), all_onto(y, k2.load(), all_onto(z, k1.load(), w)));
            blocks = rest;
        }
        #[cfg(not(target_vendor = "apple"))]
        {
            let k = T.round.known();
            let (rounds, rest) = blocks.as_chunks();
            for [a, p] in rounds {
                let mut s = 0;
                for w in a.as_chunks::<8>().0 {
                    s = __crc32d(s, u64::from_le_bytes(*w));
                }
                x = all_onto(x, k, four(p));
                x[0] = veorq_u64(x[0], low(s));
            }
            blocks = rest;
        }
    }
    // Each of the blocks that are left goes onto the last one at once, so that none waits for another.
    if let Some((last, others)) = blocks.split_last()
        && let Some((k, keys)) = T.blocks.get(T.blocks.len() - blocks.len()..).and_then(|k| k.split_first())
    {
        let mut sum = four(last);
        for (b, k) in others.iter().zip(keys) {
            sum = all_onto(four(b), k.load(), sum);
        }
        x = all_onto(x, k.load(), sum);
    }
    end(onto(x[0], T.chunks[0].load(), onto(x[1], T.chunks[1].load(), onto(x[2], T.chunks[2].load(), x[3]))))
} }
