//! Adler-32 on x86 with SSE2, AVX2, AVX-VNNI or AVX-512: sums of 16, 32 or 64 bytes at a time in the lanes of a vector
//!
//! A chunk of K bytes x_i adds the sum of the x_i to a, and K a plus the sum of (K - i) x_i to b. In vectors of V bytes,
//! byte j of vector k has K - i = V (vectors after it) + V - j. The first part adds up the byte sums of the vectors
//! before each vector, the second is a multiplication with the weights V - j. The last bytes go into the top of a
//! vector of their own, where the weights are the right ones as well.
use super::plain::{self, MOD};
use super::{TAIL, WEIGHTS};
use crate::mem::{last256, last512, load128, load256, load512};
use core::arch::x86_64::*;

/// Bytes per chunk: the weighted sums of a chunk fit in 32 bits, 2^16 · 255 · 64 / 2 < 2^32 even for vectors of 64
/// bytes, and so do those of each lane.
const CHUNK: usize = 1 << 16;

/// Vectors per chunk with SSE2: the sums of the bytes at each place, the last bytes included, stay below 2^15, where
/// PMADDWD takes them for signed numbers. With the last bytes, a chunk has 2047 bytes at most, after which b is below
/// 2^16 + 2047 · 2^16 + 255 · 2047 · 2048 / 2 < 2^32, from any 16-bit sums.
const VECTORS: usize = 127;

/// Continues an Adler-32 with SSE2, which all x86-64 CPUs have. The bytes at each of the 16 places add up in 16-bit
/// lanes, and get their weights at the end of a chunk.
#[target_feature(enable = "sse2")]
#[inline(never)]
fn sse2(adler: u32, data: &[u8]) -> u32 {
    let Some(before) = data.len().checked_sub(16) else { return plain::adler_short(adler, data) };
    let end = &data[before..].as_chunks::<16>().0[0];
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let zero = _mm_setzero_si128();
    let w = load128(WEIGHTS[48..].first_chunk::<16>().unwrap());
    let (w_lo, w_hi) = (_mm_unpacklo_epi8(w, zero), _mm_unpackhi_epi8(w, zero));
    let n = data.len();
    if n < 64 {
        // The last 16 bytes have the weights 16 - j. The 16 bytes from 0, 16 and 32 keep those before the last 16,
        // which need n - 16 i - j at their place j: the same weights, and n - 16 - 16 i times their sum. That is
        // n - 16 times the sum of all three, less 16 times the sum of the second and twice that of the third.
        // Byte j of the vector from 16 i is one of them if 16 - j > 32 - n + 16 i. The bytes are compared in vectors:
        // with the sum in a byte register, the CPU would wait for the last value of the whole register.
        let wn = _mm_add_epi8(w, _mm_set1_epi8(n as i8));
        let part = |i: usize| {
            let x = load128(data[(16 * i).min(n - 16)..].first_chunk::<16>().unwrap());
            _mm_and_si128(x, _mm_cmpgt_epi8(wn, _mm_set1_epi8(32 + 16 * i as i8)))
        };
        let x = [part(0), part(1), part(2), load128(end)];
        let (mut lo, mut hi) = (zero, zero);
        for x in x {
            lo = _mm_add_epi16(lo, _mm_unpacklo_epi8(x, zero));
            hi = _mm_add_epi16(hi, _mm_unpackhi_epi8(x, zero));
        }
        let d = _mm_add_epi32(_mm_madd_epi16(lo, w_lo), _mm_madd_epi16(hi, w_hi));
        let s = x.map(|x| _mm_sad_epu8(x, zero));
        let first = _mm_add_epi64(_mm_add_epi64(s[0], s[1]), s[2]);
        let later = _mm_add_epi64(_mm_add_epi64(s[1], s[2]), s[2]);
        let more = _mm_sub_epi64(_mm_mul_epu32(first, _mm_set1_epi32(n as i32 - 16)), _mm_slli_epi64::<4>(later));
        // All sums are below 2^32, and the products of each lane are not negative.
        let v = _mm_add_epi32(d, more);
        let v = _mm_add_epi32(v, _mm_shuffle_epi32::<0b01_00_11_10>(v));
        let v = _mm_add_epi32(v, _mm_shuffle_epi32::<0b10_11_00_01>(v));
        let sum = _mm_add_epi64(first, s[3]);
        let sum = _mm_cvtsi128_si32(_mm_add_epi64(sum, _mm_unpackhi_epi64(sum, sum))) as u32;
        b += n as u32 * a + _mm_cvtsi128_si32(v) as u32;
        return b % MOD << 16 | (a + sum) % MOD;
    }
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
        let s2 = _mm_add_epi64(_mm_slli_epi64::<4>(s2), _mm_mul_epu32(s1, _mm_set1_epi32(t as i32)));
        let s1 = _mm_add_epi64(s1, _mm_sad_epu8(x, zero));
        let lo = _mm_madd_epi16(_mm_add_epi16(lo, _mm_unpacklo_epi8(x, zero)), w_lo);
        let hi = _mm_madd_epi16(_mm_add_epi16(hi, _mm_unpackhi_epi8(x, zero)), w_hi);
        let d = _mm_add_epi32(lo, hi);
        let d = _mm_add_epi32(d, _mm_unpackhi_epi64(d, d));
        let d = _mm_cvtsi128_si32(_mm_add_epi32(d, _mm_srli_epi64::<32>(d))) as u32;
        // The sums of both 64-bit lanes fit in 32 bits, as b does.
        let sum = |v: __m128i| _mm_cvtsi128_si32(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u32;
        b += (16 * chunk.len() + t) as u32 * a + sum(s2) + d;
        a += sum(s1);
        (a, b) = (a % MOD, b % MOD);
        if more.is_empty() {
            return b << 16 | a;
        }
        vectors = more;
    }
}

