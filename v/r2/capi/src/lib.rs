//! The C interface, see include/zmash.h. This crate only turns C's pointers into slices, and needs unsafe code for that.
//! Like in every C library, it is up to the caller that the pointers and sizes are right.
#![no_std]
#![allow(clippy::missing_safety_doc)]

extern crate alloc;
use alloc::boxed::Box;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{c_int, c_void};
use core::ptr;
use zmash_rs::{
    Compressor, DecompressError, Decompressor, Flush, Format, MAX_LEVEL, Status, StreamCompressor, StreamDecompressor,
};

#[cfg_attr(unix, link(name = "c"))]
// "static", so that they aren't declared as functions of a DLL, which doesn't suit programs with the static C runtime (/MT)
#[cfg_attr(all(windows, target_env = "msvc"), link(name = "msvcrt", kind = "static", modifiers = "-bundle"))]
unsafe extern "C" {
    fn calloc(number: usize, size: usize) -> *mut c_void;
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

/// calloc() with any alignment: the block's real start is stored right in front of it. Nearly all memory has to be zeros, and
/// when it comes from the system, calloc() knows that it is.
struct Calloc;
unsafe impl GlobalAlloc for Calloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        const WORD: usize = size_of::<*mut c_void>();
        let align = l.align().max(WORD);
        unsafe {
            let p = calloc(1, l.size() + align + WORD).cast::<u8>();
            if p.is_null() {
                return p;
            }
            let q = p.add(WORD);
            let q = q.add(q.align_offset(align));
            q.cast::<*mut u8>().sub(1).write(p);
            q
        }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        unsafe { self.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        unsafe { free(p.cast::<*mut c_void>().sub(1).read()) }
    }
}
#[global_allocator]
static CALLOC: Calloc = Calloc;

fn format(f: c_int) -> Format {
    match f as u32 {
        0 => Format::Raw,
        2.. => Format::Gzip,
        1 => Format::Zlib,
    }
}
/// C allows a null pointer for no bytes, slices don't.
unsafe fn bytes<'a>(p: *const c_void, n: usize) -> &'a [u8] {
    if n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(p.cast(), n) } }
}
unsafe fn space<'a>(p: *mut c_void, n: usize) -> &'a mut [u8] {
    if n == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(p.cast(), n) } }
}

/// Stores this if the caller wants to know it.
unsafe fn tell<T>(to: *mut T, value: T) {
    if !to.is_null() {
        unsafe { to.write(value) };
    }
}

/// Makes this in memory of its own, for [`Box::from_raw`]. `Box::new` would end the program if there is none left.
fn to_heap<T>(make: impl FnOnce() -> T) -> *mut T {
    const { assert!(size_of::<T>() > 0) }
    // SAFETY: the size isn't 0.
    let p = unsafe { alloc::alloc::alloc(Layout::new::<T>()) }.cast::<T>();
    if !p.is_null() {
        // SAFETY: this is memory for a `T`.
        unsafe { p.write(make()) };
    }
    p
}

