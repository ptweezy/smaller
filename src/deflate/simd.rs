//! Help for loops that the compiler turns into SIMD code, and the only step for which it doesn't find the best instructions
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Sse2;
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
use crate::mem::*;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use core::arch::aarch64::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use core::arch::x86_64::*;

/// Defines a function twice on x86: also for CPUs with BMI2, which can shift by any number in one step, and AVX2.
macro_rules! for_all_cpus {
    ($(#[$m:meta])* $v:vis fn $name:ident($($a:ident: $t:ty),*) -> $r:ty $body:block) => {
        $(#[$m])*
        $v fn $name($($a: $t),*) -> $r {
            #[inline(always)]
            fn all($($a: $t),*) -> $r $body
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt"; fn avx2($($a: $t),*) -> $r { all($($a),*) } }
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            if let Some(cpu) = crate::cpu::Avx2::get() {
                return avx2(cpu, $($a),*);
            }
            all($($a),*)
        }
    };
}

/// Whether the compiler makes vectors out of a loop that works with floats. It doesn't for 32-bit ARM, whose vectors don't
/// follow the standard for floats in every detail. Some other CPUs don't even have floats.
pub(super) const VECTORS: bool = cfg!(any(
    target_feature = "sse2",
    target_feature = "simd128",
    all(target_feature = "neon", not(target_arch = "arm"))
));

/// A bit for each count that isn't 0
#[inline(never)]
pub(super) fn used(counts: &[u32; 64]) -> u64 {
    let half = |i: usize| {
        let counts: &[_; 32] = &counts.as_chunks().0[i];
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        return used_sse2(Sse2::get(), counts);
        #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
        return used_neon(Neon::get(), counts);
        #[cfg(not(any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
        )))]
        counts.iter().rev().fold(0, |mask: u32, &count| mask << 1 | (count != 0) as u32)
    };
    half(0) as u64 | (half(1) as u64) << 32
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Sse2 = "sse2";
fn used_sse2(counts: &[u32; 32]) -> u32 {
    let counts = counts.as_chunks::<4>().0;
    let load = |i: usize| load128(&counts[i]);
    let sixteen = |i: usize| {
        let (a, b) = (_mm_packs_epi32(load(i), load(i + 1)), _mm_packs_epi32(load(i + 2), load(i + 3)));
        _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_packs_epi16(a, b), _mm_setzero_si128())) as u32
    };
    !(sixteen(0) | sixteen(4) << 16)
}}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
fn used_neon(counts: &[u32; 32]) -> u32 {
    let counts = counts.as_chunks::<4>().0;
    let load = |i: usize| load128_32(&counts[i]);
    let bits = vreinterpretq_u8_u64(vdupq_n_u64(0x8040_2010_0804_0201));
    let sixteen = |i: usize| {
        let a = vqmovn_high_u32(vqmovn_u32(load(i)), load(i + 1));
        let b = vqmovn_high_u32(vqmovn_u32(load(i + 2)), load(i + 3));
        let all = vqmovn_high_u16(vqmovn_u16(a), b);
        vandq_u8(vtstq_u8(all, all), bits)
    };
    let all = vpaddq_u8(sixteen(0), sixteen(4));
    let all = vpaddq_u8(all, all);
    vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(all, all)))
}}
