//! Adler-32 on x86 with SSE2, AVX2, AVX-VNNI or AVX-512: sums of 16, 32 or 64 bytes at a time in the lanes of a vector
//!
//! A chunk of K bytes x_i adds the sum of the x_i to a, and K a plus the sum of (K - i) x_i to b. In vectors of V bytes,
//! byte j of vector k has K - i = V (vectors after it) + V - j. The first part adds up the byte sums of the vectors
//! before each vector, the second is a multiplication with the weights V - j. The last bytes go into the top of a
//! vector of their own, where the weights are the right ones as well.
use super::plain::{self, MOD};
use super::{TAIL, WEIGHTS};
use crate::mem::{load128, load256, load512, window512};
use core::arch::x86_64::*;

/// Bytes per chunk: the weighted sums of a chunk fit in 32 bits, 2^16 · 255 · 64 / 2 < 2^32 even for vectors of 64
/// bytes, and so do those of each lane.
const CHUNK: usize = 1 << 16;

/// Vectors per chunk with SSE2: the sums of the bytes at each place, the last bytes included, stay below 2^15, where
/// PMADDWD takes them for signed numbers.
const VECTORS: usize = 127;

simd_fn! { Sse2 = "sse2";
/// Continues an Adler-32 with SSE2, which all x86-64 CPUs have. The bytes at each of the 16 places add up in 16-bit
/// lanes, and get their weights at the end of a chunk.
pub(super) fn adler_sse2(adler: u32, data: &[u8]) -> u32 {
    let Some(end) = data.last_chunk::<16>() else { return plain::adler(adler, data) };
    let (mut a, mut b) = ((adler & 0xffff) as u64, (adler >> 16) as u64);
    let zero = _mm_setzero_si128();
    let w = load128(WEIGHTS[48..].first_chunk::<16>().unwrap());
    let (w_lo, w_hi) = (_mm_unpacklo_epi8(w, zero), _mm_unpackhi_epi8(w, zero));
    let (mut vectors, tail) = data.as_chunks::<16>();
    loop {
        let (chunk, more) = vectors.split_at(vectors.len().min(VECTORS));
        // The byte sums so far and those before each vector, and the sums at each place
        let (mut s1, mut s2, mut lo, mut hi) = (zero, zero, zero, zero);
        for x in chunk {
            let x = load128(x);
            s2 = _mm_add_epi64(s2, s1);
            s1 = _mm_add_epi64(s1, _mm_sad_epu8(x, zero));
            lo = _mm_add_epi16(lo, _mm_unpacklo_epi8(x, zero));
            hi = _mm_add_epi16(hi, _mm_unpackhi_epi8(x, zero));
        }
        // The last bytes as in `adler256`
        let t = if more.is_empty() { tail.len() } else { 0 };
        let x = _mm_and_si128(load128(end), load128(TAIL[16 + t..].first_chunk::<16>().unwrap()));
        let s2 = _mm_add_epi64(_mm_slli_epi64::<4>(s2), _mm_mul_epu32(s1, _mm_set1_epi64x(t as i64)));
        let s1 = _mm_add_epi64(s1, _mm_sad_epu8(x, zero));
        let lo = _mm_madd_epi16(_mm_add_epi16(lo, _mm_unpacklo_epi8(x, zero)), w_lo);
        let hi = _mm_madd_epi16(_mm_add_epi16(hi, _mm_unpackhi_epi8(x, zero)), w_hi);
        let d = _mm_add_epi32(lo, hi);
        let d = _mm_add_epi32(d, _mm_unpackhi_epi64(d, d));
        let d = _mm_cvtsi128_si32(_mm_add_epi32(d, _mm_srli_epi64::<32>(d))) as u32 as u64;
        let sum = |v: __m128i| _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64;
        b += (16 * chunk.len() + t) as u64 * a + sum(s2) + d;
        a += sum(s1);
        (a, b) = (a % MOD as u64, b % MOD as u64);
        if more.is_empty() {
            return (b << 16 | a) as u32;
        }
        vectors = more;
    }
} }

/// The sum of the 64-bit lanes
#[target_feature(enable = "avx2")]
#[inline]
fn sum64(v: __m256i) -> u64 {
    let x = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
    _mm_cvtsi128_si64(_mm_add_epi64(x, _mm_unpackhi_epi64(x, x))) as u64
}

/// The sum of the 32-bit lanes
#[target_feature(enable = "avx2")]
#[inline]
fn sum32(v: __m256i) -> u64 {
    let x = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
    let x = _mm_add_epi32(x, _mm_unpackhi_epi64(x, x));
    _mm_cvtsi128_si32(_mm_add_epi32(x, _mm_srli_epi64::<32>(x))) as u32 as u64
}

