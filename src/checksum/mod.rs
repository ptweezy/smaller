//! CRC-32 (gzip) and Adler-32 (zlib)
use crate::Format;

const fn crc32_tables() -> [[u32; 256]; 8] {
    let mut t = [[0; 256]; 8];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = c >> 1 ^ (c & 1) * 0xedb8_8320;
            bit += 1;
        }
        t[0][i] = c;
        i += 1;
    }
    let mut k = 1;
    while k < 8 {
        i = 0;
        while i < 256 {
            t[k][i] = t[k - 1][i] >> 8 ^ t[0][(t[k - 1][i] & 0xff) as usize];
            i += 1;
        }
        k += 1;
    }
    t
}
static CRC32: [[u32; 256]; 8] = crc32_tables();

/// Continues a CRC-32. The first `crc` is 0.
pub fn crc32(crc: u32, data: &[u8]) -> u32 {
    let mut c = !crc;
    let (chunks, rest) = data.as_chunks::<8>();
    for chunk in chunks {
        let v = u64::from_le_bytes(*chunk) ^ c as u64;
        c = 0;
        for (k, table) in CRC32.iter().rev().enumerate() {
            c ^= table[(v >> (8 * k) & 0xff) as usize];
        }
    }
    for b in rest {
        c = c >> 8 ^ CRC32[0][((c as u8) ^ b) as usize];
    }
    !c
}

/// Continues an Adler-32. The first `adler` is 1.
pub fn adler32(adler: u32, data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);

    // the most bytes before the 32-bit sums can overflow
    for chunk in data.chunks(5552) {
        for &v in chunk {
            a += v as u32;
            b += a;
        }
        a %= MOD;
        b %= MOD;
    }
    b << 16 | a
}

/// The checksum that a format ends with
pub(crate) fn checksum(format: Format, data: &[u8]) -> u32 {
    match format {
        Format::Raw => 0,
        Format::Zlib => adler32(1, data),
        Format::Gzip => crc32(0, data),
    }
}
