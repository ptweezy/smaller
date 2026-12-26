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

/// The weights 64 down to 1 of the bytes in 64, for Adler-32, and 64 zeros. The bytes from `64 - r` on are positive up to
/// the first `r`.
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
static WEIGHTS: [u8; 128] = {
    let mut t = [0; 128];
    let mut i = 0;
    while i < 64 {
        t[i] = 64 - i as u8;
        i += 1;
    }
    t
};

/// Continues a CRC-32. The first `crc` is 0.
#[allow(unreachable_code)] // The plain code is for all other CPUs.
pub fn crc32(crc: u32, data: &[u8]) -> u32 {
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    {
        use crate::cpu::{Crc, Features, Pmull};
        let Some(f) = Features::known() else { return first(crc, data, crc32) };
        if let Some(cpu) = Crc::of(f) {
            if data.len() < crc_arm::MIN {
                return crc_arm::crc_crc32(cpu, crc, data);
            }
            if let Some(cpu) = Pmull::of(f) {
                return crc_arm::crc_pmull(cpu, crc, data);
            }
            return crc_arm::crc_crc32(cpu, crc, data);
        }
        core::hint::cold_path();
        // Without them, nobody finds out what the CPU can do.
        #[cfg(any(feature = "std", feature = "libc"))]
        return !plain::bytes(!crc, data);
    }
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use crate::cpu::{Avx512, Features, Pclmul, Vpclmul};
        let Some(f) = Features::known() else { return first(crc, data, crc32) };
        if let Some(cpu) = Avx512::of(f) {
            if data.len() != 1 {
                return crc_x86::crc_avx512(cpu, crc, data);
            }
            // One byte is faster with the tables, above all if the next call waits for this one.
            core::hint::cold_path();
        }
        if data.len() > 32 {
            if let Some(cpu) = Vpclmul::of(f) {
                return crc_x86::crc_avx2(cpu, crc, data);
            }
            core::hint::cold_path();
        }
        if data.len() < 4 {
            return !plain::bytes(!crc, data);
        }
        if let Some(cpu) = Pclmul::of(f) {
            return crc_x86::crc_sse(cpu, crc, data);
        }
    }
    plain::crc(crc, data)
}

/// Finds out what the CPU can do, and then calls `f`. The functions that need to know end with this call, as with those of
/// the best code. So they never have to save registers, which takes about as long as a short input.
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
#[cold]
#[inline(never)]
fn first(sum: u32, data: &[u8], f: fn(u32, &[u8]) -> u32) -> u32 {
    crate::cpu::cpu_features();
    f(sum, data)
}

/// Continues an Adler-32. The first `adler` is 1.
#[allow(unreachable_code)] // The plain code is for all other CPUs.
pub fn adler32(adler: u32, data: &[u8]) -> u32 {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    {
        use crate::cpu::{Avx2, Avx512, Features, Sse2, Vnni};
        if data.len() > adler_x86::MOST {
            return adler_x86::parts(adler, data);
        }
        let Some(f) = Features::known() else { return first(adler, data, adler32) };
        if let Some(cpu) = Avx512::of(f) {
            if data.len() != 1 {
                return adler_x86::adler_avx512(cpu, adler, data);
            }
            core::hint::cold_path();
        }
        if data.len() >= 16 {
            if let Some(cpu) = Vnni::of(f) {
                return adler_x86::adler_vnni(cpu, adler, data);
            }
            if let Some(cpu) = Avx2::of(f) {
                return adler_x86::adler_avx2(cpu, adler, data);
            }
            return adler_x86::adler_sse2(Sse2::get(), adler, data);
        }
    }
    if data.len() < 16 {
        return plain::adler_short(adler, data);
    }
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    {
        use crate::cpu::{Dotprod, Features, Neon};
        let Some(f) = Features::known() else { return first(adler, data, adler32) };
        if let Some(cpu) = Dotprod::of(f) {
            return adler_arm::adler_dotprod(cpu, adler, data);
        }
        return adler_arm::adler_neon(Neon::get(), adler, data);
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
