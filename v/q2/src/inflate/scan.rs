//! What SIMD instructions are good for between the batches: looking through the records of a lane. These are parts of functions
//! that `lanes_fn!` makes.
use super::store::GROUP;
use super::tables::OPEN;

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod kind {
    use super::*;
    use crate::mem::load256;
    use core::arch::x86_64::*;

    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    #[inline]
    pub(in super::super) fn count_same(entries: &[u32], rests: &[u32], entry: u32, rest: u32) -> u32 {
        let (entry, rest) = (_mm256_set1_epi32(entry as i32), _mm256_set1_epi32(rest as i32));
        entries.as_chunks::<8>().0.iter().zip(rests.as_chunks::<8>().0).fold(0, |num, (e, r)| {
            let same = _mm256_and_si256(_mm256_cmpeq_epi32(load256(e), entry), _mm256_cmpeq_epi32(load256(r), rest));
            num + signs(same).count_ones()
        })
    }

    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    #[inline]
    pub(in super::super) fn open_ones(group: &[u32; GROUP]) -> u32 {
        const { assert!(OPEN << 17 == 1 << 31) };
        let eights = group.as_chunks::<8>().0;
        // This is faster if there are none, as usual.
        let all = eights.iter().fold(_mm256_setzero_si256(), |all, eight| _mm256_or_si256(all, load256(eight)));
        if _mm256_testz_si256(all, _mm256_set1_epi32(OPEN as i32)) != 0 {
            return 0;
        }
        eights.iter().rev().fold(0, |open, eight| open << 8 | signs(_mm256_slli_epi32::<17>(load256(eight))))
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    fn signs(v: __m256i) -> u32 {
        _mm256_movemask_ps(_mm256_castsi256_ps(v)) as u32
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod kind {
    use super::*;
    use crate::mem::{load128, load128_32};
    use core::arch::aarch64::*;

    #[target_feature(enable = "neon")]
    #[inline]
    pub(in super::super) fn count_same(entries: &[u32], rests: &[u32], entry: u32, rest: u32) -> u32 {
        let (entry, rest) = (vdupq_n_u32(entry), vdupq_n_u32(rest));
        let fours = entries.as_chunks::<4>().0.iter().zip(rests.as_chunks::<4>().0);
        vaddvq_u32(fours.fold(vdupq_n_u32(0), |num, (e, r)| {
            // The same is all bits, so -1.
            vsubq_u32(num, vandq_u32(vceqq_u32(load128_32(e), entry), vceqq_u32(load128_32(r), rest)))
        }))
    }

    #[target_feature(enable = "neon")]
    #[inline]
    pub(in super::super) fn open_ones(group: &[u32; GROUP]) -> u32 {
        // This is faster if there are none, as usual.
        let all = group.as_chunks::<4>().0.iter().fold(vdupq_n_u32(0), |all, four| vorrq_u32(all, load128_32(four)));
        if vmaxvq_u32(vandq_u32(all, vdupq_n_u32(OPEN))) == 0 {
            return 0;
        }
        // The second byte of each entry has the bit.
        let entry = |i: usize| vreinterpretq_u16_u8(load128(&group.as_chunks::<4>().0[i]));
        let bytes = |i: usize| {
            let low = |i| vreinterpretq_u8_u16(vuzp1q_u16(entry(i), entry(i + 1)));
            vtstq_u8(vuzp2q_u8(low(i), low(i + 2)), vdupq_n_u8((OPEN >> 8) as u8))
        };
        bits(bytes(0), bytes(4))
    }

    /// One bit for each of 32 bytes that are all bits or 0
    #[target_feature(enable = "neon")]
    #[inline]
    fn bits(a: uint8x16_t, b: uint8x16_t) -> u32 {
        let bits = load128(&[1u8, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128]);
        let sums = vpaddq_u8(vandq_u8(a, bits), vandq_u8(b, bits));
        let sums = vpaddq_u8(sums, sums);
        vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(sums, sums)))
    }
}

#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
mod kind {
    use super::*;

    pub(in super::super) fn count_same(entries: &[u32], rests: &[u32], entry: u32, rest: u32) -> u32 {
        entries.iter().zip(rests).map(|(&e, &r)| ((e == entry) & (r == rest)) as u32).sum()
    }
    pub(in super::super) fn open_ones(group: &[u32; GROUP]) -> u32 {
        group.iter().rev().fold(0, |open, e| open << 1 | e / OPEN & 1)
    }
}

/// How many of these records are the same as one with this entry and rest. The number of records is a multiple of 8.
pub(super) use kind::count_same;
/// Which of these entries are [`OPEN`]: bit i for number i
pub(super) use kind::open_ones;
