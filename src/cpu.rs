//! CPU features: those that the compiler may use anyway, and the others found at run time.
//!
//! If the crate is built for one kind of CPU (`-C target-cpu=...`), [`has`] is a constant for the features
//! that all of those have, so that the code for lesser CPUs isn't even part of the program.
//!
//! A function for newer CPUs has a type as its first parameter that only exists on them, so it is safe to call:
//!
//! ```ignore
//! simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt"; pub(crate) fn sum(a: &[u8; 32]) -> u32 { ... } }
//! let s = if let Some(cpu) = Avx2::get() { sum(cpu, a) } else { ... };
//! ```
#![allow(dead_code)]
use core::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// Detection has run.
const READY: u32 = 1;

#[cfg(target_arch = "x86_64")]
mod features {
    /// BMI1, BMI2, LZCNT, POPCNT
    pub const BMI2: u32 = 1 << 1;
    /// AVX2, and `BMI2`
    pub const AVX2: u32 = 1 << 2;
    /// PCLMULQDQ, SSE4.1
    pub const PCLMUL: u32 = 1 << 3;
    /// 256-bit VPCLMULQDQ, `PCLMUL` and `AVX2`
    pub const VPCLMUL: u32 = 1 << 4;
    /// AVX-512 F, BW, DQ, VL, VBMI, VBMI2, VNNI, and `VPCLMUL`: Ice Lake, Zen 4 and later
    pub const AVX512: u32 = 1 << 5;
}
#[cfg(target_arch = "aarch64")]
mod features {
    pub const CRC32: u32 = 1 << 1;
    pub const PMULL: u32 = 1 << 2;
    /// EOR3
    pub const SHA3: u32 = 1 << 3;
    pub const DOTPROD: u32 = 1 << 4;
}
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
pub(crate) use features::*;

/// The features that the code may be compiled with anyway
#[cfg(target_arch = "x86_64")]
const ALWAYS: u32 = {
    let bmi2 = cfg!(all(
        target_feature = "bmi1",
        target_feature = "bmi2",
        target_feature = "lzcnt",
        target_feature = "popcnt"
    ));
    let avx2 = bmi2 && cfg!(target_feature = "avx2");
    let pclmul = cfg!(all(target_feature = "pclmulqdq", target_feature = "sse4.1"));
    let vpclmul = avx2 && pclmul && cfg!(target_feature = "vpclmulqdq");
    let avx512 = vpclmul
        && cfg!(all(
            target_feature = "avx512f",
            target_feature = "avx512bw",
            target_feature = "avx512dq",
            target_feature = "avx512vl",
            target_feature = "avx512vbmi",
            target_feature = "avx512vbmi2",
            target_feature = "avx512vnni"
        ));
    BMI2 * bmi2 as u32 | AVX2 * avx2 as u32 | PCLMUL * pclmul as u32 | VPCLMUL * vpclmul as u32 | AVX512 * avx512 as u32
};
#[cfg(target_arch = "aarch64")]
const ALWAYS: u32 = CRC32 * cfg!(target_feature = "crc") as u32
    | PMULL * cfg!(target_feature = "aes") as u32
    | SHA3 * cfg!(target_feature = "sha3") as u32
    | DOTPROD * cfg!(target_feature = "dotprod") as u32;
#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
const ALWAYS: u32 = 0;

