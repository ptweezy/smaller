//! CRC-32 with carry-less multiplication on x86: PCLMULQDQ on 16 bytes at a time, VPCLMULQDQ on 32 or 64
//!
//! All three versions work the same way. The bytes before the first point from which a whole number of vectors is left
//! go into a first vector with the state, and that is folded onto the vector after it. Then single vectors are folded
//! onto the next until a multiple of four vectors is left, and four vectors at a time after that. In the end
//! everything is folded onto the last eight bytes, which leaves 96 bits for Barrett's reduction.
use super::TAIL;
use super::keys::{self, MU, P};
use crate::common::{load32, load64};
use crate::mem::{inside, load128, load256, load512, window128, window512};
use core::arch::x86_64::*;

/// The keys that move a 16-byte chunk by `bytes`
const fn k(bytes: i64) -> [u64; 2] {
    keys::fold64(8 * bytes)
}
const K8: [u64; 2] = k(8);
const K16: [u64; 2] = k(16);
const K24: [u64; 2] = k(24);
const K32: [u64; 2] = k(32);
const K40: [u64; 2] = k(40);
const K56: [u64; 2] = k(56);
const K64: [u64; 2] = k(64);
const K96: [u64; 2] = k(96);
const K128: [u64; 2] = k(128);
const K192: [u64; 2] = k(192);
const K256: [u64; 2] = k(256);

/// `KR[r]` moves the first `r` bytes of a message onto the chunk that starts after them.
static KR: [[u32; 2]; 16] = {
    let mut t = [[0; 2]; 16];
    let mut r = 0;
    while r < 16 {
        t[r] = keys::fold(8 * r as i64);
        r += 1;
    }
    t
};

#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn clmul<const IMM: i32>(a: __m128i, b: __m128i) -> __m128i {
    _mm_clmulepi64_si128::<IMM>(a, b)
}

/// Moves the chunk `x` by the distance of the keys `k`.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn fold(x: __m128i, k: __m128i) -> __m128i {
    _mm_xor_si128(clmul::<0x00>(x, k), clmul::<0x11>(x, k))
}

/// The CRC state from 96 bits that stand for the whole message: the 64 that are left of the last 16 bytes when the
/// first eight have been moved onto them, and 32 bits after the end.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn barrett(x: __m128i) -> u32 {
    let mu_p = load128(&[MU, P]);
    let t = clmul::<0x00>(x, mu_p);
    let t = clmul::<0x10>(t, mu_p);
    _mm_extract_epi32::<2>(_mm_xor_si128(x, t)) as u32
}

/// Moves the first half of the last chunk `x` onto its second, which leaves 96 bits.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn last(x: __m128i) -> __m128i {
    _mm_xor_si128(clmul::<0x00>(x, load128(&K8)), _mm_srli_si128::<8>(x))
}

/// Continues the CRC state `s` with fewer than 16 bytes, which are put at the end of a chunk.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline(never)]
fn short(s: u32, data: &[u8]) -> u32 {
    let n = data.len();
    debug_assert!(n < 16);
    // The bytes as a number
    let m = if n >= 8 {
        load64(data, 0) as u128 | (load64(data, n - 8) as u128) << (8 * n - 64)
    } else if n >= 4 {
        (load32(data, 0) as u64 | (load32(data, n - 4) as u64) << (8 * n - 32)) as u128
    } else if let Some(&first) = data.first() {
        (first as u32 | (data[n / 2] as u32) << (8 * (n / 2)) | (data[n - 1] as u32) << (8 * (n - 1))) as u128
    } else {
        return s;
    };
    // The state goes onto the first four bytes. If there are fewer, the rest of it stays.
    let x = (m ^ s as u128) << (128 - 8 * n);
    let x = _mm_set_epi64x((x >> 64) as i64, x as i64);
    barrett(last(x)) ^ ((s as u64) >> (8 * n.min(4))) as u32
}

