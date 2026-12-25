//! The few things around memory that Rust only offers as unsafe functions, in a form that is safe to use:
//! SIMD loads and stores that take arrays instead of pointers, and large structures of zeros on the heap.
#![allow(dead_code)]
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
            $(zeroable::<$t>($f);)*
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
        let p = alloc::alloc::alloc_zeroed(core::alloc::Layout::new::<T>()).cast::<T>();
        if p.is_null() { None } else { Some(Box::from_raw(p)) }
    }
}

#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_feature = "neon")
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
#[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
mod vectors {
    use super::Plain;
    use core::arch::aarch64::*;
    vectors! { "neon": load128 store128 uint8x16_t; load256 store256 uint8x16x2_t; load128_32 store128_32 uint32x4_t; load128_16 store128_16 uint16x8_t; }
}
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_feature = "neon")
))]
#[allow(unused_imports)]
pub(crate) use vectors::*;
