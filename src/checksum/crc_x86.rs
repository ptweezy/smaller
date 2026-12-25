//! CRC-32 with carry-less multiplication on x86: PCLMULQDQ on 16 bytes at a time, VPCLMULQDQ on 32 or 64
//!
//! In all three versions, the bytes before the first point from which a whole number of vectors is left go into a
//! first vector, with the state on their first four bytes. With SSE and AVX-512, single vectors are then folded onto
//! the next until a multiple of four is left, and four at a time after that. With AVX2, eight chunks are folded at a
//! time, and the chunks after the last group of eight move all eight sums once more. Short inputs move all their chunks
//! or vectors onto the last at once instead, so that none waits for another. In the end everything is folded onto the
//! last eight bytes, which leaves 96 bits for Barrett's reduction.
use super::keys::{self, MU, P};
use super::{TAIL, WEIGHTS};
use crate::common::{load32, load64};
use crate::mem::{last128, last512, load128, load256, load512};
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

/// `KN[7 - d]` moves a chunk by `16 d` bytes for d from 1 to 7, so that the keys for `d` and `d - 1` are next to each
/// other, in the order of the chunks that they move. The zeros after them move nothing.
static KN: [[u64; 2]; 14] = {
    let mut t = [[0; 2]; 14];
    let mut i = 0;
    while i < 7 {
        t[i] = k(16 * (7 - i) as i64);
        i += 1;
    }
    t
};

/// The keys that move a chunk by `d` chunks, from 1 to 7
fn key(d: usize) -> &'static [u64; 2] {
    debug_assert!((1..8).contains(&d));
    &KN[7 - d.min(7)]
}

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

/// Continues the CRC state `s` with fewer than 16 bytes, which are put at the end of a chunk. The state goes onto the
/// first four bytes; if there are fewer, the rest of it stays. Eight bytes or fewer are already the 64 bits that
/// `barrett` takes, with nothing to move onto them.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline(never)]
fn short(s: u32, data: &[u8]) -> u32 {
    let n = data.len();
    debug_assert!(n < 16);
    if n > 8 {
        let m = load64(data, 0) as u128 | (load64(data, n - 8) as u128) << (8 * n - 64);
        let x = (m ^ s as u128) << (128 - 8 * n);
        return barrett(last(_mm_set_epi64x((x >> 64) as i64, x as i64)));
    }
    let m = if n >= 4 {
        load32(data, 0) as u64 | (load32(data, n - 4) as u64) << (8 * n - 32)
    } else if let Some(&first) = data.first() {
        (first as u32 | (data[n / 2] as u32) << (8 * (n / 2)) | (data[n - 1] as u32) << (8 * (n - 1))) as u64
    } else {
        return s;
    };
    barrett(_mm_cvtsi64_si128(((m ^ s as u64) << (64 - 8 * n)) as i64)) ^ ((s as u64) >> (8 * n.min(4))) as u32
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

/// The first 1 to 16 bytes of a message of 16 bytes or more, at the end of a chunk with the state on their first four
/// bytes; what is left of the state after them, if they are fewer than four; and the chunks after them.
#[target_feature(enable = "pclmulqdq,sse4.1")]
#[inline]
fn first(s: u32, data: &[u8]) -> Option<(__m128i, __m128i, &[[u8; 16]])> {
    let f = data.first_chunk::<16>()?;
    let r = (data.len() - 1) % 16 + 1;
    // Byte i of the chunk takes byte i + r - 16, or none where that is negative.
    let at = _mm_sub_epi8(_mm_set1_epi8(r as i8), load128(WEIGHTS[48..].first_chunk::<16>()?));
    let x = _mm_shuffle_epi8(_mm_xor_si128(load128(f), _mm_cvtsi32_si128(s as i32)), at);
    let left = _mm_cvtsi32_si128(((s as u64) >> (8 * r.min(4))) as i32);
    Some((x, left, data[r..].as_chunks::<16>().0))
}

/// The first chunk `x`, the state that is left for the chunk after it, and the 2 to 6 chunks after that, all moved onto
/// the last at once. The keys of `x` and of the chunks after it are those of `KN` from `7 - m` on, in their order, which
/// ends with zeros from the last chunk on. The chunks after `x` go in three vectors of two, whatever their number is,
/// so that no branch depends on it: those that would reach past the end take the last two chunks, with zeros for keys.
#[target_feature(enable = "avx2,vpclmulqdq,pclmulqdq,sse4.1")]
#[inline]
fn onto_last(x: __m128i, left: __m128i, chunks: &[[u8; 16]]) -> __m128i {
    debug_assert!((2..7).contains(&chunks.len()));
    let Some((last, m2)) = chunks.last().zip(chunks.len().checked_sub(2)) else { return x };
    let keys = &KN[5 - m2.min(5)..];
    let Some(k) = keys.first() else { return x };
    let y = _mm_xor_si128(fold(x, load128(k)), load128(last));
    let (mut left, mut z) = (_mm256_zextsi128_si256(left), _mm256_setzero_si256());
    for p in 0..3 {
        let c = chunks[(2 * p).min(m2)..].first_chunk::<2>().unwrap_or(&[[0; 16]; 2]);
        let k = keys[1 + 2 * p..].first_chunk::<2>().unwrap_or(&[[0; 2]; 2]);
        z = _mm256_xor_si256(z, fold256(_mm256_xor_si256(load256(c), left), load256(k)));
        left = _mm256_setzero_si256();
    }
    _mm_xor_si128(y, _mm_xor_si128(_mm256_castsi256_si128(z), _mm256_extracti128_si256::<1>(z)))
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
/// Continues the CRC state `s`. From eight chunks on, they are folded in groups of eight, and the chunks after the
/// last whole group are the last of the last eight chunks: all sums move over them, and take them.
pub(super) fn crc_avx2(s: u32, data: &[u8]) -> u32 {
    let Some((x, left, chunks)) = first(s, data) else { return short(s, data) };
    match chunks {
        [] => return barrett(last(x)),
        [c] => return barrett(last(_mm_xor_si128(fold(x, load128(&K16)), _mm_xor_si128(load128(c), left)))),
        _ if chunks.len() < 7 => return barrett(last(onto_last(x, left, chunks))),
        _ => {}
    }
    // The first group: x and the seven chunks after it
    let (c, more) = chunks.split_at(7);
    let (c0, c) = (_mm_xor_si128(load128(&c[0]), left), c[1..].as_chunks::<2>().0);
    let mut a = [_mm256_set_m128i(c0, x), load256(&c[0]), load256(&c[1]), load256(&c[2])];
    let (groups, tail) = more.as_chunks::<8>();
    let k128 = keys256(&K128);
    for g in groups {
        for (a, c) in a.iter_mut().zip(g.as_chunks::<2>().0) {
            *a = _mm256_xor_si256(fold256(*a, k128), load256(c));
        }
    }
    let r = tail.len();
    if let Some(last) = chunks.last_chunk::<8>()
        && r != 0
    {
        let k = keys256(key(r));
        for (j, (a, c)) in a.iter_mut().zip(last.as_chunks::<2>().0).enumerate() {
            // The last bytes of the vector that belong to the last r chunks
            let keep = (32 * j + 16 * r).saturating_sub(96).min(32);
            let m = load256(TAIL[keep..].first_chunk::<32>().unwrap_or(&[0; 32]));
            *a = _mm256_xor_si256(fold256(*a, k), _mm256_and_si256(load256(c), m));
        }
    }
    let z = _mm256_xor_si256(fold256(a[0], keys256(&K96)), fold256(a[1], keys256(&K64)));
    reduce256(_mm256_xor_si256(z, _mm256_xor_si256(fold256(a[2], keys256(&K32)), a[3])))
} }

/// `KZ[d]` moves a vector of 64 bytes by `d + 1` vectors.
static KZ: [[u64; 2]; 4] = [K64, K128, K192, K256];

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
    // The other three chunks come out at once, so that the XORs wait for one extraction only.
    let x = _mm_ternarylogic_epi64::<0x96>(
        _mm512_castsi512_si128(z),
        _mm512_extracti32x4_epi32::<1>(z),
        _mm512_extracti32x4_epi32::<2>(z),
    );
    barrett(_mm_xor_si128(x, _mm512_extracti32x4_epi32::<3>(z)))
}

