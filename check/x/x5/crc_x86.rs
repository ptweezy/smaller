//! CRC-32 with carry-less multiplication on x86: PCLMULQDQ on 16 bytes at a time, VPCLMULQDQ on 32 or 64
//!
//! The message ends in whole vectors. The bytes before them, up to one vector of them, go into the first with one
//! multiplication by a power of x for their number, so that no input has a tail. From there on, up to 256 bytes move
//! onto the vector after them at once, each vector with the keys for its own distance, so that none waits for another, and
//! no vector is multiplied more than once. The keys for all vector sizes come from the same table. The last vector goes
//! onto its own last eight bytes in the same way, which leaves 96 bits for Barrett's reduction.
use super::WEIGHTS;
use super::keys::{self, MU, P};
use crate::common::{load32, load64, no_unrolling};
use crate::mem::{last512, load128, load256, load512};
use core::arch::x86_64::*;

/// x^(64 j + 31) mod P for j from 32 down to 0. The words for j and j - 1 are the keys that move 16 bytes by 8 j.
static KEYS: [u64; 33] = {
    let mut t = [0; 33];
    let mut j = 0;
    while j <= 32 {
        t[32 - j] = keys::xpow(64 * j as i64 + 31) as u64;
        j += 1;
    }
    t
};

/// x^(8 r + 31) mod P for r from -8 to 56: the entries `r + 8` and `r` are the keys that move 16 bytes by `r`.
static SHORT_KEYS: [u32; 65] = {
    let mut t = [0; 65];
    let mut i = 0;
    while i <= 64 {
        t[i] = keys::xpow(8 * i as i64 - 33);
        i += 1;
    }
    t
};

/// The first `SIZE` bytes, how many of them go in front of whole vectors of that size, from 1 to `SIZE`, and these vectors
type Split<'a, const SIZE: usize> = (&'a [u8; SIZE], usize, &'a [[u8; SIZE]]);

#[inline(always)]
fn split<const SIZE: usize>(data: &[u8]) -> Option<Split<'_, SIZE>> {
    let r = data.len().wrapping_sub(1) % SIZE + 1;
    Some((data.first_chunk::<SIZE>()?, r, data.get(r..)?.as_chunks::<SIZE>().0))
}

/// The keys that move all chunks of a vector by `n` vectors, up to 256 bytes
#[inline(always)]
fn by<const SIZE: usize>(n: usize) -> &'static [u64; 2] {
    KEYS[(256 - SIZE * n) / 8..].first_chunk::<2>().unwrap()
}

/// Moves `x` and all vectors but the last one onto that. A few of them move there directly, so that none waits for another.
/// If there are more, four sums move on by four vectors at a time first.
macro_rules! onto_last {
    ($x:expr, $vectors:expr, $size:literal, $few:literal, $load:ident, $key:expr, $fold:ident) => {{
        let (mut x, mut vectors) = ($x, $vectors);
        let by = |n| $key(load128(by::<$size>(n)));
        if vectors.len() > $few
            && let Some((first, rest)) = vectors.split_first_chunk::<3>()
        {
            let mut a = [x, $load(&first[0]), $load(&first[1]), $load(&first[2])];
            let (groups, rest) = rest.as_chunks::<4>();
            let k = by(4);
            for group in groups {
                for (a, v) in a.iter_mut().zip(group) {
                    *a = $fold(*a, k, $load(v));
                }
            }
            x = $fold(a[0], by(3), $fold(a[1], by(2), $fold(a[2], by(1), a[3])));
            vectors = rest;
        }
        let keys = KEYS.as_chunks::<{ $size / 8 }>().0;
        if let Some((last, others)) = vectors.split_last()
            && let Some((k, keys)) = keys.get(256 / $size - vectors.len()..).and_then(|k| k.split_first())
        {
            let mut sum = $load(last);
            for (v, k) in others.iter().zip(keys) {
                sum = $fold($load(v), $key(load128(k.first_chunk::<2>().unwrap())), sum);
                no_unrolling();
            }
            x = $fold(x, $key(load128(k.first_chunk::<2>().unwrap())), sum);
        }
        x
    }};
}

