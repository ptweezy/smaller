//! CRC-32 and Adler-32 without SIMD, for CPUs that have none of the instructions that the other modules use
use crate::common::load32;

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

/// The CRC of the word `u` from the state 0
#[inline(always)]
fn word(u: u32) -> u32 {
    let mut c = 0;
    for (j, t) in NIBBLES.iter().enumerate() {
        c ^= t[(u >> (4 * j) & 15) as usize];
    }
    c
}

/// Continues the CRC state `s` (the complement of the CRC-32) four bytes at a time.
#[inline(never)]
pub(super) fn words(mut s: u32, data: &[u8]) -> u32 {
    let (words, rest) = data.as_chunks::<4>();
    for w in words {
        s = word(s ^ u32::from_le_bytes(*w));
    }
    bytes(s, rest)
}

/// Continues the CRC state with up to three bytes in one step: the bytes that move out of the state are like the low
/// bytes of a word whose other bytes have already moved out.
#[inline(always)]
fn bytes(s: u32, rest: &[u8]) -> u32 {
    debug_assert!(rest.len() < 4);
    let n = rest.len();
    let Some(&first) = rest.first() else { return s };
    let u = s ^ (first as u32 | (rest[n / 2] as u32) << (8 * (n / 2)) | (rest[n - 1] as u32) << (8 * (n - 1)));
    u >> (8 * n & 31) ^ word(u << (32 - 8 * n & 31))
}

/// The shortest input for [`fold`]: it needs one word more than it leaves.
const FOLD_MIN: usize = 48;

/// Continues the CRC state `s`.
pub(super) fn crc(s: u32, data: &[u8]) -> u32 {
    if data.len() >= FOLD_MIN { fold(s, data) } else { words(s, data) }
}

/// The words of the folding: as wide as the registers, so that CPUs with 32 of them don't need two for each
#[cfg(target_pointer_width = "64")]
type Word = u64;
#[cfg(not(target_pointer_width = "64"))]
type Word = u32;
const BITS: usize = Word::BITS as usize;
const BYTES: usize = BITS / 8;
/// The folded words before the current one that it can get bits from
const DEPTH: usize = 300 / BITS + 1;

/// What a word gets from the folded words before it, `h[0]` the last
///
/// x^300 + x^155 + x^117 + x^89 + 1 is a multiple of P. Adding it to the message at the right place clears one bit and
/// flips the bits 145, 183, 211 and 300 places later, and leaves the CRC as it is. Bit `j` of a word is bit
/// `BITS w + j` of the message, so with 64-bit words a bit 145 = 2 · 64 + 17 places later is 17 bits higher in the
/// word two places later, or 47 bits lower in the word three places later.
#[inline(always)]
fn carry(h: &[Word; DEPTH]) -> Word {
    let mut x = 0;
    for d in [145, 183, 211, 300] {
        let (q, r) = (d / BITS, d % BITS);
        x ^= h[q - 1] << r ^ h[q] >> (BITS - r);
    }
    x
}

/// Moves all bits of the message but its last `DEPTH` words (and the bytes after them) forward with [`carry`], so that
/// only those are left for the tables. `data` has at least `DEPTH + 1` words.
#[inline(never)]
fn fold(s: u32, data: &[u8]) -> u32 {
    let (message, rest) = data.as_chunks::<BYTES>();
    let keep = message.len().saturating_sub(DEPTH);
    let mut h = [0; DEPTH];
    // The state goes into the first word of the message.
    let mut first = s as Word;
    let mut out = [[0; BYTES]; DEPTH];
    for (i, x) in message.iter().enumerate() {
        let next = Word::from_le_bytes(*x) ^ first ^ carry(&h);
        first = 0;
        // The last words take what the words before them carry, but carry nothing themselves.
        let carries = match out.get_mut(i.wrapping_sub(keep)) {
            Some(o) => {
                *o = next.to_le_bytes();
                0
            }
            None => next,
        };
        h.rotate_right(1);
        h[0] = carries;
    }
    words(words(0, out.as_flattened()), rest)
}

/// The modulus of Adler-32
pub(super) const MOD: u32 = 65521;
/// Bytes per chunk, a multiple of 64: after 5552 bytes or fewer, neither sum can have overflowed from any start below
/// 65536, as 255 n (n + 1) / 2 + (n + 1) · 65535 < 2^32 holds up to n = 5552.
pub(super) const CHUNK: usize = 5504;

/// The even or the odd bytes of a word in 16-bit lanes
const LANES: u64 = 0x00ff_00ff_00ff_00ff;
/// Multiplying by `ONES` adds all lanes into the top one; by `EVEN` and `ODD` with the weights 8 - j of the bytes j in
/// these lanes, the first lane with the largest.
const ONES: u64 = 0x0001_0001_0001_0001;
const EVEN: u64 = 0x0008_0006_0004_0002;
const ODD: u64 = 0x0007_0005_0003_0001;

/// Continues the sums with up to eight words: a gets the sum of the bytes x_i, b n a and the sum of (n - i) x_i. The
/// bytes of the words add up in lanes, `q` adds up the lanes before each word, and the weights within a word come
/// from multiplications at the end. No lane can reach 2^16 with eight words or fewer.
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
#[inline(always)]
pub(super) fn small(data: &[u8]) -> u64 {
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

/// Continues an Adler-32.
pub(super) fn adler(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    let (words, rest) = data.as_chunks::<8>();
    for chunk in words.chunks(CHUNK / 8) {
        for block in chunk.chunks(8) {
            sums(&mut a, &mut b, block);
        }
        a %= MOD;
        b %= MOD;
    }
    last(&mut a, &mut b, data, rest.len());
    b % MOD << 16 | a % MOD
}