#[cfg(all(target_arch = "x86_64", not(miri)))]
fn detect() -> u32 {
    use core::arch::x86_64::{__cpuid, __cpuid_count as id, _xgetbv};
    #[target_feature(enable = "xsave")]
    fn xcr0() -> u64 {
        // SAFETY: only called if the operating system has turned XGETBV on
        unsafe { _xgetbv(0) }
    }
    let max = |leaf| __cpuid(leaf).eax;
    let all = |v: u32, bits: &[u32]| bits.iter().all(|b| v >> b & 1 != 0);

    let l1 = id(1, 0);
    let (b7, c7) = if max(0) >= 7 { (id(7, 0).ebx, id(7, 0).ecx) } else { (0, 0) };
    let lzcnt = max(0x8000_0000) >= 0x8000_0001 && all(id(0x8000_0001, 0).ecx, &[5]);
    // OSXSAVE and AVX; and the operating system has to save the registers.
    // SAFETY: OSXSAVE says that XGETBV can be used
    let saved = if all(l1.ecx, &[27, 28]) { unsafe { xcr0() } } else { 0 };
    let ymm = saved & 0x06 == 0x06;
    let zmm = saved & 0xe6 == 0xe6;

    let bmi2 = all(b7, &[3, 8]) && all(l1.ecx, &[23]) && lzcnt;
    let avx2 = bmi2 && ymm && all(b7, &[5]);
    let pclmul = all(l1.ecx, &[1, 19]);
    let vpclmul = avx2 && pclmul && all(c7, &[10]);
    // F, DQ, BW, VL; VBMI, VBMI2, VNNI
    let avx512 = vpclmul && zmm && all(b7, &[16, 17, 30, 31]) && all(c7, &[1, 6, 11]);
    BMI2 * bmi2 as u32 | AVX2 * avx2 as u32 | PCLMUL * pclmul as u32 | VPCLMUL * vpclmul as u32 | AVX512 * avx512 as u32
}
#[cfg(all(target_arch = "aarch64", feature = "std"))]
fn detect() -> u32 {
    use std::arch::is_aarch64_feature_detected as is;
    CRC32 * is!("crc") as u32
        | PMULL * is!("pmull") as u32
        | SHA3 * is!("sha3") as u32
        | DOTPROD * is!("dotprod") as u32
}
#[cfg(not(any(all(target_arch = "x86_64", not(miri)), all(target_arch = "aarch64", feature = "std"))))]
fn detect() -> u32 {
    0
}

static FEATURES: AtomicU32 = AtomicU32::new(0);

#[cold]
#[inline(never)]
fn detect_now() -> u32 {
    let f = detect() | ALWAYS | READY;
    FEATURES.store(f, Relaxed);
    f
}

/// All features as a bit mask
#[inline(always)]
pub fn cpu_features() -> u32 {
    let f = FEATURES.load(Relaxed);
    if f != 0 { f } else { detect_now() }
}

/// Whether the CPU has all of these features
#[inline(always)]
pub(crate) fn has(f: u32) -> bool {
    ALWAYS & f == f || cpu_features() & f == f
}

/// Pretends that the CPU only has those of its features that are also in `mask` (0 = plain code, !0 = everything).
/// Features that the crate was compiled for can't be taken away.
pub fn limit_cpu_features(mask: u32) {
    FEATURES.store((detect() & mask) | ALWAYS | READY, Relaxed);
}

#[cfg(target_arch = "x86_64")]
macro_rules! cpu_types {
    ($($(#[$doc:meta])* $name:ident = $flag:ident;)*) => {$(
        $(#[$doc])*
        #[derive(Clone, Copy)]
        pub(crate) struct $name(());
        impl $name {
            #[inline(always)]
            pub(crate) fn get() -> Option<$name> {
                has($flag).then_some($name(()))
            }
        }
    )*};
}
#[cfg(target_arch = "x86_64")]
cpu_types! {
    /// Proof that the CPU has the features of [`AVX2`]
    Avx2 = AVX2;
    /// Proof that the CPU has the features of [`AVX512`]
    Avx512 = AVX512;
}

/// Defines a function for the CPUs that a type from this module stands for. The features have to be written out, because
/// Rust wants a literal there; the types' documentation has them.
#[allow(unused_macros)]
macro_rules! simd_fn {
    ($cpu:ident = $features:literal; $(#[$m:meta])* $v:vis fn $name:ident $(<$(const $c:ident: $ct:ty),*>)? ($($a:ident: $t:ty),* $(,)?) $(-> $r:ty)? $body:block) => {
        $(#[$m])*
        #[inline(always)]
        #[allow(clippy::too_many_arguments)]
        $v fn $name $(<$(const $c: $ct),*>)? (_: crate::cpu::$cpu, $($a: $t),*) $(-> $r)? {
            #[target_feature(enable = $features)]
            #[allow(clippy::too_many_arguments)]
            fn inner $(<$(const $c: $ct),*>)? ($($a: $t),*) $(-> $r)? $body
            // SAFETY: a value of the first parameter's type only exists if the CPU has these features.
            #[allow(unsafe_code)]
            unsafe { inner $(::<$($c),*>)? ($($a),*) }
        }
    };
}