simd_fn! { Avx512 = "avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni,avx2,vpclmulqdq,pclmulqdq,sse4.1,bmi1,bmi2,lzcnt,popcnt";
/// Continues the CRC state `s`.
pub(super) fn crc_avx512(s: u32, data: &[u8]) -> u32 {
    let n = data.len();
    // What is left of the state after `r` bytes, if they are fewer than four
    let left = |r: usize| ((s as u64) >> (8 * r.min(4))) as u32;
    let state = _mm_cvtsi32_si128(s as i32);
    // Byte i of a vector of the last `r` bytes of 64 takes byte i + r - 64.
    let at = |r: usize| _mm512_sub_epi8(_mm512_set1_epi8(r as i8), load512(&WEIGHTS));
    // As in `short`
    if n <= 8 {
        // The bytes of the state that would go past the first eight are those of `left`.
        let x = _mm_move_epi64(_mm_shuffle_epi8(state, _mm512_castsi512_si128(at(n + 56))));
        return barrett(_mm_xor_si128(_mm_srli_si128::<8>(last128(data)), x)) ^ left(n);
    }
    if n <= 16 {
        let x = _mm_shuffle_epi8(state, _mm512_castsi512_si128(at(n + 48)));
        return barrett(last(_mm_xor_si128(last128(data), x)));
    }
    // The first 1 to 64 bytes, at the end of a vector, with the state on the first four of them. The shuffle works in
    // each quarter of the vector, so the mask keeps it to those four.
    let r = (n - 1) % 64 + 1;
    let f = _mm512_maskz_shuffle_epi8(0xf << (64 - r), _mm512_broadcast_i32x4(state), at(r));
    let f = _mm512_xor_si512(last512(&data[..r]), f);
    let left = _mm512_castsi128_si512(_mm_cvtsi32_si128(left(r) as i32));
    let vectors = data[r..].as_chunks::<64>().0;
    let k64 = keys512(&K64);
    let x = match vectors.len() {
        0 => f,
        // Up to four vectors after the first: all move onto the last at once, so that none waits for another. What is
        // left of the state goes onto the first of them.
        m @ 1..=4 => {
            let v = |i: usize| {
                let v = load512(&vectors[i]);
                if i == 0 { _mm512_xor_si512(v, left) } else { v }
            };
            let mut x = fold512(f, keys512(&KZ[m - 1 & 3]), v(m - 1));
            for i in 0..m - 1 {
                x = fold512(v(i), keys512(&KZ[m - 2 - i & 3]), x);
            }
            x
        }
        _ => {
            let (next, mut rest) = (&vectors[0], vectors[1..].as_flattened());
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
            x
        }
    };
    reduce512(x)
} }