/// Continues an Adler-32 with vectors of 32 bytes. `dot` adds the bytes of a vector times their weights to a vector of
/// 32-bit sums; `dot4` does the same for four vectors and four sums, or two.
#[target_feature(enable = "avx2")]
#[inline]
fn adler256(
    adler: u32,
    data: &[u8],
    dot: impl Fn(__m256i, __m256i) -> __m256i,
    dot4: impl Fn(&mut [__m256i; 4], &[__m256i; 4]),
) -> u32 {
    let Some(end) = data.last_chunk::<32>() else { return plain::adler(adler, data) };
    let (mut a, mut b) = ((adler & 0xffff) as u64, (adler >> 16) as u64);
    let zero = _mm256_setzero_si256();
    let (mut vectors, tail) = data.as_chunks::<32>();
    loop {
        let (chunk, more) = vectors.split_at(vectors.len().min(CHUNK / 32));
        // The byte sums so far, those before each vector, and the weighted sums
        let (mut s1, mut s2, mut d) = (zero, zero, [zero; 4]);
        let (groups, rest) = chunk.as_chunks::<4>();
        for g in groups {
            let x = [load256(&g[0]), load256(&g[1]), load256(&g[2]), load256(&g[3])];
            for x in x {
                s2 = _mm256_add_epi64(s2, s1);
                s1 = _mm256_add_epi64(s1, _mm256_sad_epu8(x, zero));
            }
            dot4(&mut d, &x);
        }
        for x in rest {
            let x = load256(x);
            s2 = _mm256_add_epi64(s2, s1);
            s1 = _mm256_add_epi64(s1, _mm256_sad_epu8(x, zero));
            d[0] = dot(d[0], x);
        }
        // The last chunk ends with the last t bytes at the top of a vector, where their weights are right. The bytes
        // before them need t times their sum more in b.
        let t = if more.is_empty() { tail.len() } else { 0 };
        let x = _mm256_and_si256(load256(end), load256(TAIL[t..].first_chunk::<32>().unwrap()));
        let s2 = _mm256_add_epi64(_mm256_slli_epi64::<5>(s2), _mm256_mul_epu32(s1, _mm256_set1_epi64x(t as i64)));
        let s1 = _mm256_add_epi64(s1, _mm256_sad_epu8(x, zero));
        let d = dot(_mm256_add_epi32(_mm256_add_epi32(d[0], d[1]), _mm256_add_epi32(d[2], d[3])), x);
        b += (32 * chunk.len() + t) as u64 * a + sum64(s2) + sum32(d);
        a += sum64(s1);
        (a, b) = (a % MOD as u64, b % MOD as u64);
        if more.is_empty() {
            return (b << 16 | a) as u32;
        }
        vectors = more;
    }
}

simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32.
pub(super) fn adler_avx2(adler: u32, data: &[u8]) -> u32 {
    let w = load256(WEIGHTS[32..].first_chunk::<32>().unwrap());
    let ones = _mm256_set1_epi16(1);
    // Products of pairs of bytes in 16 bits, and of two vectors before they are widened: 2 · 255 · (32 + 31) < 2^15
    let dot = |d, x| _mm256_add_epi32(d, _mm256_madd_epi16(_mm256_maddubs_epi16(x, w), ones));
    let dot4 = |d: &mut [__m256i; 4], x: &[__m256i; 4]| {
        for (d, x) in d.iter_mut().zip(x.as_chunks::<2>().0) {
            let m = _mm256_add_epi16(_mm256_maddubs_epi16(x[0], w), _mm256_maddubs_epi16(x[1], w));
            *d = _mm256_add_epi32(*d, _mm256_madd_epi16(m, ones));
        }
    };
    adler256(adler, data, dot, dot4)
} }

simd_fn! { Vnni = "avx2,avxvnni,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32.
pub(super) fn adler_vnni(adler: u32, data: &[u8]) -> u32 {
    let w = load256(WEIGHTS[32..].first_chunk::<32>().unwrap());
    let dot = |d, x| _mm256_dpbusd_avx_epi32(d, x, w);
    // Four sums, so that each waits for one product in four
    let dot4 = |d: &mut [__m256i; 4], x: &[__m256i; 4]| {
        for (d, x) in d.iter_mut().zip(x) {
            *d = _mm256_dpbusd_avx_epi32(*d, *x, w);
        }
    };
    adler256(adler, data, dot, dot4)
} }

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32.
pub(super) fn adler_avx512(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = ((adler & 0xffff) as u64, (adler >> 16) as u64);
    let w = load512(&WEIGHTS);
    let zero = _mm512_setzero_si512();
    let (mut vectors, tail) = data.as_chunks::<64>();
    loop {
        let (chunk, more) = vectors.split_at(vectors.len().min(CHUNK / 64));
        let (mut s1, mut s2, mut d) = (zero, zero, [zero; 4]);
        let (groups, rest) = chunk.as_chunks::<4>();
        for g in groups {
            for (d, x) in d.iter_mut().zip(g) {
                let x = load512(x);
                s2 = _mm512_add_epi64(s2, s1);
                s1 = _mm512_add_epi64(s1, _mm512_sad_epu8(x, zero));
                *d = _mm512_dpbusd_epi32(*d, x, w);
            }
        }
        for x in rest {
            let x = load512(x);
            s2 = _mm512_add_epi64(s2, s1);
            s1 = _mm512_add_epi64(s1, _mm512_sad_epu8(x, zero));
            d[0] = _mm512_dpbusd_epi32(d[0], x, w);
        }
        // The last bytes as in `adler256`, loaded without the bytes before them
        let t = if more.is_empty() { tail.len() } else { 0 };
        let x = window512(tail, t as isize - 64);
        let s2 = _mm512_add_epi64(_mm512_slli_epi64::<6>(s2), _mm512_mul_epu32(s1, _mm512_set1_epi64(t as i64)));
        let s1 = _mm512_add_epi64(s1, _mm512_sad_epu8(x, zero));
        let d = _mm512_add_epi32(_mm512_add_epi32(d[0], d[1]), _mm512_add_epi32(d[2], d[3]));
        let d = _mm512_dpbusd_epi32(d, x, w);
        b += (64 * chunk.len() + t) as u64 * a + _mm512_reduce_add_epi64(s2) as u64;
        b += _mm512_reduce_add_epi32(d) as u32 as u64;
        a += _mm512_reduce_add_epi64(s1) as u64;
        (a, b) = (a % MOD as u64, b % MOD as u64);
        if more.is_empty() {
            return (b << 16 | a) as u32;
        }
        vectors = more;
    }
} }
