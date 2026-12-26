//! Adler-32 on x86 with SSE2, AVX2, AVX-VNNI or AVX-512
//!
//! Of n bytes x_i, a gets the sum, and b gets n a and the sum of (n - i) x_i. In blocks of K bytes, n - i is K for each block
//! after the byte, and its weight K down to 1 within the block. So a block adds the byte sums of all blocks before it to one
//! sum, its own byte sum to another, and the products with the weights to a third. The input ends in whole blocks, and the
//! bytes before them are a block with zeros. So nothing has a tail.
use super::WEIGHTS;
use super::plain::MOD;
use crate::common::no_unrolling;
use crate::mem::{last512, load128, load256, load512};
use core::arch::x86_64::*;

/// The most bytes for one call. The sums of all lanes stay below 2^32: 255 times 64 times the number of pairs of blocks,
/// 704 · 703 / 2.
pub(super) const MOST: usize = 704 * 64;

/// A long input in parts of up to `MOST` bytes. From the second on, they start at a multiple of 64 bytes, so that no load
/// takes two cache lines.
#[inline(never)]
pub(super) fn parts(mut adler: u32, mut data: &[u8]) -> u32 {
    while data.len() > MOST {
        let (now, more) = data.split_at(MOST - data.as_ptr().addr() % 64);
        adler = super::adler32(adler, now);
        data = more;
    }
    super::adler32(adler, data)
}

/// Weights from `64 - at` down, with zeros after 1
#[inline(always)]
fn weights<const N: usize>(at: usize) -> &'static [u8; N] {
    WEIGHTS[at..].first_chunk().unwrap()
}

/// The new Adler-32 after n bytes, from the byte sum and what else they add to b
#[inline(always)]
fn finish(adler: u32, n: usize, sum: u32, more: u64) -> u32 {
    // The upper half of a product with 2^79 / MOD, rounded up, is right for all numbers below 2^63. The compiler's own way, for
    // 64 bits, is longer.
    const M: u64 = ((1u128 << 79) / MOD as u128) as u64 + 1;
    let modulo = |x: u64| (x - ((x as u128 * M as u128 >> 79) as u64) * MOD as u64) as u32;
    let (a, b) = (adler & 0xffff, adler >> 16);
    modulo(b as u64 + n as u64 * a as u64 + more) << 16 | modulo((a + sum) as u64)
}

simd_fn! { Sse2 = "sse2";
/// Continues an Adler-32 with 16 bytes or more. The bytes at each of the 16 places add up in 16-bit lanes, and get their
/// weights after 128 blocks at most, before the lanes reach 2^15.
pub(super) fn adler_sse2(adler: u32, data: &[u8]) -> u32 {
    let n = data.len();
    let Some(first) = data.first_chunk::<16>() else { return adler };
    let r = (n - 1) % 16 + 1;
    let zero = _mm_setzero_si128();
    let words = |x| (_mm_unpacklo_epi8(x, zero), _mm_unpackhi_epi8(x, zero));
    let dot = |x: (__m128i, __m128i), w: (__m128i, __m128i)| _mm_add_epi32(_mm_madd_epi16(x.0, w.0), _mm_madd_epi16(x.1, w.1));
    let w = load128(weights::<16>(64 - r));
    let x = _mm_and_si128(load128(first), _mm_cmpgt_epi8(w, zero));
    let (mut s1, mut s2, mut d) = (_mm_sad_epu8(x, zero), zero, dot(words(x), words(w)));
    let w = words(load128(weights::<16>(48)));
    for blocks in data[r..].as_chunks::<16>().0.chunks(128) {
        let mut columns = (zero, zero);
        for x in blocks {
            let x = load128(x);
            s2 = _mm_add_epi64(s2, s1);
            s1 = _mm_add_epi64(s1, _mm_sad_epu8(x, zero));
            let (lo, hi) = words(x);
            columns = (_mm_add_epi16(columns.0, lo), _mm_add_epi16(columns.1, hi));
        }
        d = _mm_add_epi32(d, dot(columns, w));
    }
    let sum = |x| _mm_cvtsi128_si64(_mm_add_epi64(x, _mm_unpackhi_epi64(x, x))) as u64;
    let d = _mm_add_epi32(d, _mm_srli_epi64::<32>(d));
    finish(adler, n, sum(s1) as u32, 16 * sum(s2) + sum(d) as u32 as u64)
} }

