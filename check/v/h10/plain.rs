//! CRC-32 and Adler-32 without SIMD, for CPUs that have none of the instructions that the other modules use
#![cfg_attr(
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"),
    allow(dead_code) // see `crc_small`
)]

use crate::common::no_unrolling;

/// The CRC-32 polynomial x^32 + x^26 + x^23 + ... + 1, reflected: bit 31 - k stands for x^k, so that bit 0 of the first
/// byte is the highest power, as gzip sends it. x^32 itself is left out.
pub(super) const POLY: u32 = 0xedb8_8320;

/// `NIBBLES[j][v]` is the CRC from the state 0 of the word that has `v` in bits 4 j to 4 j + 3: that word times x^32
/// mod P, one bit at a time. All eight together take a word in one step, the last two a byte. Tables for each byte
/// would need four lookups instead of eight, but eight times the size.
static NIBBLES: [[u32; 16]; 8] = {
    let mut t = [[0; 16]; 8];
    let mut j = 0;
    while j < 8 {
        let mut v = 0;
        while v < 16 {
            let mut c = (v as u32) << (4 * j);
            let mut bit = 0;
            while bit < 32 {
                c = c >> 1 ^ (c & 1) * POLY;
                bit += 1;
            }
            t[j][v] = c;
            v += 1;
        }
        j += 1;
    }
    t
};

/// Continues the CRC state `s` (the complement of the CRC-32) one byte at a time. For up to three of them, nothing is faster.
#[inline(always)]
pub(super) fn bytes(mut s: u32, data: &[u8]) -> u32 {
    for &b in data {
        let u = (s ^ b as u32) as usize;
        s = s >> 8 ^ NIBBLES[6][u & 15] ^ NIBBLES[7][u >> 4 & 15];
        no_unrolling();
    }
    s
}

/// Continues the CRC state `s` four bytes at a time.
#[inline(never)]
pub(super) fn words(mut s: u32, data: &[u8]) -> u32 {
    let (words, rest) = data.as_chunks::<4>();
    for w in words {
        let u = s ^ u32::from_le_bytes(*w);
        s = 0;
        for (j, t) in NIBBLES.iter().enumerate() {
            s ^= t[(u >> (4 * j) & 15) as usize];
        }
    }
    bytes(s, rest)
}

/// The shortest input for [`fold`]: it needs one word more than it keeps.
const FOLD_MIN: usize = 48;
/// The shortest input for [`far`]
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const FAR_MIN: usize = 1024;

/// Continues the CRC state `s`.
pub(super) fn crc(s: u32, data: &[u8]) -> u32 {
    match data.len() {
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        FAR_MIN.. => far::far(s, data),
        FOLD_MIN.. => fold(s, data),
        _ => words(s, data),
    }
}

/// Continues the CRC state `s` four bits at a time. This is all that 64-bit ARM has besides the CRC32 instructions, since
/// hardly any of these CPUs lacks them: X-Gene 1, and those of iPhones up to the 6s.
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
pub(super) fn crc_small(mut s: u32, data: &[u8]) -> u32 {
    /// The CRC from the state 0 of the last four bits of a message
    static LAST: [u32; 16] = NIBBLES[7];
    for &b in data {
        s ^= b as u32;
        s = s >> 4 ^ LAST[(s & 15) as usize];
        s = s >> 4 ^ LAST[(s & 15) as usize];
    }
    s
}

/// What a 64-bit word gets from the folded words five, four, three and two places before it.
///
/// x^300 + x^155 + x^117 + x^89 + 1 is a multiple of P. Adding it to the message at the right place clears one bit and
/// flips the bits 145, 183, 211 and 300 places later, and leaves the CRC as it is. Bit `j` of a word is bit
/// `64 w + j` of the message, so a bit 145 = 2 · 64 + 17 places later is 17 bits higher in the word two places later,
/// or 47 bits lower in the word three places later.
#[inline(always)]
fn carry(w5: u64, w4: u64, w3: u64, w2: u64) -> u64 {
    w2 << 17 ^ w3 >> 47 // 145
        ^ w2 << 55 ^ w3 >> 9 // 183
        ^ w3 << 19 ^ w4 >> 45 // 211
        ^ w4 << 44 ^ w5 >> 20 // 300
}