simd_fn! { Sse2 = "sse2";
/// Continues an Adler-32.
pub(super) fn adler_sse2(adler: u32, data: &[u8]) -> u32 {
    sse2(adler, data)
} }

/// Continues an Adler-32 of fewer than 64 bytes with `dot` as in [`adler256`]. From 16 bytes on, the vectors of 16 bytes
/// from 0, 16 and 32 keep their bytes before the last 16, which go into a fourth. Byte j of the vector from 16 i needs
/// the weight n - 16 i - j, and is one of them if that is more than 16. Byte j of the last 16 needs 16 - j. Two vectors
/// of 32 bytes take them in pairs.
#[target_feature(enable = "avx2")]
#[inline]
fn short(adler: u32, data: &[u8], dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i) -> u32 {
    let Some(before) = data.len().checked_sub(16) else { return plain::adler_short(adler, data) };
    let n = data.len();
    let part = |i: usize| load128(data[(16 * i).min(before)..].first_chunk::<16>().unwrap());
    let w = load256(WEIGHTS.last_chunk::<32>().unwrap());
    let w01 = _mm256_add_epi8(w, _mm256_set1_epi8((n as i32 - 32) as i8));
    let w23 = _mm256_add_epi8(w, _mm256_zextsi128_si256(_mm_set1_epi8((n as i32 - 64) as i8)));
    let c16 = _mm_set1_epi8(16);
    let x01 =
        _mm256_and_si256(_mm256_set_m128i(part(1), part(0)), _mm256_cmpgt_epi8(w01, _mm256_broadcastsi128_si256(c16)));
    let x23 = _mm256_and_si256(
        _mm256_set_m128i(load128(data[before..].first_chunk::<16>().unwrap()), part(2)),
        _mm256_cmpgt_epi8(w23, _mm256_zextsi128_si256(c16)),
    );
    // The weights stay below 64, so that the products of two bytes stay below 2^15.
    let zero = _mm256_setzero_si256();
    let d = dot(dot(zero, x01, w01), x23, w23);
    let s = _mm256_add_epi64(_mm256_sad_epu8(x01, zero), _mm256_sad_epu8(x23, zero));
    // The products go into the low and the byte sums into the high halves of the 64-bit lanes: all their sums stay below
    // 2^20.
    let v =
        _mm256_blend_epi32::<0b1010_1010>(_mm256_add_epi32(d, _mm256_srli_epi64::<32>(d)), _mm256_slli_epi64::<32>(s));
    let v = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
    let v = _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64;
    let (a, b) = (adler & 0xffff, adler >> 16);
    // b stays below 2^16 + 63 · 2^16 + 255 · 63 · 64 / 2 < 2^32, and a below 2 · MOD.
    let b = (b + n as u32 * a + v as u32) % MOD;
    let a = a + (v >> 32) as u32;
    b << 16 | if a >= MOD { a - MOD } else { a }
}