/// The CRC from 96 bits that stand for the whole message: the 64 that are left of the last 16 bytes when the
/// first eight have been moved onto them, and 32 bits after the end.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn barrett(x: __m128i) -> u32 {
    // In the upper halves, the compiler takes them from memory, which is shorter than making them.
    let t = _mm_clmulepi64_si128::<0x10>(x, load128(&[0, MU]));
    let t = _mm_clmulepi64_si128::<0x10>(t, load128(&[0, P]));
    !_mm_extract_epi32::<2>(_mm_xor_si128(x, t)) as u32
}

/// Moves the first half of the last chunk `x` onto its second, which leaves 96 bits.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn last(x: __m128i) -> __m128i {
    _mm_xor_si128(_mm_clmulepi64_si128::<0x00>(x, load128(KEYS.last_chunk::<2>().unwrap())), _mm_srli_si128::<8>(x))
}

/// Continues a CRC with 4 to 16 bytes, which are put at the end of a chunk, with the state on the first four. Eight bytes or fewer
/// are already the 64 bits that `barrett` takes, with nothing to move onto them.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn short(crc: u32, data: &[u8]) -> u32 {
    let (n, s) = (data.len(), !crc as u64);
    debug_assert!(n <= 16);
    if n > 8 {
        let x = (load64(data, 0) ^ s) << (128 - 8 * n);
        let y = load64(data, n - 8) ^ s >> 1 >> (8 * n - 65);
        let x = _mm_clmulepi64_si128::<0x00>(_mm_cvtsi64_si128(x as i64), load128(KEYS.last_chunk::<2>().unwrap()));
        return barrett(_mm_xor_si128(x, _mm_cvtsi64_si128(y as i64)));
    }
    if n < 4 {
        return crc;
    }
    let m = load32(data, 0) as u64 | (load32(data, n - 4) as u64) << (8 * n - 32);
    barrett(_mm_cvtsi64_si128(((m ^ s) << (64 - 8 * n)) as i64))
}

/// Moves the chunk `x` by the distance of the keys `k` onto `next`.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn fold(x: __m128i, k: __m128i, next: __m128i) -> __m128i {
    _mm_xor_si128(next, _mm_xor_si128(_mm_clmulepi64_si128::<0x00>(x, k), _mm_clmulepi64_si128::<0x11>(x, k)))
}

simd_fn! { Pclmul = "pclmulqdq,sse4.1";
/// Continues a CRC.
pub(super) fn crc_sse(crc: u32, data: &[u8]) -> u32 {
    if data.len() <= 16 {
        return short(crc, data);
    }
    let Some((first, r, chunks)) = split::<16>(data) else { return crc };
    let Some((next, chunks)) = chunks.split_first() else { return crc };
    let x = _mm_sign_epi8(load128(first), load128(WEIGHTS[64 - r..].first_chunk::<16>().unwrap()));
    let x = _mm_xor_si128(x, _mm_cvtsi32_si128(!crc as i32));
    let k = |r: usize| _mm_cvtsi32_si128(SHORT_KEYS[r] as i32);
    let x = _mm_xor_si128(_mm_clmulepi64_si128::<0x00>(x, k(r + 8)), _mm_clmulepi64_si128::<0x01>(x, k(r)));
    barrett(last(onto_last!(_mm_xor_si128(x, load128(next)), chunks, 16, 15, load128, |k| k, fold)))
} }

/// `fold` for each half of a 32-byte vector
#[target_feature(enable = "avx2,vpclmulqdq")]
#[inline]
fn fold256(x: __m256i, k: __m256i, next: __m256i) -> __m256i {
    _mm256_xor_si256(
        next,
        _mm256_xor_si256(_mm256_clmulepi64_epi128::<0x00>(x, k), _mm256_clmulepi64_epi128::<0x11>(x, k)),
    )
}

/// The CRC from the last 32 bytes
#[target_feature(enable = "avx2,vpclmulqdq,pclmulqdq,sse4.1")]
#[inline]
fn last256(x: __m256i) -> u32 {
    let x = fold256(x, load256(KEYS.last_chunk::<4>().unwrap()), _mm256_setzero_si256());
    barrett(_mm_xor_si128(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x)))
}