/// Moves all bits of the message but its last five words (and the bytes after them) forward with [`carry`], so that only
/// those are left for the tables.
#[inline(never)]
fn fold(s: u32, data: &[u8]) -> u32 {
    let (message, rest) = data.as_chunks::<8>();
    let keep = message.len().saturating_sub(5);
    // The last five folded words, oldest first. The state goes into the first word of the message.
    let [mut a, mut b, mut c, mut d, mut e] = [0; 5];
    let mut first = s as u64;
    let mut out = [[0; 8]; 5];
    for (i, x) in message.iter().enumerate() {
        let next = u64::from_le_bytes(*x) ^ first ^ carry(a, b, c, d);
        first = 0;
        // The last five words take what the words before them carry, but carry nothing themselves.
        let carries = match out.get_mut(i.wrapping_sub(keep)) {
            Some(o) => {
                *o = next.to_le_bytes();
                0
            }
            None => next,
        };
        [a, b, c, d, e] = [b, c, d, e, carries];
    }
    words(words(0, out.as_flattened()), rest)
}

/// Hardly any of these CPUs has to use this module, so they do without the fastest way for long inputs.
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
mod far {
    use super::{fold, words};

    /// The distances of `carry`. The same with x^8 for x is a multiple of P as well, for whole bytes.
    const TAPS: [usize; 4] = [145, 183, 211, 300];

    /// The words of [`far`]: as wide as the registers, so that CPUs with 32-bit ones don't need two for each
    #[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
    type Word = u64;
    #[cfg(not(any(target_pointer_width = "64", target_family = "wasm")))]
    type Word = u32;
    const BYTES: usize = Word::BITS as usize / 8;

    /// The bytes that [`far`] keeps for [`fold`]: as many as the farthest tap, in whole words
    const KEEP: usize = 300usize.div_ceil(BYTES) * BYTES;
    /// The words that [`far`] folds before it moves the last `KEEP` bytes to the start of its buffer
    const BLOCK: usize = 128;

    /// Like [`fold`], but with the taps of x^2400 + x^1240 + x^936 + x^712 + 1, the multiple of P from x^8 for x. They are
    /// whole bytes apart, so that loads from the folded bytes before a word need no shifts. They are kept in a buffer.
    #[inline(never)]
    pub(super) fn far(s: u32, data: &[u8]) -> u32 {
        let (message, rest) = data.as_chunks::<BYTES>();
        let Some((folded, kept)) = message.split_last_chunk::<{ KEEP / BYTES }>() else { return fold(s, data) };
        let mut h = [0u8; KEEP + BLOCK * BYTES];
        // The state goes into the first word of the message, which is the only one that takes these bytes.
        h[KEEP - 300..][..4].copy_from_slice(&s.to_le_bytes());
        let tap = |h: &[u8; KEEP + BLOCK * BYTES], p: usize| {
            TAPS.map(|d| Word::from_le_bytes(*h[p - d..].first_chunk().unwrap())).into_iter().fold(0, |a, b| a ^ b)
        };
        for block in folded.chunks(BLOCK) {
            for (t, x) in (0..BLOCK).zip(block) {
                let p = KEEP + BYTES * t;
                let w = Word::from_le_bytes(*x) ^ tap(&h, p);
                h[p..][..BYTES].copy_from_slice(&w.to_le_bytes());
            }
            let end = KEEP + BYTES * block.len();
            h.copy_within(end - KEEP..end, 0);
        }
        // The kept words carry nothing, as in `fold`.
        let mut out = [[0; BYTES]; KEEP / BYTES];
        for (t, (x, o)) in kept.iter().zip(&mut out).enumerate() {
            let p = KEEP + BYTES * t;
            *o = (Word::from_le_bytes(*x) ^ tap(&h, p)).to_le_bytes();
            h[p..][..BYTES].fill(0);
        }
        words(fold(0, out.as_flattened()), rest)
    }
}

/// The modulus of Adler-32
pub(super) const MOD: u32 = 65521;
/// Bytes per chunk, a multiple of 64: after 5552 bytes or fewer, neither sum can have overflowed from any start below
/// 65536, as 255 n (n + 1) / 2 + (n + 1) · 65535 < 2^32 holds up to n = 5552.
pub(super) const CHUNK: usize = 5504;

/// The even or the odd bytes of a word in 16-bit lanes
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
const LANES: u64 = 0x00ff_00ff_00ff_00ff;
/// Multiplying by `ONES` adds all lanes into the top one; by `EVEN` and `ODD` with the weights 8 - j of the bytes j in
/// these lanes, the first lane with the largest.
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
const ONES: u64 = 0x0001_0001_0001_0001;
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
const EVEN: u64 = 0x0008_0006_0004_0002;
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
const ODD: u64 = 0x0007_0005_0003_0001;