/// The byte sums of the last r bytes, m = r - 64 times those of the first m of them, and all products with theirs
/// added to `d`, for 1 to 128 bytes. `end` holds the last 64 bytes of the input, `first` the 64 from the start of
/// the last bytes if there are more. Byte j of `end` has the weight 64 - j, and is one of the last r if that is r at
/// most. The m bytes before take the same weights from their start, plus m times their sum: byte j of `first` is one of
/// them if 64 - j + r - 65 is more than 63. Both counts stay out of byte registers, as in `sse2`.
#[target_feature(enable = "avx2")]
#[inline]
fn last_bytes(
    end: &[u8; 64],
    first: &[u8; 64],
    r: usize,
    d: [__m256i; 4],
    dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i,
) -> (__m256i, __m256i, __m256i) {
    let zero = _mm256_setzero_si256();
    let sad = |x| _mm256_sad_epu8(x, zero);
    let (hi, lo) = (load256(WEIGHTS.first_chunk::<32>().unwrap()), load256(WEIGHTS.last_chunk::<32>().unwrap()));
    let (r8, m8, c63) =
        (_mm256_set1_epi8(r.min(64) as i8), _mm256_set1_epi8((r as i32 - 65) as i8), _mm256_set1_epi8(63));
    let e1 = _mm256_andnot_si256(_mm256_cmpgt_epi8(hi, r8), load256(end.first_chunk::<32>().unwrap()));
    let e2 = _mm256_andnot_si256(_mm256_cmpgt_epi8(lo, r8), load256(end.last_chunk::<32>().unwrap()));
    let f1 =
        _mm256_and_si256(_mm256_cmpgt_epi8(_mm256_add_epi8(hi, m8), c63), load256(first.first_chunk::<32>().unwrap()));
    let f2 =
        _mm256_and_si256(_mm256_cmpgt_epi8(_mm256_add_epi8(lo, m8), c63), load256(first.last_chunk::<32>().unwrap()));
    let sf = _mm256_add_epi64(sad(f1), sad(f2));
    let s = _mm256_add_epi64(sf, _mm256_add_epi64(sad(e1), sad(e2)));
    let d = [dot(d[0], e1, hi), dot(d[1], e2, lo), dot(d[2], f1, hi), dot(d[3], f2, lo)];
    let d = _mm256_add_epi32(_mm256_add_epi32(d[0], d[1]), _mm256_add_epi32(d[2], d[3]));
    (s, _mm256_mul_epu32(sf, _mm256_set1_epi32(r.saturating_sub(64) as i32)), d)
}

/// The sums of the even and of the odd 64-bit lanes of `x`
#[target_feature(enable = "avx2")]
#[inline]
fn halves(x: __m256i) -> (u64, u64) {
    let x = _mm_add_epi64(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x));
    (_mm_cvtsi128_si64(x) as u64, _mm_extract_epi64::<1>(x) as u64)
}

/// The sums of the 64-bit lanes of `a` and of `b`
#[target_feature(enable = "avx2")]
#[inline]
fn sums(a: __m256i, b: __m256i) -> (u64, u64) {
    halves(_mm256_add_epi64(_mm256_unpacklo_epi64(a, b), _mm256_unpackhi_epi64(a, b)))
}

/// `v` with the 32-bit lanes of `d` added to its 64-bit lanes
#[target_feature(enable = "avx2")]
#[inline]
fn widen(v: __m256i, d: __m256i) -> __m256i {
    let sign = _mm256_srai_epi32::<31>(d);
    let v = _mm256_add_epi64(v, _mm256_unpacklo_epi32(d, sign));
    _mm256_add_epi64(v, _mm256_unpackhi_epi32(d, sign))
}

/// Continues an Adler-32 of 64 to 128 bytes, as the last bytes of [`adler256`]
#[target_feature(enable = "avx2")]
#[inline]
fn adler128(adler: u32, data: &[u8], dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i) -> u32 {
    debug_assert!(data.len() <= 128);
    let (Some(before), Some(first)) = (data.len().checked_sub(64), data.first_chunk::<64>()) else {
        return short(adler, data, dot);
    };
    let n = data.len();
    let zero = _mm256_setzero_si256();
    let (s, v, d) = last_bytes(&data[before..].as_chunks::<64>().0[0], first, n, [zero; 4], dot);
    let (sum, products) = sums(s, widen(v, d));
    let (a, b) = (adler & 0xffff, adler >> 16);
    // b stays below 2^16 + 128 · 2^16 + 255 · 128 · 129 / 2 < 2^32, and a below 2 · MOD.
    let b = (b + n as u32 * a + products as u32) % MOD;
    let a = a + sum as u32;
    b << 16 | if a >= MOD { a - MOD } else { a }
}

