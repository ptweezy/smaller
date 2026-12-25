//! The few things around memory that Rust only offers as unsafe functions, in a form that is safe to use:
//! SIMD loads and stores that take arrays instead of pointers, and large structures of zeros on the heap.
#![allow(dead_code)]
use alloc::alloc::{Layout, alloc_zeroed};
use alloc::boxed::Box;

/// Types for which any bytes are a valid value, and which have no padding
///
/// # Safety
/// That has to be true.
pub(crate) unsafe trait Plain: Copy {}
macro_rules! plain {
    ($($t:ty)*) => {$(
        // SAFETY: numbers
        unsafe impl Plain for $t {}
    )*};
}
plain!(u8 i8 u16 i16 u32 i32 u64 i64 usize);
// SAFETY: arrays have no padding between their elements
unsafe impl<T: Plain, const N: usize> Plain for [T; N] {}

/// Types for which zeros are a valid value. The macro `zeroable!` implements it for structures.
///
/// # Safety
/// That has to be true.
pub(crate) unsafe trait Zeroable {}
// SAFETY: any bytes are valid
unsafe impl<T: Plain> Zeroable for T {}
// SAFETY: false
unsafe impl Zeroable for bool {}

/// `zeroable! { struct ... }` defines a structure that [`zeroed`] can make, if all of its fields allow that.
/// `zeroable! { @check Name { field: type, ... } }` does the same for one that is already defined.
macro_rules! zeroable {
    (@check $name:ident { $($f:ident: $t:ty),* $(,)? }) => {
        const _: fn(&$name) = |s| {
            fn zeroable<T: crate::mem::Zeroable>(_: &T) {}
            let $name { $($f),* } = s; // This doesn't compile if a field is missing in the list.
            $(zeroable($f);)* // This takes the real type of the field, whatever the list says.
        };
        // SAFETY: zeros are valid for all fields.
        #[allow(unsafe_code)]
        unsafe impl crate::mem::Zeroable for $name {}
    };
    ($(#[$m:meta])* $v:vis struct $name:ident { $($(#[$fm:meta])* $fv:vis $f:ident: $t:ty),* $(,)? }) => {
        $(#[$m])*
        $v struct $name { $($(#[$fm])* $fv $f: $t),* }
        zeroable! { @check $name { $($f: $t),* } }
    };
}

/// A structure of zeros, made right on the heap, or `None` if memory runs out
pub(crate) fn zeroed<T: Zeroable>() -> Option<Box<T>> {
    const { assert!(size_of::<T>() != 0) };
    // SAFETY: the memory has the size and alignment of T, and T allows zeros.
    unsafe {
        let p = zeros(Layout::new::<T>()).cast::<T>();
        if p.is_null() { None } else { Some(Box::from_raw(p)) }
    }
}
/// The part of it that is the same for all types
///
/// # Safety
/// The size isn't 0.
#[inline(never)]
unsafe fn zeros(layout: Layout) -> *mut u8 {
    // SAFETY: what the caller promises
    unsafe { alloc_zeroed(layout) }
}

/// What is there already, or else new memory, or `None` if that runs out
pub(crate) fn get<T: Zeroable>(memory: &mut Option<Box<T>>) -> Option<&mut T> {
    if memory.is_none() {
        *memory = zeroed();
    }
    memory.as_deref_mut()
}

#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
/// SIMD vectors, which can be loaded from and stored to arrays of the same size at any address
macro_rules! vectors {
    ($features:literal: $($load:ident $store:ident $v:ty;)*) => {$(
        #[target_feature(enable = $features)]
        #[inline]
        pub(crate) fn $load<A: Plain>(a: &A) -> $v {
            const { assert!(size_of::<A>() == size_of::<$v>()) };
            // SAFETY: the size is right, and any bytes are fine for both types.
            unsafe { core::ptr::from_ref(a).cast::<$v>().read_unaligned() }
        }
        #[target_feature(enable = $features)]
        #[inline]
        pub(crate) fn $store<A: Plain>(a: &mut A, v: $v) {
            const { assert!(size_of::<A>() == size_of::<$v>()) };
            // SAFETY: the size is right, and any bytes are fine for both types.
            unsafe { core::ptr::from_mut(a).cast::<$v>().write_unaligned(v) }
        }
    )*};
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod vectors {
    use super::Plain;
    use core::arch::x86_64::*;
    vectors! { "sse2": load128 store128 __m128i; }
    vectors! { "avx": load256 store256 __m256i; }
    vectors! { "avx512f": load512 store512 __m512i; }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod vectors {
    use super::Plain;
    use core::arch::aarch64::*;
    vectors! { "neon": load128 store128 uint8x16_t; load256 store256 uint8x16x2_t; load128_32 store128_32 uint32x4_t; load128_16 store128_16 uint16x8_t; }
}
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
#[allow(unused_imports)]
pub(crate) use vectors::*;

/// The bits for those of the `n <= 64` bytes from `at` on that lie in a slice of `len` bytes. `at` may lie before the
/// start of the slice or after its end.
#[inline(always)]
pub(crate) fn inside(len: usize, at: isize, n: u32) -> u64 {
    let n = n.min(64) as isize;
    let lo = at.saturating_neg().clamp(0, n) as u32;
    let hi = (len as isize).saturating_sub(at).clamp(0, n) as u32;
    u64::MAX.checked_shr(64 - hi).unwrap_or(0) & u64::MAX.checked_shl(lo).unwrap_or(0)
}

/// Loads of the bytes of a slice from any place on, before its start or past its end, with zeros for those outside it
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod windows {
    use super::inside;
    use core::arch::x86_64::*;

    #[target_feature(enable = "avx512f,avx512bw")]
    #[inline]
    pub(crate) fn window512(s: &[u8], at: isize) -> __m512i {
        let k = inside(s.len(), at, 64);
        // SAFETY: the load reads only the bytes whose bits are set in `k`, and those lie in `s`.
        unsafe { _mm512_maskz_loadu_epi8(k, s.as_ptr().wrapping_offset(at).cast()) }
    }

    #[target_feature(enable = "avx512f,avx512bw,avx512vl")]
    #[inline]
    pub(crate) fn window128(s: &[u8], at: isize) -> __m128i {
        let k = inside(s.len(), at, 16) as u16;
        // SAFETY: as in `window512`
        unsafe { _mm_maskz_loadu_epi8(k, s.as_ptr().wrapping_offset(at).cast()) }
    }

    /// CRC-32 with AVX-512 has instructions that Miri doesn't know. So this is what shows there that these loads read nothing
    /// outside of the slice.
    #[cfg(test)]
    mod tests {
        use super::super::*;
        use crate::cpu::Avx512;
        use core::array::from_fn;

        simd_fn! {
            Avx512 = "avx512f,avx512bw,avx512vl";
            fn load(s: &[u8], at: isize) -> ([u8; 64], [u8; 16]) {
                let (mut long, mut short) = ([0; 64], [0; 16]);
                store512(&mut long, window512(s, at));
                store128(&mut short, window128(s, at));
                (long, short)
            }
        }

        #[test]
        fn any_place() {
            let Some(cpu) = Avx512::get() else { return };
            for len in [0, 1, 15, 16, 17, 63, 64, 65, 100] {
                let s: Box<[u8]> = (1..=len).collect();
                for at in -70..=len as isize + 6 {
                    let byte = |i: usize| s.get((at + i as isize) as usize).copied().unwrap_or(0);
                    assert_eq!(load(cpu, &s, at), (from_fn(byte), from_fn(byte)), "{len} {at}");
                }
            }
        }
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
pub(crate) use windows::*;