/// Continues the sums with up to eight words: a gets the sum of the bytes x_i, b n a and the sum of (n - i) x_i. The
/// bytes of the words add up in lanes, `q` adds up the lanes before each word, and the weights within a word come
/// from multiplications at the end. No lane can reach 2^16 with eight words or fewer.
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
#[inline(always)]
fn sums(a: &mut u32, b: &mut u32, words: &[[u8; 8]]) {
    debug_assert!(words.len() <= 8);
    let (mut even, mut odd, mut q) = (0, 0, 0);
    for w in words {
        let w = u64::from_le_bytes(*w);
        q += even + odd;
        even += w & LANES;
        odd += w >> 8 & LANES;
    }
    let sum = (even + odd).wrapping_mul(ONES) >> 48;
    let inner = (even.wrapping_mul(EVEN) >> 48) + (odd.wrapping_mul(ODD) >> 48);
    let before = q.wrapping_mul(ONES) >> 48;
    *b += 8 * words.len() as u32 * *a + 8 * before as u32 + inner as u32;
    *a += sum as u32;
}

/// Continues the sums with fewer than eight bytes, which are put at the top of a word, so that the weights 8 - j of
/// their places are the right ones.
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
#[inline(always)]
fn last(a: &mut u32, b: &mut u32, data: &[u8], n: usize) {
    debug_assert!(n < 8 && n <= data.len());
    if n == 0 {
        return;
    }
    let w = match data.last_chunk::<8>() {
        Some(&w) => u64::from_le_bytes(w) >> (64 - 8 * n) << (64 - 8 * n),
        None => small(&data[data.len() - n..]) << (64 - 8 * n),
    };
    let (even, odd) = (w & LANES, w >> 8 & LANES);
    *b += n as u32 * *a + ((even.wrapping_mul(EVEN) >> 48) + (odd.wrapping_mul(ODD) >> 48)) as u32;
    *a += ((even + odd).wrapping_mul(ONES) >> 48) as u32;
}

/// The bytes of a slice shorter than a word, as the low bytes of one
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
#[inline(always)]
pub(super) fn small(data: &[u8]) -> u64 {
    use crate::common::load32;
    let n = data.len();
    debug_assert!(n < 8);
    if n >= 4 {
        load32(data, 0) as u64 | (load32(data, n - 4) as u64) << (8 * n - 32)
    } else if let Some(&first) = data.first() {
        (first as u32 | (data[n / 2] as u32) << (8 * (n / 2)) | (data[n - 1] as u32) << (8 * (n - 1))) as u64
    } else {
        0
    }
}

/// Continues an Adler-32 with fewer than 16 bytes. They go at the end of two words, where the weights 16 - j of their
/// places j are the right ones: in the first word, those of [`sums`] and 8 more.
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
#[inline]
pub(super) fn adler_short(adler: u32, data: &[u8]) -> u32 {
    let n = data.len();
    debug_assert!(n < 16);
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    // 2^16 is 15 more than MOD, so that this leaves less than twice MOD of numbers up to 2^22.
    let modulo = |x: u32| {
        let x = (x & 0xffff) + 15 * (x >> 16);
        x.min(x.wrapping_sub(MOD))
    };
    if n < 4 {
        for &x in data {
            a += x as u32;
            b += a;
            no_unrolling();
        }
        return modulo(b) << 16 | modulo(a);
    }
    let (first, last) = match (data.first_chunk::<8>(), data.last_chunk::<8>()) {
        // The bytes of the first word that are in the last one, too, move out of it, and the others to its top. A
        // rotation by 8 n is one by 8 (16 - n) the other way; a shift by 8 (16 - n) would be computed in a byte
        // register, which makes the CPU wait for the last value of the whole register.
        (Some(&f), Some(&l)) => {
            let k = (8 * n & 63) as u32;
            (u64::from_le_bytes(f).rotate_right(k) & !(u64::MAX >> k), u64::from_le_bytes(l))
        }
        _ => (0, small(data) << (8 * (8 - n) & 63)),
    };
    let ones = |v: u64| (v.wrapping_mul(ONES) >> 48) as u32;
    let (even, odd) = ((first & LANES) + (last & LANES), (first >> 8 & LANES) + (last >> 8 & LANES));
    b += n as u32 * a + 8 * ones((first & LANES) + (first >> 8 & LANES));
    b += ((even.wrapping_mul(EVEN) >> 48) + (odd.wrapping_mul(ODD) >> 48)) as u32;
    a += ones(even + odd);
    modulo(b) << 16 | modulo(a)
}