/// Continues an Adler-32 with a block of 128 bytes, with the weights of [`adler_avx2`].
#[target_feature(enable = "avx2")]
#[inline]
fn block128(adler: u32, g: &[u8; 128], dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i) -> u32 {
    let zero = _mm256_setzero_si256();
    let x = g.as_chunks::<32>().0;
    let x = [load256(&x[0]), load256(&x[1]), load256(&x[2]), load256(&x[3])];
    let (hi, lo) = (load256(WEIGHTS.first_chunk::<32>().unwrap()), load256(WEIGHTS.last_chunk::<32>().unwrap()));
    let c64 = _mm256_set1_epi8(64);
    let d =
        dot(dot(dot(dot(zero, x[0], hi), x[1], lo), x[2], _mm256_sub_epi8(hi, c64)), x[3], _mm256_sub_epi8(lo, c64));
    let sad = |x| _mm256_sad_epu8(x, zero);
    let s = _mm256_add_epi64(_mm256_add_epi64(sad(x[0]), sad(x[1])), _mm256_add_epi64(sad(x[2]), sad(x[3])));
    let (sum, products) = sums(s, widen(zero, d));
    let (a, b) = (adler & 0xffff, adler >> 16);
    // The weights are 64 less than the bytes need. b stays below 2^16 + 128 · 2^16 + 255 · 128 · 129 / 2 < 2^32, and
    // a below 2 · MOD.
    let b = (b + 128 * a + (products as u32).wrapping_add(64 * sum as u32)) % MOD;
    let a = a + sum as u32;
    b << 16 | if a >= MOD { a - MOD } else { a }
}

/// Continues an Adler-32 with vectors of 32 bytes, in blocks of four. `dot(d, x, w)` adds the bytes of `x` times the
/// weights `w` to the 32-bit sums `d`, and `bytes(x)` gives the byte sum of a block in 32-bit lanes. A block takes the
/// weights `w`, `e` less than the 128 down to 1 that its bytes need, and `e` times its byte sum. Then the byte sums
/// before each block are those before each 128 bytes. The products of a block add up in a chain of their own, so that
/// the sums of the next blocks don't wait for them, and the registers suffice for all sums. The last 1 to 128 bytes go
/// into one more block, with [`last_bytes`].
#[target_feature(enable = "avx2")]
#[inline]
fn adler256(
    adler: u32,
    data: &[u8],
    w: [__m256i; 4],
    e: u64,
    dot: impl Fn(__m256i, __m256i, __m256i) -> __m256i,
    bytes: impl Fn(&[__m256i; 4]) -> __m256i,
) -> u32 {
    let Some(before) = data.len().checked_sub(64) else { return short(adler, data, dot) };
    let end = &data[before..].as_chunks::<64>().0[0];
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let zero = _mm256_setzero_si256();
    // The byte sum of a block, and the sum of its products in one chain, which no later block waits for
    let block = |g: &[u8; 128]| {
        let x = g.as_chunks::<32>().0;
        let x = [load256(&x[0]), load256(&x[1]), load256(&x[2]), load256(&x[3])];
        let d = dot(dot(dot(dot(zero, x[0], w[0]), x[1], w[1]), x[2], w[2]), x[3], w[3]);
        (bytes(&x), d)
    };
    // The sums of the two 32-bit lanes of each 64-bit lane
    let lanes = |x| _mm256_add_epi64(_mm256_blend_epi32::<0b1010_1010>(x, zero), _mm256_srli_epi64::<32>(x));
    // The byte sums of blocks, those before each block, and their products. In 32-bit lanes, the byte sums of a
    // chunk of 512 blocks stay below 512 · 8 · 4 · 255 < 2^22, and those before each block below 2^30.
    let blocks_of = |chunk: &[[u8; 128]]| {
        let (mut s1, mut s2, mut d) = (zero, zero, zero);
        for g in chunk {
            let (s, p) = block(g);
            s2 = _mm256_add_epi32(s2, s1);
            s1 = _mm256_add_epi32(s1, s);
            d = _mm256_add_epi32(d, p);
        }
        (lanes(s1), lanes(s2), [d, zero, zero, zero])
    };
    let (blocks, rest) = data.split_at((data.len() - 1) / 128 * 128);
    let mut blocks = blocks.as_chunks::<128>().0;
    loop {
        let (chunk, more) = blocks.split_at(blocks.len().min(CHUNK / 128));
        let (s1, s2, d) = blocks_of(chunk);
        let last = more.is_empty();
        let r = if last { rest.len() } else { 0 };
        let first = data[(data.len() - r).min(before)..].first_chunk::<64>().unwrap();
        let (s, v, d) = last_bytes(end, first, r, d, &dot);
        // b takes 128 times the byte sums before each block, and r + e times those of the blocks.
        let v = _mm256_add_epi64(v, _mm256_slli_epi64::<7>(s2));
        let v = _mm256_add_epi64(v, _mm256_mul_epu32(s1, _mm256_set1_epi32((r as u64 + e) as i32)));
        let (sum, products) = sums(_mm256_add_epi64(s, s1), widen(v, d));
        (a, b) = plain::add_chunk(a, b, 128 * chunk.len() + r, sum, products);
        if last {
            return b << 16 | a;
        }
        blocks = more;
    }
}

simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32. The weights of a block are 64 down to -63, so that the sums of two products that
/// `_mm256_maddubs_epi16` gives stay below 2^15: 255 · (64 + 63) < 2^15.
pub(super) fn adler_avx2(adler: u32, data: &[u8]) -> u32 {
    /// The blocks, in a function of their own, so that shorter inputs don't wait for the registers that it saves
    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    #[inline(never)]
    fn long(adler: u32, data: &[u8]) -> u32 {
        let (hi, lo) = (load256(WEIGHTS.first_chunk::<32>().unwrap()), load256(WEIGHTS.last_chunk::<32>().unwrap()));
        let c64 = _mm256_set1_epi8(64);
        let w = [hi, lo, _mm256_sub_epi8(hi, c64), _mm256_sub_epi8(lo, c64)];
        let ones = _mm256_set1_epi16(1);
        let dot = |d, x, w| _mm256_add_epi32(d, _mm256_madd_epi16(_mm256_maddubs_epi16(x, w), ones));
        let sad = |x| _mm256_sad_epu8(x, _mm256_setzero_si256());
        adler256(adler, data, w, 64, dot, |x: &[__m256i; 4]| {
            _mm256_add_epi64(_mm256_add_epi64(sad(x[0]), sad(x[1])), _mm256_add_epi64(sad(x[2]), sad(x[3])))
        })
    }
    let ones = _mm256_set1_epi16(1);
    let dot = |d, x, w| _mm256_add_epi32(d, _mm256_madd_epi16(_mm256_maddubs_epi16(x, w), ones));
    // From 129 to 256 bytes, the first 128 go into a block of their own, so that what is left needs no loop.
    let (adler, data) = match data.split_first_chunk::<128>() {
        Some((g, rest)) if (129..=256).contains(&data.len()) => (block128(adler, g, dot), rest),
        _ => (adler, data),
    };
    match data.len() {
        0..64 => short(adler, data, dot),
        64..=128 => adler128(adler, data, dot),
        _ => long(adler, data),
    }
} }

simd_fn! { Vnni = "avx2,avxvnni,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32. The weights of a block are 127 down to 0. For 256 bytes or fewer, `adler_avx2` is faster, and
/// `adler32` gives them to it, so that its code for them isn't needed twice.
pub(super) fn adler_vnni(adler: u32, data: &[u8]) -> u32 {
    if data.len() < 64 {
        return sse2(adler, data);
    }
    let (hi, lo) = (load256(WEIGHTS.first_chunk::<32>().unwrap()), load256(WEIGHTS.last_chunk::<32>().unwrap()));
    let (c63, one) = (_mm256_set1_epi8(63), _mm256_set1_epi8(1));
    let w = [_mm256_add_epi8(hi, c63), _mm256_add_epi8(lo, c63), _mm256_sub_epi8(hi, one), _mm256_sub_epi8(lo, one)];
    // Half of the byte sums come from dot products with ones, which go to other ports than PSADBW on Intel's cores.
    let ones = _mm256_set1_epi8(1);
    let sad = |x| _mm256_sad_epu8(x, _mm256_setzero_si256());
    adler256(adler, data, w, 1, |d, x, w| _mm256_dpbusd_avx_epi32(d, x, w), |x: &[__m256i; 4]| {
        _mm256_add_epi32(
            _mm256_dpbusd_avx_epi32(sad(x[0]), x[1], ones),
            _mm256_dpbusd_avx_epi32(sad(x[2]), x[3], ones),
        )
    })
} }

