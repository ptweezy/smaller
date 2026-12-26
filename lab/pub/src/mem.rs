//! The few things around memory that Rust only offers as unsafe functions, in a form that is safe to use:
//! SIMD loads and stores that take arrays instead of pointers, large structures of zeros on the heap, which wait for the next
//! user when nobody needs them any more, and tables that are made once for the whole program.
#![allow(dead_code)]
use crate::deflate::SPARES;
use alloc::alloc::{Layout, alloc_zeroed, dealloc};
use alloc::boxed::Box;
use core::marker::PhantomData;
use core::mem::ManuallyDrop;
use core::ops::{Deref, DerefMut};
use core::ptr::{null_mut, slice_from_raw_parts_mut};

/// Types for which any bytes are a valid value, and which have no padding
///
/// # Safety
/// That has to be true.
pub(crate) unsafe trait Plain: Copy {}
macro_rules! plain {
    ($($t:ty)*) => {$(
        // SAFETY: numbers
        unsafe impl Plain for $t {}
        // SAFETY: any bytes are valid
        unsafe impl Zeroable for $t {
            #[cfg(test)]
            fn spoil(all: &mut [$t], junk: &mut Junk) {
                // The first ones, and then the same again and again: Miri copies faster than it runs code.
                let mut done = all.len().min(if cfg!(miri) { 50 } else { 5000 });
                for x in &mut all[..done] {
                    let mut bytes = x.to_ne_bytes();
                    junk(&mut bytes);
                    *x = <$t>::from_ne_bytes(bytes);
                }
                while done < all.len() {
                    let more = done.min(all.len() - done);
                    all.copy_within(..more, done);
                    done += more;
                }
            }
        }
    )*};
}
plain!(u8 i8 u16 i16 u32 i32 u64 i64 usize);
// SAFETY: arrays have no padding between their elements
unsafe impl<T: Plain, const N: usize> Plain for [T; N] {}

/// Types for which zeros are a valid value. The macro `zeroable!` implements it for structures.
///
/// # Safety
/// That has to be true.
pub(crate) unsafe trait Zeroable: Sized {
    /// Puts junk everywhere, but only valid values.
    #[cfg(test)]
    fn spoil(all: &mut [Self], junk: &mut Junk);
}
// SAFETY: zeros are valid for each element.
unsafe impl<T: Zeroable, const N: usize> Zeroable for [T; N] {
    #[cfg(test)]
    fn spoil(all: &mut [[T; N]], junk: &mut Junk) {
        T::spoil(all.as_flattened_mut(), junk);
    }
}
// SAFETY: false
unsafe impl Zeroable for bool {
    #[cfg(test)]
    fn spoil(all: &mut [bool], junk: &mut Junk) {
        for x in all {
            let mut byte = [0];
            junk(&mut byte);
            *x = byte[0] % 2 != 0;
        }
    }
}

/// Unit tests change what earlier inputs have left in memory, because nothing may depend on it. This writes the bytes for one
/// number after the other.
#[cfg(test)]
pub(crate) type Junk<'a> = dyn FnMut(&mut [u8]) + 'a;
/// Puts junk into all of this. Whoever has memory with something in it that has to stay does more than that.
#[cfg(test)]
pub(crate) fn spoil<T: Zeroable>(memory: &mut T, junk: &mut Junk) {
    T::spoil(core::slice::from_mut(memory), junk);
}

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
        unsafe impl crate::mem::Zeroable for $name {
            #[cfg(test)]
            fn spoil(all: &mut [$name], junk: &mut crate::mem::Junk) {
                for $name { $($f),* } in all {
                    $(crate::mem::spoil($f, junk);)*
                }
            }
        }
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
/// The same for so many bytes, at least one
pub(crate) fn zeroed_bytes(len: usize) -> Option<Box<[u8]>> {
    let layout = Layout::array::<u8>(len).ok().filter(|layout| layout.size() != 0)?;
    // SAFETY: the memory has the size and alignment of the slice.
    unsafe {
        let p = zeros(layout);
        if p.is_null() { None } else { Some(Box::from_raw(slice_from_raw_parts_mut(p, len))) }
    }
}
/// Replaces a buffer by one of this size if it is shorter. What is in it stays at its start. `None` if memory runs out
#[inline(never)]
pub(crate) fn grow(buffer: &mut Box<[u8]>, size: usize) -> Option<&mut [u8]> {
    if buffer.len() < size {
        let mut new = zeroed_bytes(size)?;
        new[..buffer.len()].copy_from_slice(buffer);
        *buffer = new;
    }
    Some(buffer)
}
/// The part of both that is always the same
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