#[unsafe(no_mangle)]
pub extern "C" fn zmash_compressor_new(level: c_int) -> *mut Compressor {
    let level = level as u32; // Negative numbers are none of the levels, either.
    if level > MAX_LEVEL { ptr::null_mut() } else { to_heap(|| Compressor::new(level).unwrap()) }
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

/// `zmash_status`, together with the numbers of [`Status`]
const NO_MEMORY: c_int = 4;
fn error(e: DecompressError) -> c_int {
    match e {
        DecompressError::BadData => 1,
        DecompressError::Truncated => 2,
        DecompressError::NoSpace => 3,
        DecompressError::NoMemory => NO_MEMORY,
    }
}

/// The numbers are those of zlib. Whoever passes another one of them wants to have the output, too.
fn flush(f: c_int) -> Flush {
    match f {
        0 => Flush::None,
        3 => Flush::Full,
        4 => Flush::Finish,
        _ => Flush::Sync,
    }
}
#[unsafe(no_mangle)]
pub extern "C" fn zmash_stream_compressor_new(level: c_int, f: c_int) -> *mut StreamCompressor {
    let level = level as u32;
    if level > MAX_LEVEL { ptr::null_mut() } else { to_heap(|| StreamCompressor::new(level, format(f)).unwrap()) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_compressor_free(c: *mut StreamCompressor) {
    if !c.is_null() {
        drop(unsafe { Box::from_raw(c) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_compressor_reset(
    c: *mut StreamCompressor,
    f: c_int,
    dictionary: *const c_void,
    size: usize,
) {
    unsafe { (*c).reset_with_dictionary(format(f), bytes(dictionary, size)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_compress(
    c: *mut StreamCompressor,
    input: *const c_void,
    in_size: usize,
    out: *mut c_void,
    out_size: usize,
    f: c_int,
    in_used: *mut usize,
    out_used: *mut usize,
) -> c_int {
    unsafe {
        let result = (*c).compress(bytes(input, in_size), space(out, out_size), flush(f));
        let (read, written) = result.map_or((0, 0), |p| (p.read, p.written));
        tell(in_used, read);
        tell(out_used, written);
        result.map_or(NO_MEMORY, |p| p.status as c_int)
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_compress_chunk(
    c: *mut StreamCompressor,
    input: *mut *const c_void,
    in_size: *mut usize,
    f: c_int,
    out: *mut *const c_void,
    out_size: *mut usize,
) -> c_int {
    unsafe {
        let mut rest = bytes(*input, *in_size);
        let status = match (*c).next_chunk(&mut rest, flush(f)) {
            Ok(Some(chunk)) => {
                (*out, *out_size) = (chunk.as_ptr().cast(), chunk.len());
                Status::NeedsOutput
            }
            Ok(None) if (*c).is_done() => Status::Done,
            Ok(None) => Status::NeedsInput,
            Err(_) => return NO_MEMORY,
        };
        *input = (*input).byte_add(*in_size - rest.len());
        *in_size = rest.len();
        status as c_int
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_compress_bound(c: *const StreamCompressor, in_size: usize) -> usize {
    unsafe { (*c).compress_bound(in_size) }
}

#[unsafe(no_mangle)]
pub extern "C" fn zmash_decompressor_new() -> *mut Decompressor {
    to_heap(Decompressor::new)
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
                tell(in_used, done.read);
                tell(out_used, done.written);
                0
            }
            Err(e) => error(e),
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn zmash_stream_decompressor_new(f: c_int) -> *mut StreamDecompressor {
    to_heap(|| StreamDecompressor::new(format(f)))
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_decompressor_free(d: *mut StreamDecompressor) {
    if !d.is_null() {
        drop(unsafe { Box::from_raw(d) });
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_decompressor_reset(
    d: *mut StreamDecompressor,
    f: c_int,
    dictionary: *const c_void,
    size: usize,
) {
    unsafe { (*d).reset_with_dictionary(format(f), bytes(dictionary, size)) }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_decompress(
    d: *mut StreamDecompressor,
    input: *const c_void,
    in_size: usize,
    out: *mut c_void,
    out_size: usize,
    in_used: *mut usize,
    out_used: *mut usize,
) -> c_int {
    unsafe {
        let done = (*d).decompress(bytes(input, in_size), space(out, out_size));
        let (read, written, result) =
            done.map_or_else(|e| (0, 0, error(e)), |p| (p.read, p.written, p.status as c_int));
        tell(in_used, read);
        tell(out_used, written);
        result
    }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_stream_decompress_chunk(
    d: *mut StreamDecompressor,
    input: *mut *const c_void,
    in_size: *mut usize,
    out: *mut *const c_void,
    out_size: *mut usize,
) -> c_int {
    unsafe {
        let mut rest = bytes(*input, *in_size);
        let result = match (*d).next_chunk(&mut rest) {
            Ok(Some(chunk)) => {
                (*out, *out_size) = (chunk.as_ptr().cast(), chunk.len());
                Status::NeedsOutput as c_int
            }
            _ => (*d).result().map_or_else(error, |()| Status::Done as c_int),
        };
        *input = (*input).byte_add(*in_size - rest.len());
        *in_size = rest.len();
        result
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