/// Folds the first `r < 16` bytes of `data` and the state onto the chunk after them, which comes back with the rest.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn head(s: u32, data: &[u8]) -> Option<(__m128i, &[u8])> {
    let first = data.first_chunk::<16>()?;
    let r = data.len() % 16;
    let (next, rest) = data[r..].split_first_chunk::<16>()?;
    // The 16 bytes from 32 - r on are ones from r on.
    let mask = load128(TAIL[32 - r..].first_chunk::<16>()?);
    let f = _mm_xor_si128(_mm_andnot_si128(mask, load128(first)), _mm_cvtsi32_si128(s as i32));
    let [lo, hi] = KR[r];
    Some((_mm_xor_si128(fold(f, _mm_set_epi64x(hi as i64, lo as i64)), load128(next)), rest))
}

simd_fn! { Pclmul = "pclmulqdq,sse4.1";
/// Continues the CRC state `s`.
pub(super) fn crc_sse(s: u32, data: &[u8]) -> u32 {
    let Some((mut x, mut rest)) = head(s, data) else { return short(s, data) };
    let k16 = load128(&K16);
    // A loop whose length the compiler can't work out, so that it doesn't unroll it
    while rest.len() % 64 != 0 && let Some((c, r)) = rest.split_first_chunk::<16>() {
        x = _mm_xor_si128(fold(x, k16), load128(c));
        rest = r;
    }
    let (groups, _) = rest.as_chunks::<64>();
    let x = match groups.split_first() {
        None => last(x),
        Some((g, groups)) => {
            let g = g.as_chunks::<16>().0;
            let mut a = [_mm_xor_si128(fold(x, k16), load128(&g[0])), load128(&g[1]), load128(&g[2]), load128(&g[3])];
            let k64 = load128(&K64);
            for g in groups {
                for (a, c) in a.iter_mut().zip(g.as_chunks::<16>().0) {
                    *a = _mm_xor_si128(fold(*a, k64), load128(c));
                }
            }
            let x = _mm_xor_si128(fold(a[0], load128(&K56)), fold(a[1], load128(&K40)));
            _mm_xor_si128(_mm_xor_si128(x, fold(a[2], load128(&K24))), last(a[3]))
        }
    };
    barrett(x)
} }

/// `fold` for each half of a 32-byte vector
#[target_feature(enable = "avx2,vpclmulqdq")]
#[inline]
fn fold256(x: __m256i, k: __m256i) -> __m256i {
    _mm256_xor_si256(_mm256_clmulepi64_epi128::<0x00>(x, k), _mm256_clmulepi64_epi128::<0x11>(x, k))
}

/// The keys `k` for both halves
#[target_feature(enable = "avx2")]
#[inline]
fn keys256(k: &[u64; 2]) -> __m256i {
    _mm256_broadcastsi128_si256(load128(k))
}

/// The CRC state from the last 32 bytes of a message, with everything before them folded in
#[target_feature(enable = "avx2,vpclmulqdq,pclmulqdq,sse4.1")]
#[inline]
fn reduce256(y: __m256i) -> u32 {
    const KEYS: [[u64; 2]; 2] = [K24, K8];
    let y = fold256(y, load256(&KEYS));
    barrett(_mm_xor_si128(_mm256_castsi256_si128(y), _mm256_extracti128_si256::<1>(y)))
}

simd_fn! { Vpclmul = "avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues the CRC state `s`.
pub(super) fn crc_avx2(s: u32, data: &[u8]) -> u32 {
    let Some((mut x, mut rest)) = head(s, data) else { return short(s, data) };
    // One more chunk for an even number
    if rest.len() % 32 != 0 && let Some((c, r)) = rest.split_first_chunk::<16>() {
        x = _mm_xor_si128(fold(x, load128(&K16)), load128(c));
        rest = r;
    }
    if rest.is_empty() {
        return barrett(last(x));
    }
    let mut y = _mm256_inserti128_si256::<1>(_mm256_setzero_si256(), x);
    let k32 = keys256(&K32);
    while rest.len() % 128 != 0 && let Some((c, r)) = rest.split_first_chunk::<32>() {
        y = _mm256_xor_si256(fold256(y, k32), load256(c));
        rest = r;
    }
    let (groups, _) = rest.as_chunks::<128>();
    if let Some((g, groups)) = groups.split_first() {
        let g = g.as_chunks::<32>().0;
        let mut a = [_mm256_xor_si256(fold256(y, k32), load256(&g[0])), load256(&g[1]), load256(&g[2]), load256(&g[3])];
        let k128 = keys256(&K128);
        for g in groups {
            for (a, c) in a.iter_mut().zip(g.as_chunks::<32>().0) {
                *a = _mm256_xor_si256(fold256(*a, k128), load256(c));
            }
        }
        let z = _mm256_xor_si256(fold256(a[0], keys256(&K96)), fold256(a[1], keys256(&K64)));
        y = _mm256_xor_si256(z, _mm256_xor_si256(fold256(a[2], k32), a[3]));
    }
    reduce256(y)
} }