/// Types whose memory waits for the next one of them when it isn't needed any more. The macro `reused!` implements it.
///
/// Many programs make a new compressor for each message. Getting its memory and clearing it would take longer than a small message,
/// and what the last one has left there is as good as zeros.
///
/// # Safety
/// The place with this number in [`SPARES`] is only for this type, and has its layout.
pub(crate) unsafe trait Reusable: Zeroable + Send + 'static {
    const NUMBER: usize;
}
/// `reused! { static SPARES: A = Type, B = Other }` makes the list of places for all such types, one for each of them.
macro_rules! reused {
    ($(#[$m:meta])* static $all:ident: $($(#[$t:meta])* $name:ident = $type:ty),* $(,)?) => {
        enum Number { $($(#[$t])* $name,)* All }
        $(#[$m])*
        pub(crate) static $all: [crate::mem::Spare; Number::All as usize] = [$($(#[$t])* crate::mem::Spare::new::<$type>()),*];
        $(
            $(#[$t])*
            // SAFETY: that's how the list is made.
            #[allow(unsafe_code)]
            unsafe impl crate::mem::Reusable for $type {
                const NUMBER: usize = Number::$name as usize;
            }
        )*
    };
}

/// A place where memory for one value can wait
pub(crate) struct Spare {
    place: Place,
    layout: Layout,
}
impl Spare {
    pub(crate) const fn new<T>() -> Spare {
        const { assert!(size_of::<T>() != 0) };
        Spare { place: Place::new(null_mut()), layout: Layout::new::<T>() }
    }
}

/// A box for one of these types
pub(crate) struct Reused<T: Reusable>(ManuallyDrop<Box<T>>);
impl<T: Reusable> Reused<T> {
    /// It has zeros in it, or whatever its last user has left. `None` if memory runs out
    #[inline(always)]
    pub(crate) fn new() -> Option<Reused<T>> {
        // SAFETY: this is memory for a T, which allows zeros, and only `drop` lets others wait there.
        unsafe {
            let p = take(T::NUMBER).cast::<T>();
            if p.is_null() { None } else { Some(Reused(ManuallyDrop::new(Box::from_raw(p)))) }
        }
    }
    /// What is there already, or else a new one
    #[inline(always)]
    pub(crate) fn get(memory: &mut Option<Reused<T>>) -> Option<&mut T> {
        if memory.is_none() {
            *memory = Reused::new();
        }
        memory.as_deref_mut()
    }
}
impl<T: Reusable> Drop for Reused<T> {
    #[inline(always)]
    fn drop(&mut self) {
        // SAFETY: nobody uses it after this, and it is memory for a T.
        unsafe { give(T::NUMBER, Box::into_raw(ManuallyDrop::take(&mut self.0)).cast()) }
    }
}
impl<T: Reusable> Deref for Reused<T> {
    type Target = T;
    #[inline(always)]
    fn deref(&self) -> &T {
        &self.0
    }
}
impl<T: Reusable> DerefMut for Reused<T> {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

/// Tests want to know whose memory somebody has got.
#[cfg(test)]
pub(crate) trait Part {
    fn place(&self) -> usize;
    fn size(&self) -> usize;
    /// Makes it what new memory is.
    fn clear(&mut self);
}
#[cfg(test)]
impl<T: Reusable> Part for Reused<T> {
    fn place(&self) -> usize {
        core::ptr::from_ref::<T>(self).addr()
    }
    fn size(&self) -> usize {
        size_of::<T>()
    }
    fn clear(&mut self) {
        spoil::<T>(self, &mut |bytes| bytes.fill(0));
    }
}

/// The memory that waits in the place with this number, or else new memory, or null if that runs out
#[inline(never)]
fn take(number: usize) -> *mut u8 {
    let Some(Spare { place, layout }) = SPARES.get(number) else { return null_mut() };
    let p = exchange(place, null_mut());
    // SAFETY: the size isn't 0.
    if p.is_null() { unsafe { zeros(*layout) } } else { p }
}
/// Lets memory wait in the place with this number.
///
/// # Safety
/// Nobody uses it any more, and it has the layout of that place.
#[inline(always)]
unsafe fn give(number: usize, p: *mut u8) {
    // SAFETY: what the caller promises
    unsafe { put(number, p) };
}
/// Gives the system all memory that waits.
pub(crate) fn free_unused() {
    let mut number = 0;
    // SAFETY: this puts nothing there.
    while unsafe { put(number, null_mut()) } {
        number += 1;
    }
}
/// Replaces what is in a place by this memory, or by nothing if it is null. What was there goes back to the system. Returns whether
/// there is such a place.
///
/// # Safety
/// Nobody uses the memory any more, and it has the layout of that place.
#[inline(never)]
unsafe fn put(number: usize, p: *mut u8) -> bool {
    let Some(Spare { place, layout }) = SPARES.get(number) else { return false };
    let last = exchange(place, p);
    if !last.is_null() {
        // SAFETY: whatever was in this place has its layout, and nobody else has it now.
        unsafe { dealloc(last, *layout) }
    }
    true
}

/// Something that never changes, and that `make` makes out of zeros
pub(crate) trait Constant: Zeroable + Send + Sync + 'static {
    fn make(&mut self);
}

#[cfg(all(
    target_has_atomic = "ptr",
    not(any(
        target_os = "espidf",
        target_os = "nuttx",
        target_os = "zkvm",
        target_arch = "csky",
        all(target_arch = "sparc", target_os = "none")
    ))
))]
mod once {
    use super::*;
    use core::sync::atomic::{AtomicPtr, Ordering::*};

    /// A [`Constant`] that is made when somebody first needs it, once for the whole program
    pub(crate) struct Once<T>(AtomicPtr<T>);
    /// What its users have for themselves
    pub(crate) type Own<T> = PhantomData<T>;
    pub(crate) const fn own<T>() -> Own<T> {
        PhantomData
    }

    impl<T: Constant> Once<T> {
        pub(crate) const fn new() -> Once<T> {
            Once(AtomicPtr::new(null_mut()))
        }

        /// `None` if there is no memory for it
        #[inline(always)]
        pub(crate) fn get<'a>(&'static self, _: &'a mut Own<T>) -> Option<&'a T> {
            self.ready().or_else(|| self.first())
        }
        #[inline(always)]
        fn ready(&'static self) -> Option<&'static T> {
            // SAFETY: only `first` stores something there: values that are complete, stay for ever, and never change.
            // `Acquire` makes everything visible that was written before.
            unsafe { self.0.load(Acquire).as_ref() }
        }

        /// Several threads can get here at the same time, but none waits for another, because that one could be suspended. So
        /// each makes a value, and all take the one that is ready first.
        #[cold]
        #[inline(never)]
        fn first(&'static self) -> Option<&'static T> {
            let mut value = zeroed::<T>()?;
            value.make();
            let value = Box::into_raw(value);
            if !self.store(value) {
                // SAFETY: nobody else has seen it.
                drop(unsafe { Box::from_raw(value) });
            }
            self.ready()
        }

        /// Stores a value if there is none yet.
        #[cfg(not(all(target_arch = "aarch64", unix, not(target_feature = "lse"))))]
        fn store(&self, value: *mut T) -> bool {
            self.0.compare_exchange(null_mut(), value, Release, Relaxed).is_ok()
        }
        /// For ARM CPUs that may have no instruction for this, `compare_exchange` would bring 1.5 KB of the compiler's own library.
        /// Here, two threads could store theirs at the same moment. Then both values stay: somebody may already use the first.
        #[cfg(all(target_arch = "aarch64", unix, not(target_feature = "lse")))]
        fn store(&self, value: *mut T) -> bool {
            let first = self.0.load(Relaxed).is_null();
            if first {
                self.0.store(value, Release);
            }
            first
        }
    }

    pub(crate) type Place = AtomicPtr<u8>;
    /// Puts something there, and returns what was there.
    #[cfg(any(
        miri,
        not(all(target_arch = "aarch64", target_pointer_width = "64", unix, not(target_feature = "lse")))
    ))]
    #[inline(always)]
    pub(crate) fn exchange(place: &Place, p: *mut u8) -> *mut u8 {
        place.swap(p, AcqRel)
    }
    /// The same instructions as for ARM CPUs of which nobody knows that they have a single one for it. Compilers would call a
    /// function that finds out, and which is much larger. These registers are for pointers with 64 bits.
    #[cfg(all(not(miri), target_arch = "aarch64", target_pointer_width = "64", unix, not(target_feature = "lse")))]
    #[inline(always)]
    pub(crate) fn exchange(place: &Place, p: *mut u8) -> *mut u8 {
        let last;
        // SAFETY: this only changes the pointer. If another thread was there in between, it starts again.
        unsafe {
            core::arch::asm!(
                "2: ldaxr {last}, [{place}]", "stlxr {failed:w}, {p}, [{place}]", "cbnz {failed:w}, 2b",
                place = in(reg) place.as_ptr(), p = in(reg) p, last = out(reg) last, failed = out(reg) _,
                options(nostack, preserves_flags)
            );
        }
        last
    }
}
/// Some of the smallest CPUs don't have the atomic operations for that. There, everybody makes a value of their own, and also where
/// Rust says that they are there, but may call functions for them that not every C library has.
#[cfg(not(all(
    target_has_atomic = "ptr",
    not(any(
        target_os = "espidf",
        target_os = "nuttx",
        target_os = "zkvm",
        target_arch = "csky",
        all(target_arch = "sparc", target_os = "none")
    ))
)))]
mod once {
    use super::*;

    pub(crate) struct Once<T>(PhantomData<T>);
    pub(crate) type Own<T> = Option<Box<T>>;
    pub(crate) const fn own<T>() -> Own<T> {
        None
    }

    impl<T: Constant> Once<T> {
        pub(crate) const fn new() -> Once<T> {
            Once(PhantomData)
        }
        pub(crate) fn get<'a>(&'static self, own: &'a mut Own<T>) -> Option<&'a T> {
            if own.is_none() {
                let mut value = zeroed::<T>()?;
                value.make();
                *own = Some(value);
            }
            own.as_deref()
        }
    }

    /// Nothing waits.
    pub(crate) struct Place;
    impl Place {
        pub(crate) const fn new(_: *mut u8) -> Place {
            Place
        }
    }
    pub(crate) fn exchange(_: &Place, p: *mut u8) -> *mut u8 {
        p
    }
}
pub(crate) use once::{Once, Own, own};
use once::{Place, exchange};

#[cfg(test)]
impl<T: Constant> Once<T> {
    pub(crate) fn for_ever(&'static self) -> &'static T {
        self.get(Box::leak(Box::new(own()))).unwrap()
    }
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

    /// A table that the compiler can't look into. From one that it knows, it makes a copy of each vector, and of each part of
    /// one that is needed, and these take more room than the table.
    #[inline(always)]
    #[allow(clippy::pointers_in_nomem_asm_block)] // Nothing gets read. If it said so, each use would be on its own.
    pub(crate) fn table<T>(t: &'static T) -> &'static T {
        #[cfg(not(miri))]
        // SAFETY: this assembly code has no instructions, so the pointer stays the same.
        unsafe {
            let mut p: *const T = t;
            core::arch::asm!("/* {:r} */", inout(reg) p, options(pure, nomem, nostack, preserves_flags));
            &*p
        }
        #[cfg(miri)]
        t
    }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod vectors {
    use super::Plain;
    use core::arch::aarch64::*;
    vectors! { "neon": load128 store128 uint8x16_t; load256 store256 uint8x16x2_t; load128_32 store128_32 uint32x4_t; load128_16 store128_16 uint16x8_t; }
    /// A constant that comes from memory. The compiler makes one that it knows with several instructions.
    #[repr(align(16))]
    pub(crate) struct Fixed128(pub(crate) [u64; 2]);
    impl Fixed128 {
        #[target_feature(enable = "neon")]
        #[inline]
        pub(crate) fn load(&'static self) -> uint64x2_t {
            const { assert!(size_of::<Self>() == 16 && align_of::<Self>() == align_of::<uint64x2_t>()) };
            // SAFETY: size and alignment are right, and any bytes are fine for both types.
            unsafe { core::ptr::from_ref(self).cast::<uint64x2_t>().read_volatile() }
        }
    }

    /// Right before a loop of up to eight instructions over `s`, this lets it begin at a multiple of 32 bytes. A Cortex-A76 fetches 32
    /// bytes of code per cycle from such a place, and a loop across the border takes one cycle more for each round.
    #[inline(always)]
    #[allow(clippy::pointers_in_nomem_asm_block)] // Nothing gets read. The compiler has the bounds ready before because of them.
    pub(crate) fn short_loop<T>(s: &[T]) {
        let r = s.as_ptr_range();
        #[cfg(miri)]
        let _ = r;
        // SAFETY: this only adds up to seven instructions that do nothing.
        #[cfg(not(miri))]
        unsafe {
            core::arch::asm!(".p2align 5 /* {:x} {:x} */", in(reg) r.start, in(reg) r.end, options(nomem, nostack, preserves_flags));
        }
    }

    /// A vector that begins with `x` and has zeros after it. It goes there with a store and a load, not with a move between
    /// registers.
    #[cfg(not(target_vendor = "apple"))]
    #[target_feature(enable = "neon")]
    #[inline]
    pub(crate) fn through_memory(x: u32) -> uint32x4_t {
        // SAFETY: this reads a local variable.
        let x = unsafe { core::ptr::from_ref(&x).read_volatile() };
        vsetq_lane_u32::<0>(x, vdupq_n_u32(0))
    }
}
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
#[allow(unused_imports)]
pub(crate) use vectors::*;

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod ends {
    use super::{load512, table};
    use core::arch::x86_64::*;

    /// The last 64 bytes of a slice, or all of it with zeros before them if it is shorter
    #[target_feature(enable = "avx512f,avx512bw")]
    #[inline]
    pub(crate) fn last512(s: &[u8]) -> __m512i {
        let n = s.len().min(64);
        if n == 0 {
            return _mm512_setzero_si512();
        }
        let k = u64::MAX << (64 - n);
        // SAFETY: the load reads only the bytes whose bits are set in `k`, the last n of `s`.
        unsafe { _mm512_maskz_loadu_epi8(k, s.as_ptr().wrapping_add(s.len()).wrapping_sub(64).cast()) }
    }

    /// The numbers from 64 down to 1, and 64 zeros. Each half is one cache line.
    pub(crate) static COUNTDOWN: Countdown = {
        let mut t = [0; 128];
        let mut i = 0;
        while i < 64 {
            t[i] = 64 - i as u8;
            i += 1;
        }
        Countdown(t)
    };
    #[repr(align(64))]
    pub(crate) struct Countdown(pub(crate) [u8; 128]);

    /// The last 256 bytes of a slice, or all of it with zeros before them if it is shorter. No branch depends on the length.
    #[target_feature(enable = "avx512f,avx512bw")]
    #[inline]
    pub(crate) fn last4x512(s: &[u8]) -> [__m512i; 4] {
        let Some(most) = s.len().min(256).checked_sub(1) else { return [_mm512_setzero_si512(); 4] };
        // The number of bytes after each one, up to the end of the slice: 63 down to 0 in the last vector, and 64 more in each
        // before it. The bytes with more than `most` after them are missing.
        let t = table(&COUNTDOWN);
        let more = |after| _mm512_add_epi8(after, _mm512_set1_epi8(t.0[0] as i8));
        let after3 = load512(t.0[1..].first_chunk::<64>().unwrap());
        let after2 = more(after3);
        let after1 = more(after2);
        let start = s.as_ptr().wrapping_add(s.len()).wrapping_sub(256);
        let load = |i: usize, after| {
            let k = _mm512_cmple_epu8_mask(after, _mm512_set1_epi8(most as i8));
            // SAFETY: the load reads only the bytes whose bits are set in `k`. Together, they are the last 256 of `s`, or all.
            unsafe { _mm512_maskz_loadu_epi8(k, start.wrapping_add(64 * i).cast()) }
        };
        [load(0, more(after1)), load(1, after1), load(2, after2), load(3, after3)]
    }

    /// Miri shows here that these loads read nothing outside of the slice.
    #[cfg(test)]
    mod tests {
        use super::super::*;
        use crate::cpu::Avx512;

        simd_fn! {
            Avx512 = "avx512f,avx512bw,avx512vl";
            fn load(s: &[u8]) -> [[u8; 64]; 5] {
                let mut a = [[0; 64]; 5];
                let [x, y, z, w] = last4x512(s);
                for (a, x) in a.iter_mut().zip([x, y, z, w, last512(s)]) {
                    store512(a, x);
                }
                a
            }
        }

        #[test]
        fn any_length() {
            let Some(cpu) = Avx512::get() else { return };
            for len in (0..130).chain(180..330) {
                let s: Box<[u8]> = (0..len).map(|i| i as u8 | 1).collect();
                let last: [u8; 256] = core::array::from_fn(|i| (len + i).checked_sub(256).map_or(0, |i| s[i]));
                let [four @ .., one] = load(cpu, &s);
                assert_eq!(four.as_flattened(), last, "{len}");
                assert_eq!(one, last[192..], "{len}");
            }
        }
    }
}
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
pub(crate) use ends::*;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering::*};

    static MADE: AtomicU32 = AtomicU32::new(0);
    zeroable! { struct Squares { squares: [u64; 100], } }
    impl Constant for Squares {
        fn make(&mut self) {
            MADE.fetch_add(1, Relaxed);
            for (n, square) in self.squares.iter_mut().enumerate() {
                assert_eq!(*square, 0);
                *square = (n * n) as u64;
            }
        }
    }
    static SQUARES: Once<Squares> = Once::new();

    /// Many threads want it at once. Each gets the right values, whoever makes them, and after that, nobody makes them again.
    #[test]
    fn once() {
        let is_right = |t: &Squares| t.squares.iter().enumerate().all(|(n, &square)| square == (n * n) as u64);
        let check = || assert!((0..3).all(|_| SQUARES.get(&mut own()).is_some_and(is_right)));
        std::thread::scope(|s| (0..8).for_each(|_| _ = s.spawn(check)));
        let made = MADE.load(Relaxed);
        assert!((1..=8).contains(&made));
        check();
        assert_eq!(MADE.load(Relaxed), made);
    }

    zeroable! { pub(crate) struct Numbers { all: [u64; 100], } }

    /// The next one gets the memory as it was left. Many threads take some and let it go all the time, and what one of them has is
    /// its own.
    #[test]
    fn reused() {
        let new = || Reused::<Numbers>::new().unwrap();
        let mut first = new();
        assert_eq!(first.all, [0; 100]);
        first.all = [1; 100];
        assert_eq!(new().all, [0; 100]);
        drop(first);
        assert_eq!(new().all, [1; 100]);
        let work = |thread: u64| {
            for i in 0..if cfg!(miri) { 20 } else { 5000 } {
                let (mut a, mut b) = (new(), Some(new()));
                (a.all, b.as_mut().unwrap().all) = ([thread; 100], [thread + i; 100]);
                if i % 3 == 0 {
                    b = None;
                }
                std::thread::yield_now();
                assert!(a.all == [thread; 100] && b.is_none_or(|b| b.all == [thread + i; 100]));
            }
        };
        std::thread::scope(|s| (0..8).for_each(|thread| _ = s.spawn(move || work(thread << 32))));
    }
}
