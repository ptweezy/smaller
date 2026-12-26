// The checksums alone, from the checkout in ZSRC, as a library for the benchmark
#![allow(dead_code, unused_imports, unused_macros)]
extern crate alloc;
#[macro_use]
#[path = "../src/cpu.rs"]
mod cpu;
#[macro_use]
#[path = "../src/mem.rs"]
mod mem;
#[path = "../src/common.rs"]
mod common;
#[path = "../src/checksum/mod.rs"]
mod checksum;
#[derive(Clone, Copy)]
pub enum Format { Raw, Zlib, Gzip }

unsafe fn bytes<'a>(p: *const core::ffi::c_void, n: usize) -> &'a [u8] {
    if n == 0 { &[] } else { unsafe { core::slice::from_raw_parts(p.cast(), n) } }
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_crc32(crc: u32, p: *const core::ffi::c_void, n: usize) -> u32 {
    checksum::crc32(crc, unsafe { bytes(p, n) })
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zmash_adler32(adler: u32, p: *const core::ffi::c_void, n: usize) -> u32 {
    checksum::adler32(adler, unsafe { bytes(p, n) })
}
#[unsafe(no_mangle)]
pub extern "C" fn zmash_limit(mask: u32) {
    cpu::limit_cpu_features(mask)
}
#[unsafe(no_mangle)]
pub extern "C" fn zmash_features() -> u32 {
    cpu::cpu_features()
}