/// a ^ b ^ c
#[target_feature(enable = "avx512f")]
#[inline]
fn xor3(a: __m512i, b: __m512i, c: __m512i) -> __m512i {
    _mm512_ternarylogic_epi64::<0x96>(a, b, c)
}

/// `fold` for each quarter of a 64-byte vector, and `c` on top
#[target_feature(enable = "avx512f,vpclmulqdq")]
#[inline]
fn fold512(x: __m512i, k: __m512i, c: __m512i) -> __m512i {
    xor3(_mm512_clmulepi64_epi128::<0x00>(x, k), _mm512_clmulepi64_epi128::<0x11>(x, k), c)
}

/// The keys `k` for all four quarters
#[target_feature(enable = "avx512f")]
#[inline]
fn keys512(k: &[u64; 2]) -> __m512i {
    _mm512_broadcast_i32x4(load128(k))
}

/// The CRC state from the last 64 bytes of a message, with everything before them folded in
#[target_feature(enable = "avx512f,avx512vl,vpclmulqdq,pclmulqdq,sse4.1")]
#[inline]
fn reduce512(z: __m512i) -> u32 {
    const KEYS: [[u64; 2]; 4] = [K56, K40, K24, K8];
    let z = fold512(z, load512(&KEYS), _mm512_setzero_si512());
    let y = _mm256_xor_si256(_mm512_castsi512_si256(z), _mm512_extracti64x4_epi64::<1>(z));
    barrett(_mm_xor_si128(_mm256_castsi256_si128(y), _mm256_extracti128_si256::<1>(y)))
}

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues the CRC state `s`.
pub(super) fn crc_avx512(s: u32, data: &[u8]) -> u32 {
    let n = data.len();
    // What is left of the state after `r` bytes, if they are fewer than four
    let left = |r: usize| ((s as u64) >> (8 * r.min(4))) as u32;
    let state = _mm_cvtsi32_si128(s as i32);
    if n <= 16 {
        let at = n as isize - 16;
        let x = _mm_xor_si128(window128(data, at), _mm_maskz_expand_epi8(inside(n, at, 16) as u16, state));
        return barrett(last(x)) ^ left(n);
    }
    // The first 1 to 64 bytes, at the end of a vector, with the state on the first four of them
    let r = (n - 1) % 64 + 1;
    let at = r as isize - 64;
    let f = _mm512_maskz_expand_epi8(inside(n, at, 64), _mm512_zextsi128_si512(state));
    let f = _mm512_xor_si512(window512(data, at), f);
    let Some((next, mut rest)) = data[r..].split_first_chunk::<64>() else { return reduce512(f) };
    let k64 = keys512(&K64);
    let left = _mm512_zextsi128_si512(_mm_cvtsi32_si128(left(r) as i32));
    let mut x = fold512(f, k64, _mm512_xor_si512(load512(next), left));
    while rest.len() % 256 != 0 && let Some((c, r)) = rest.split_first_chunk::<64>() {
        x = fold512(x, k64, load512(c));
        rest = r;
    }
    let (groups, _) = rest.as_chunks::<256>();
    if let Some((g, groups)) = groups.split_first() {
        let g = g.as_chunks::<64>().0;
        let mut a = [fold512(x, k64, load512(&g[0])), load512(&g[1]), load512(&g[2]), load512(&g[3])];
        let k256 = keys512(&K256);
        for g in groups {
            for (a, c) in a.iter_mut().zip(g.as_chunks::<64>().0) {
                *a = fold512(*a, k256, load512(c));
            }
        }
        x = fold512(a[0], keys512(&K192), fold512(a[1], keys512(&K128), fold512(a[2], k64, a[3])));
    }
    reduce512(x)
} }
