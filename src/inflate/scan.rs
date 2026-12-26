//! What SIMD instructions are good for between the batches: looking through the records of a lane. These are parts of functions
//! that `lanes_fn!` makes.

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod kind {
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

    #[target_feature(enable = "avx2")]
    #[inline]
    fn signs(v: __m256i) -> u32 {
        _mm256_movemask_ps(_mm256_castsi256_ps(v)) as u32
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod kind {
    use crate::mem::load128_32;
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
}

#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
mod kind {
    pub(in super::super) fn count_same(entries: &[u32], rests: &[u32], entry: u32, rest: u32) -> u32 {
        entries.iter().zip(rests).map(|(&e, &r)| ((e == entry) & (r == rest)) as u32).sum()
    }
}

/// How many of these records are the same as one with this entry and rest. The number of records is a multiple of 8.
pub(super) use kind::count_same;