/// Continues an Adler-32. The blocks of eight words have a length that the compiler knows, so that it can unroll the
/// loop over their words, and the words after the last block go through the same function.
#[cfg(any(target_pointer_width = "64", target_family = "wasm"))]
pub(super) fn adler(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let (blocks, rest) = data.as_chunks::<64>();
    for chunk in blocks.chunks(CHUNK / 64) {
        for block in chunk {
            sums(&mut a, &mut b, block.as_chunks::<8>().0);
        }
        a %= MOD;
        b %= MOD;
    }
    let (words, rest) = rest.as_chunks::<8>();
    sums(&mut a, &mut b, words);
    last(&mut a, &mut b, data, rest.len());
    b % MOD << 16 | a % MOD
}

/// The plain Adler-32 for CPUs with 32-bit registers, which would need two for each 64-bit word: the same as above with
/// words of four bytes, sixteen to a block.
#[cfg(not(any(target_pointer_width = "64", target_family = "wasm")))]
mod narrow {
    use super::{CHUNK, MOD};

    /// The even or the odd bytes of a word in 16-bit lanes
    const LANES: u32 = 0x00ff_00ff;

    /// The sums of the bytes in the two lanes of `even` and `odd`, and those times the weights 4 - j of their places j
    #[inline(always)]
    fn weigh(even: u32, odd: u32) -> (u32, u32) {
        let (e0, e1, o0, o1) = (even & 0xffff, even >> 16, odd & 0xffff, odd >> 16);
        (e0 + e1 + o0 + o1, 4 * e0 + 2 * e1 + 3 * o0 + o1)
    }

    /// Continues the sums with up to sixteen words, as the `sums` above does with eight words of eight bytes. No lane
    /// can reach 2^16: those of `q` reach at most 2 · 255 · (1 + 2 + ... + 15) = 61200.
    #[inline(always)]
    fn sums(a: &mut u32, b: &mut u32, words: &[[u8; 4]]) {
        debug_assert!(words.len() <= 16);
        let (mut even, mut odd, mut q) = (0, 0, 0);
        for w in words {
            let w = u32::from_le_bytes(*w);
            q += even + odd;
            even += w & LANES;
            odd += w >> 8 & LANES;
        }
        let (sum, inner) = weigh(even, odd);
        *b += 4 * words.len() as u32 * *a + 4 * ((q & 0xffff) + (q >> 16)) + inner;
        *a += sum;
    }

    /// Continues the sums with the last `n < 4` bytes of `data`, which are put at the top of a word.
    #[inline(always)]
    fn last(a: &mut u32, b: &mut u32, data: &[u8], n: usize) {
        debug_assert!(n < 4 && n <= data.len());
        if n == 0 {
            return;
        }
        let w = match data.last_chunk::<4>() {
            Some(&w) => u32::from_le_bytes(w),
            None => {
                let k = data.len();
                (data[0] as u32 | (data[k / 2] as u32) << (8 * (k / 2)) | (data[k - 1] as u32) << (8 * (k - 1)))
                    << (32 - 8 * k)
            }
        } >> (32 - 8 * n)
            << (32 - 8 * n);
        let (sum, inner) = weigh(w & LANES, w >> 8 & LANES);
        *b += n as u32 * *a + inner;
        *a += sum;
    }

    /// Continues an Adler-32. The blocks of up to sixteen words have a length that the compiler doesn't know, so that
    /// it keeps the loop over their words, which needs fewer registers than the unrolled one.
    pub(in super::super) fn adler(adler: u32, data: &[u8]) -> u32 {
        let (mut a, mut b) = (adler & 0xffff, adler >> 16);
        let (words, rest) = data.as_chunks::<4>();
        for chunk in words.chunks(CHUNK / 4) {
            for block in chunk.chunks(16) {
                sums(&mut a, &mut b, block);
            }
            a %= MOD;
            b %= MOD;
        }
        last(&mut a, &mut b, data, rest.len());
        b % MOD << 16 | a % MOD
    }
}
#[cfg(not(any(target_pointer_width = "64", target_family = "wasm")))]
pub(super) use narrow::{adler, adler as adler_short};