/// The byte sum of the last 1 to 256 bytes at the end of a block, after zeros, and all products with theirs added to
/// `d`, with the weights of [`adler_avx512`]
#[target_feature(enable = "avx512f,avx512bw,avx512vnni")]
#[inline]
fn last_block(tail: &[u8], d: [__m512i; 4], w: [__m512i; 4]) -> (__m512i, __m512i) {
    let x = last256(tail);
    let d = [0, 1, 2, 3].map(|k| _mm512_dpbusd_epi32(d[k], x[k], w[k]));
    let sad = |x| _mm512_sad_epu8(x, _mm512_setzero_si512());
    let s = _mm512_add_epi64(_mm512_add_epi64(sad(x[0]), sad(x[1])), _mm512_add_epi64(sad(x[2]), sad(x[3])));
    (s, _mm512_add_epi32(_mm512_add_epi32(d[0], d[1]), _mm512_add_epi32(d[2], d[3])))
}

/// The sums of the byte sums `s` and of the products `v`, with `d` added to them. The products in `d` may be negative,
/// but not their sums with 129 times the byte sums in `v`.
#[target_feature(enable = "avx512f,avx2")]
#[inline]
fn finish(s: __m512i, v: __m512i, d: __m512i) -> (u64, u64) {
    let d = _mm512_add_epi64(_mm512_srai_epi64::<32>(d), _mm512_srai_epi64::<32>(_mm512_slli_epi64::<32>(d)));
    let v = _mm512_add_epi64(v, d);
    let x = _mm512_add_epi64(_mm512_unpacklo_epi64(s, v), _mm512_unpackhi_epi64(s, v));
    halves(_mm256_add_epi64(_mm512_castsi512_si256(x), _mm512_extracti64x4_epi64::<1>(x)))
}