simd_fn! { Vpclmul = "avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues a CRC with more than 32 bytes.
pub(super) fn crc_avx2(crc: u32, data: &[u8]) -> u32 {
    let Some((first, r, vectors)) = split::<32>(data) else { return crc };
    let Some((next, vectors)) = vectors.split_first() else { return crc };
    let x = _mm256_sign_epi8(load256(first), load256(WEIGHTS[64 - r..].first_chunk::<32>().unwrap()));
    let x = _mm256_xor_si256(x, _mm256_zextsi128_si256(_mm_cvtsi32_si128(!crc as i32)));
    let k = |r: usize| _mm256_srli_epi64::<32>(_mm256_set1_epi32(SHORT_KEYS[r] as i32));
    let x = _mm256_xor_si256(
        _mm256_clmulepi64_epi128::<0x00>(x, k(r + 8)),
        _mm256_clmulepi64_epi128::<0x01>(x, k(r)),
    );
    last256(onto_last!(_mm256_xor_si256(x, load256(next)), vectors, 32, 7, load256, _mm256_broadcastsi128_si256, fold256))
} }

/// `fold` for each quarter of a 64-byte vector
#[target_feature(enable = "avx512f,vpclmulqdq")]
#[inline]
fn fold512(x: __m512i, k: __m512i, next: __m512i) -> __m512i {
    _mm512_ternarylogic_epi64::<0x96>(
        _mm512_clmulepi64_epi128::<0x00>(x, k),
        _mm512_clmulepi64_epi128::<0x11>(x, k),
        next,
    )
}

/// Moves the first `r` bytes of a vector to its end, with zeros in front of them.
#[target_feature(enable = "avx512f,avx512bw,avx512vbmi2")]
#[inline]
fn to_end(x: __m512i, r: usize) -> __m512i {
    #[cfg(miri)] // It doesn't know the instruction.
    {
        let mut bytes = [[0u8; 64]; 2];
        crate::mem::store512(&mut bytes[1], x);
        load512(bytes.as_flattened()[r..].first_chunk::<64>().unwrap())
    }
    #[cfg(not(miri))]
    _mm512_maskz_expand_epi8(!0 << (64 - r), x)
}

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues a CRC. Up to 64 bytes go to the end of a vector, and the state moves there with a key of its own. If there are more,
/// an instruction moves the first ones to the end of a vector, with the state on them. What is left of the state if they are
/// fewer than four goes onto the next ones.
pub(super) fn crc_avx512(crc: u32, data: &[u8]) -> u32 {
    let state = _mm_cvtsi32_si128(!crc as i32);
    let (x, state) = if let Some(k) = SHORT_KEYS.get(data.len()) {
        (last512(data), _mm_clmulepi64_si128::<0x00>(state, _mm_cvtsi32_si128(*k as i32)))
    } else {
        let Some((first, r, vectors)) = split::<64>(data) else { return crc };
        let Some((next, vectors)) = vectors.split_first() else { return crc };
        let x = to_end(_mm512_xor_si512(load512(first), _mm512_zextsi128_si512(state)), r);
        let mut next = load512(next);
        if r < 4 {
            next = _mm512_xor_si512(next, _mm512_zextsi128_si512(_mm_cvtsi32_si128((!crc >> (8 * r)) as i32)));
        }
        let x = fold512(x, _mm512_broadcast_i32x4(load128(by::<64>(1))), next);
        (onto_last!(x, vectors, 64, 4, load512, _mm512_broadcast_i32x4, fold512), _mm_setzero_si128())
    };
    // The state joins as late as it can, for calls that wait for the one before.
    let x = fold512(x, load512(KEYS.last_chunk::<8>().unwrap()), _mm512_setzero_si512());
    let x = _mm256_xor_si256(_mm512_castsi512_si256(x), _mm512_extracti64x4_epi64::<1>(x));
    barrett(_mm_xor_si128(state, _mm_xor_si128(_mm256_castsi256_si128(x), _mm256_extracti128_si256::<1>(x))))
} }