/// The sum of the 64-bit lanes, without a carry from their lower halves to the upper ones
#[target_feature(enable = "avx2")]
#[inline]
fn sum256(x: __m256i) -> u64 {
    let x = _mm_add_epi32(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x));
    _mm_cvtsi128_si64(_mm_add_epi32(x, _mm_unpackhi_epi64(x, x))) as u64
}
/// The sums of the lanes of `d` and of `s1`, in the low and the high half
#[target_feature(enable = "avx2")]
#[inline]
fn sums(d: __m256i, s1: __m256i) -> u64 {
    sum256(_mm256_add_epi32(_mm256_unpacklo_epi32(d, s1), _mm256_unpackhi_epi32(d, s1)))
}

const SIXTEEN: u64 = 0x1010_1010_1010_1010;

/// The versions for AVX2 and AVX-VNNI. `dot` gives the products of 32 bytes and their weights in 32-bit lanes, `block` those of
/// `k` bytes with weights that are `e` less than the bytes need, and their sum.
macro_rules! adler_ymm {
    ($cpu:ident = $features:literal; $(#[$m:meta])* $name:ident, $k:literal, $e:literal, $dot:expr, $block:expr) => { simd_fn! { $cpu = $features;
        $(#[$m])*
        pub(super) fn $name(adler: u32, data: &[u8]) -> u32 {
            let n = data.len();
            let zero = _mm256_setzero_si256();
            // The first 16 to 64 bytes, so that whole vectors are left: their last 16, and before those up to 48 in chunks from 0,
            // 16 and 32 on. The table has zeros for the bytes that are among the last 16, too.
            let (Some(first), Some(end)) = (data.first_chunk::<16>(), data.last_chunk::<16>()) else { return adler };
            let mut rest: &[[u8; 32]] = &[];
            let (r, last) = match data.first_chunk::<64>() {
                Some(b) if n > 64 => {
                    let r = (n - 33) % 32 + 17;
                    rest = data[r + 16..].as_chunks::<32>().0;
                    (r, b[r..].first_chunk::<16>().unwrap())
                }
                _ => (n - 16, end),
            };
            let at = |i: usize| data.get(i..).and_then(|d| d.first_chunk::<16>()).unwrap_or(last);
            let w = WEIGHTS[64 - r..].first_chunk::<48>().unwrap();
            let (x, y) = (_mm256_set_m128i(load128(at(16)), load128(first)), _mm256_set_m128i(load128(last), load128(at(32))));
            let (v, w) = (load256(w.first_chunk::<32>().unwrap()), _mm256_set_m128i(load128(weights::<16>(48)), load128(w.last_chunk::<16>().unwrap())));
            let (x, y) = (_mm256_sign_epi8(x, v), _mm256_sign_epi8(y, w));
            let (v, w) = (_mm256_add_epi8(v, _mm256_set1_epi8(16)), _mm256_add_epi8(w, load256(const { &[SIXTEEN, SIXTEEN, 0, 0] })));
            let mut s1 = _mm256_add_epi32(_mm256_sad_epu8(x, zero), _mm256_sad_epu8(y, zero));
            let mut d = _mm256_add_epi32($dot(x, v), $dot(y, w));
            let mut more = 0;
            let (single, blocks) = rest.as_rchunks::<{ $k / 32 }>();
            for x in single {
                let x = load256(x);
                d = _mm256_add_epi32(d, _mm256_add_epi32(_mm256_slli_epi32::<5>(s1), $dot(x, load256(weights::<32>(32)))));
                s1 = _mm256_add_epi32(s1, _mm256_sad_epu8(x, zero));
                no_unrolling();
            }
            if !blocks.is_empty() {
                let mut s2 = zero;
                if $e != 0 {
                    d = _mm256_sub_epi32(d, s1);
                }
                for x in blocks {
                    let (p, s) = $block(x);
                    s2 = _mm256_add_epi32(s2, s1);
                    s1 = _mm256_add_epi32(s1, s);
                    d = _mm256_add_epi32(d, p);
                }
                if $e != 0 {
                    d = _mm256_add_epi32(d, s1);
                }
                more = $k * (sums(s2, zero) & 0xffff_ffff);
            }
            let s = sums(d, s1);
            finish(adler, n, (s >> 32) as u32, more + (s & 0xffff_ffff))
        }
    } };
}
adler_ymm! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32 with 16 bytes or more.
adler_avx2, 64, 0,
|x, w| _mm256_madd_epi16(_mm256_maddubs_epi16(x, w), _mm256_set1_epi16(1)),
|x: &[[u8; 32]; 2]| {
    let (x0, x1) = (load256(&x[0]), load256(&x[1]));
    let dot = |x, at| _mm256_madd_epi16(_mm256_maddubs_epi16(x, load256(weights::<32>(at))), _mm256_set1_epi16(1));
    let bytes = |x| _mm256_sad_epu8(x, _mm256_setzero_si256());
    (_mm256_add_epi32(dot(x0, 0), dot(x1, 32)), _mm256_add_epi32(bytes(x0), bytes(x1)))
} }
adler_ymm! { Vnni = "avx2,avxvnni,bmi1,bmi2,lzcnt,popcnt";
/// The same with dot products of bytes. Most of the byte sums come from some with ones, because Intel's cores have only one
/// port for PSADBW, which other instructions need, too. The weights of a block are 127 down to 0, as they are signed numbers.
adler_vnni, 128, 1,
|x, w| _mm256_dpbusd_avx_epi32(_mm256_setzero_si256(), x, w),
|x: &[[u8; 32]; 4]| {
    let (x0, x1, x2, x3) = (load256(&x[0]), load256(&x[1]), load256(&x[2]), load256(&x[3]));
    let (w0, w1, c, ones) = (load256(weights::<32>(1)), load256(weights::<32>(33)), _mm256_set1_epi8(64), _mm256_set1_epi8(1));
    let (zero, dot) = (_mm256_setzero_si256(), |d, x, w| _mm256_dpbusd_avx_epi32(d, x, w));
    let s = dot(dot(dot(_mm256_sad_epu8(x0, zero), x1, ones), x2, ones), x3, ones);
    let p = dot(dot(dot(dot(zero, x0, _mm256_add_epi8(w0, c)), x1, _mm256_add_epi8(w1, c)), x2, w0), x3, w1);
    (p, s)
} }

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32 with any number of bytes.
pub(super) fn adler_avx512(adler: u32, data: &[u8]) -> u32 {
    let n = data.len();
    let r = n.wrapping_sub(1) % 64 + 1;
    let Some(first) = data.get(..r) else { return adler };
    let zero = _mm512_setzero_si512();
    let w = load512(weights::<64>(0));
    let x = last512(first);
    let (mut s1, mut s2, mut d) = (_mm512_sad_epu8(x, zero), zero, _mm512_dpbusd_epi32(zero, x, w));
    if n > 64 {
        // Up to three more vectors, so that a multiple of four is left. Zeros stand for those that aren't there, so that no branch
        // depends on their number.
        let (few, rest) = data[r..].as_chunks::<64>().0.split_at((n - 1) / 64 % 4);
        let at = |k: usize| load512(few.get(few.len().wrapping_sub(k)).unwrap_or(weights::<64>(64)));
        let (x3, x2, x1) = (at(3), at(2), at(1));
        let (t3, t2, t1) = (_mm512_sad_epu8(x3, zero), _mm512_sad_epu8(x2, zero), _mm512_sad_epu8(x1, zero));
        // Each byte sum counts once for each vector after it.
        s2 = _mm512_mul_epu32(s1, _mm512_set1_epi64(few.len() as i64));
        s2 = _mm512_add_epi32(_mm512_add_epi32(s2, t2), _mm512_add_epi32(t3, t3));
        s1 = _mm512_add_epi32(_mm512_add_epi32(s1, t1), _mm512_add_epi32(t2, t3));
        d = _mm512_dpbusd_epi32(_mm512_dpbusd_epi32(_mm512_dpbusd_epi32(d, x3, w), x2, w), x1, w);
        for x in rest {
            let x = load512(x);
            s2 = _mm512_add_epi32(s2, s1);
            s1 = _mm512_add_epi32(s1, _mm512_sad_epu8(x, zero));
            d = _mm512_add_epi32(d, _mm512_dpbusd_epi32(zero, x, w));
        }
    }
    let sums = |d, s1| {
        let x = _mm512_add_epi32(_mm512_unpacklo_epi32(d, s1), _mm512_unpackhi_epi32(d, s1));
        sum256(_mm256_add_epi32(_mm512_castsi512_si256(x), _mm512_extracti64x4_epi64::<1>(x)))
    };
    let mut more = 0;
    if n <= 5552 {
        d = _mm512_add_epi32(d, _mm512_slli_epi64::<6>(s2));
    } else {
        core::hint::cold_path();
        more = 64 * (sums(s2, zero) & 0xffff_ffff);
    }
    let s = sums(d, s1);
    finish(adler, n, (s >> 32) as u32, more + (s & 0xffff_ffff))
} }
