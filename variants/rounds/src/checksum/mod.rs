//! CRC-32 (gzip) and Adler-32 (zlib)
use crate::Format;

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod adler_arm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod adler_x86;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod crc_arm;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod crc_x86;
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
mod keys;
mod plain;
#[cfg(test)]
mod tests;

/// The weights 64 down to 1 of the bytes in 64, for Adler-32, the last 32 or 16 of them for vectors of that size
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
static WEIGHTS: [u8; 64] = {
    let mut t = [0; 64];
    let mut i = 0;
    while i < 64 {
        t[i] = 64 - i as u8;
        i += 1;
    }
    t
};

/// 32 bytes of zeros and 32 of ones: the 32 bytes from `n` on keep the last `n` bytes of a vector of 32, and the 16
/// bytes from `16 + n` on the last `n` of a vector of 16.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
static TAIL: [u8; 64] = {
    let mut t = [0; 64];
    let mut i = 32;
    while i < 64 {
        t[i] = 0xff;
        i += 1;
    }
    t
};

/// Continues a CRC-32. The first `crc` is 0.
pub fn crc32(crc: u32, data: &[u8]) -> u32 {
    !crc_update(!crc, data)
}

/// Continues the CRC state (the complement of the CRC) with the best code for the CPU.
fn crc_update(s: u32, data: &[u8]) -> u32 {
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    {
        use crate::cpu::{Crc, Features, Pmull};
        let f = Features::now();
        if let Some(cpu) = Pmull::of(f) {
            return crc_arm::crc_pmull(cpu, s, data);
        }
        if let Some(cpu) = Crc::of(f) {
            return crc_arm::crc_crc32(cpu, s, data);
        }
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use crate::cpu::{Avx512, Features, Pclmul, Vpclmul};
        let f = Features::now();
        if let Some(cpu) = Avx512::of(f) {
            return crc_x86::crc_avx512(cpu, s, data);
        }
        if let Some(cpu) = Vpclmul::of(f) {
            return crc_x86::crc_avx2(cpu, s, data);
        }
        if let Some(cpu) = Pclmul::of(f) {
            return crc_x86::crc_sse(cpu, s, data);
        }
    }
    plain::crc(s, data)
}

/// Continues an Adler-32. The first `adler` is 1.
#[allow(unreachable_code)] // The plain code is for all other CPUs.
pub fn adler32(adler: u32, data: &[u8]) -> u32 {
    if data.len() < 16 {
        return plain::adler_short(adler, data);
    }
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    {
        use crate::cpu::{Dotprod, Neon};
        if let Some(cpu) = Dotprod::get() {
            return adler_arm::adler_dotprod(cpu, adler, data);
        }
        return adler_arm::adler_neon(Neon::get(), adler, data);
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use crate::cpu::{Avx2, Avx512, Features, Sse2, Vnni};
        let (mut adler, mut data) = (adler, data);
        // A long input goes on from a multiple of 64 bytes, so that no load takes two cache lines.
        if data.len() > 1 << 16 {
            let (head, rest) = data.split_at(data.as_ptr().align_offset(64).min(63));
            adler = adler_x86::adler_sse2(Sse2::get(), adler, head);
            data = rest;
        }
        let f = Features::now();
        if let Some(cpu) = Avx512::of(f) {
            return adler_x86::adler_avx512(cpu, adler, data);
        }
        if let Some(cpu) = Avx2::of(f) {
            if data.len() > 256
                && let Some(cpu) = Vnni::of(f)
            {
                return adler_x86::adler_vnni(cpu, adler, data);
            }
            return adler_x86::adler_avx2(cpu, adler, data);
        }
        return adler_x86::adler_sse2(Sse2::get(), adler, data);
    }
    plain::adler(adler, data)
}

/// The checksum that a format ends with
pub(crate) fn checksum(format: Format, data: &[u8]) -> u32 {
    match format {
        Format::Raw => 0,
        Format::Zlib => adler32(1, data),
        Format::Gzip => crc32(0, data),
    }
}
