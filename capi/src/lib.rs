//! The C interface, see include/zmash.h. This crate only turns C's pointers into slices, and needs unsafe code for that.
//! Like in every C library, it is up to the caller that the pointers and sizes are right.
#![no_std]
#![allow(clippy::missing_safety_doc)]

extern crate alloc;
use alloc::boxed::Box;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_int, c_void};
use core::ptr;
use zmash_rs::{Compressor, DecompressError, Decompressor, Format};

#[cfg_attr(unix, link(name = "c"))]
// "static", so that they aren't declared as functions of a DLL, which doesn't suit programs with the static C runtime (/MT)
#[cfg_attr(all(windows, target_env = "msvc"), link(name = "msvcrt", kind = "static", modifiers = "-bundle"))]
unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
    fn free(p: *mut c_void);
    fn abort() -> !;
    #[cfg(debug_assertions)]
    #[cfg_attr(all(windows, target_env = "msvc"), link_name = "_write")]
    fn write(file: c_int, p: *const c_void, n: usize) -> isize;
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    #[cfg(debug_assertions)]
    {
        struct Stderr;
        impl core::fmt::Write for Stderr {
            fn write_str(&mut self, s: &str) -> core::fmt::Result {
                unsafe { write(2, s.as_ptr().cast(), s.len()) };
                Ok(())
            }
        }
        let _ = core::fmt::Write::write_fmt(&mut Stderr, format_args!("{_info}\n"));
    }
    unsafe { abort() }
}

/// Rust's precompiled `alloc` mentions this function, and only an optimized build gets rid of that.
#[cfg(debug_assertions)]
#[unsafe(no_mangle)]
extern "C" fn rust_eh_personality() {}

/// malloc() with any alignment: the block's real start is stored right in front of it.
struct Malloc;
unsafe impl GlobalAlloc for Malloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        const WORD: usize = size_of::<*mut c_void>();
        let align = l.align().max(WORD);
        unsafe {
            let p = malloc(l.size() + align + WORD).cast::<u8>();
            if p.is_null() {
                return p;
            }
            let q = p.add(WORD);
            let q = q.add(q.align_offset(align));
            q.cast::<*mut u8>().sub(1).write(p);
            q
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        unsafe { free(p.cast::<*mut c_void>().sub(1).read()) }
    }
}
#[global_allocator]
static MALLOC: Malloc = Malloc;

fn format(f: c_int) -> Format {
    match f {
        0 => Format::Raw,
        1 => Format::Zlib,
        _ => Format::Gzip,
    }
}
/// C allows a null pointer for no bytes, slices don't.
unsafe fn bytes<'a>(p: *const c_void, n: usize) -> &'a [u8] {
    if n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(p.cast(), n) } }
}
unsafe fn space<'a>(p: *mut c_void, n: usize) -> &'a mut [u8] {
    if n == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(p.cast(), n) } }
}

/// Moves this to memory of its own, for [`Box::from_raw`]. `Box::new` would end the program if there is none left.
fn to_heap<T>(v: Option<T>) -> *mut T {
    const { assert!(size_of::<T>() > 0) }
    let Some(v) = v else { return ptr::null_mut() };
    // SAFETY: the size isn't 0.
    let p = unsafe { alloc::alloc::alloc(Layout::new::<T>()) }.cast::<T>();
    if !p.is_null() {
        // SAFETY: this is memory for a `T`.
        unsafe { p.write(v) };
    }
    p
}

#[unsafe(no_mangle)]
pub extern "C" fn zmash_compressor_new(level: c_int) -> *mut Compressor {
    to_heap(u32::try_from(level).ok().and_then(Compressor::new))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_compressor_free(c: *mut Compressor) {
    if !c.is_null() {
        drop(unsafe { Box::from_raw(c) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_compress(
    c: *mut Compressor,
    f: c_int,
    input: *const c_void,
    in_size: usize,
    out: *mut c_void,
    out_size: usize,
) -> usize {
    unsafe { (*c).compress(format(f), bytes(input, in_size), space(out, out_size)).unwrap_or(0) }
}
#[unsafe(no_mangle)]
pub extern "C" fn zmash_compress_bound(f: c_int, in_size: usize) -> usize {
    zmash_rs::compress_bound(format(f), in_size)
}

#[unsafe(no_mangle)]
pub extern "C" fn zmash_decompressor_new() -> *mut Decompressor {
    to_heap(Some(Decompressor::new()))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_decompressor_free(d: *mut Decompressor) {
    if !d.is_null() {
        drop(unsafe { Box::from_raw(d) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_decompress(
    d: *mut Decompressor,
    f: c_int,
    input: *const c_void,
    in_size: usize,
    out: *mut c_void,
    out_size: usize,
    in_used: *mut usize,
    out_used: *mut usize,
) -> c_int {
    unsafe {
        match (*d).decompress(format(f), bytes(input, in_size), space(out, out_size)) {
            Ok(done) => {
                if !in_used.is_null() {
                    *in_used = done.read;
                }
                if !out_used.is_null() {
                    *out_used = done.written;
                }
                0
            }
            Err(DecompressError::BadData) => 1,
            Err(DecompressError::Truncated) => 2,
            Err(DecompressError::NoSpace) => 3,
            Err(DecompressError::NoMemory) => 4,
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_crc32(crc: u32, p: *const c_void, n: usize) -> u32 {
    zmash_rs::crc32(crc, unsafe { bytes(p, n) })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_adler32(adler: u32, p: *const c_void, n: usize) -> u32 {
    zmash_rs::adler32(adler, unsafe { bytes(p, n) })
}