/// The weights of the four vectors of a block: 127 down to -128
#[target_feature(enable = "avx512f,avx512bw")]
#[inline]
fn weights512() -> [__m512i; 4] {
    let lo = load512(&WEIGHTS);
    [0, 1, 2, 3].map(|k| _mm512_add_epi8(lo, _mm512_set1_epi8(63u8.wrapping_sub(64 * k) as i8)))
}

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues an Adler-32 in blocks of four vectors. A block takes the weights 127 down to -128, 129 less than the 256
/// down to 1 that its bytes need, and 129 times its byte sum. Then the byte sums before each block are those before
/// each 256 bytes. The blocks go into two sets of products in turn, so that each product waits for one two blocks
/// before it. The last 1 to 256 bytes go at the end of one more block, after zeros.
pub(super) fn adler_avx512(adler: u32, data: &[u8]) -> u32 {
    /// As in `adler_avx2`
    #[target_feature(enable = "avx512f,avx512bw,avx512vl,avx512vnni,avx2,bmi1,bmi2,lzcnt,popcnt")]
    #[inline(never)]
    fn long(adler: u32, data: &[u8]) -> u32 {
        let (mut a, mut b) = (adler & 0xffff, adler >> 16);
        let zero = _mm512_setzero_si512();
        let w = weights512();
        let ones = _mm512_set1_epi8(1);
        let sad = |x| _mm512_sad_epu8(x, zero);
        // The byte sum of a block in 32-bit lanes, half of it from dot products with ones, which saves additions. Its
        // products go into `d`.
        let block = |g: &[u8; 256], d: &mut [__m512i; 4]| {
            let x = g.as_chunks::<64>().0;
            let x = [load512(&x[0]), load512(&x[1]), load512(&x[2]), load512(&x[3])];
            for k in 0..4 {
                d[k] = _mm512_dpbusd_epi32(d[k], x[k], w[k]);
            }
            _mm512_add_epi32(_mm512_dpbusd_epi32(sad(x[0]), x[1], ones), _mm512_dpbusd_epi32(sad(x[2]), x[3], ones))
        };
        // The sums of the two 32-bit lanes of each 64-bit lane
        let lanes = |x| _mm512_add_epi64(_mm512_maskz_mov_epi32(0x5555, x), _mm512_srli_epi64::<32>(x));
        // The byte sums of blocks, those before each block, and their products in four sums. In 32-bit lanes, the byte
        // sums of a chunk of 256 blocks stay below 256 · 8 · 4 · 255 < 2^21, and those before each block below 2^29.
        let blocks_of = |chunk: &[[u8; 256]]| {
            let (mut s1, mut s2, mut d, mut e) = (zero, zero, [zero; 4], [zero; 4]);
            let (pairs, single) = chunk.as_chunks::<2>();
            for p in pairs {
                s2 = _mm512_add_epi32(s2, s1);
                s1 = _mm512_add_epi32(s1, block(&p[0], &mut d));
                s2 = _mm512_add_epi32(s2, s1);
                s1 = _mm512_add_epi32(s1, block(&p[1], &mut e));
            }
            for g in single {
                s2 = _mm512_add_epi32(s2, s1);
                s1 = _mm512_add_epi32(s1, block(g, &mut d));
            }
            (lanes(s1), lanes(s2), [0, 1, 2, 3].map(|k| _mm512_add_epi32(d[k], e[k])))
        };
        let (blocks, rest) = data.split_at(data.len().saturating_sub(1) / 256 * 256);
        let mut blocks = blocks.as_chunks::<256>().0;
        loop {
            let (chunk, more) = blocks.split_at(blocks.len().min(CHUNK / 256));
            let (s1, s2, d) = blocks_of(chunk);
            let last = more.is_empty();
            let tail: &[u8] = if last { rest } else { &[] };
            let r = tail.len();
            let (s, d) = last_block(tail, d, w);
            // b takes 256 times the byte sums before each block, r more times those of the blocks, and 129 times all
            // byte sums. Those of the last block, which come last, go in with one step.
            let v = _mm512_add_epi64(_mm512_slli_epi64::<8>(s2), _mm512_mul_epu32(s1, _mm512_set1_epi64(129 + r as i64)));
            let v = _mm512_add_epi64(v, _mm512_add_epi64(_mm512_slli_epi64::<7>(s), s));
            let (sum, products) = finish(_mm512_add_epi64(s1, s), v, d);
            (a, b) = plain::add_chunk(a, b, 256 * chunk.len() + r, sum, products);
            if last {
                return b << 16 | a;
            }
            blocks = more;
        }
    }
    let (a, b) = (adler & 0xffff, adler >> 16);
    let n = data.len();
    let zero = _mm512_setzero_si512();
    let (b, a) = if n < 64 {
        // The last bytes at the end of a vector, with the weights 64 down to 1. The products go into the low and the byte
        // sums into the high halves of the 64-bit lanes, as in `short`.
        let x = last512(data);
        let d = _mm512_dpbusd_epi32(zero, x, load512(&WEIGHTS));
        let (d, s) = (_mm512_add_epi32(d, _mm512_srli_epi64::<32>(d)), _mm512_sad_epu8(x, zero));
        let v = _mm256_blend_epi32::<0b1010_1010>(
            _mm256_add_epi32(_mm512_castsi512_si256(d), _mm512_extracti64x4_epi64::<1>(d)),
            _mm256_slli_epi64::<32>(_mm256_add_epi64(_mm512_castsi512_si256(s), _mm512_extracti64x4_epi64::<1>(s))),
        );
        let v = _mm_add_epi64(_mm256_castsi256_si128(v), _mm256_extracti128_si256::<1>(v));
        let v = _mm_cvtsi128_si64(_mm_add_epi64(v, _mm_unpackhi_epi64(v, v))) as u64;
        // b stays below 2^16 + 63 · 2^16 + 255 · 64 · 65 / 2 < 2^32.
        (b + n as u32 * a + v as u32, a + (v >> 32) as u32)
    } else if n <= 256 {
        let (s, d) = last_block(data, [zero; 4], weights512());
        let (sum, products) = finish(s, _mm512_add_epi64(_mm512_slli_epi64::<7>(s), s), d);
        // b stays below 2^16 + 256 · 2^16 + 255 · 256 · 257 / 2 < 2^32.
        (b + n as u32 * a + products as u32, a + sum as u32)
    } else {
        return long(adler, data);
    };
    // a stays below 2 · MOD.
    b % MOD << 16 | if a >= MOD { a - MOD } else { a }
} }
