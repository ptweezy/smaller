//! What every module needs: little-endian numbers in byte slices, branch hints, and the constants of the format.
#![allow(dead_code)]

/// The little-endian number at `s[at..]`
#[inline(always)]
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn load16(s: &[u8], at: usize) -> u32 {
    u16::from_le_bytes(*s[at..].first_chunk().unwrap()) as u32
}
#[inline(always)]
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn load32(s: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(*s[at..].first_chunk().unwrap())
}
#[inline(always)]
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn load64(s: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(*s[at..].first_chunk().unwrap())
}
/// Writes N bytes to `s[at..]`, for example `put(s, at, v.to_le_bytes())`.
#[inline(always)]
#[cfg_attr(debug_assertions, track_caller)]
pub(crate) fn put<const N: usize>(s: &mut [u8], at: usize, bytes: [u8; N]) {
    *s[at..].first_chunk_mut().unwrap() = bytes;
}

/// Fills this with a byte. That's a function of its own, because where the compiler knows how many bytes there are, up to 512, it
/// writes down all the stores.
#[inline(never)]
pub(crate) fn set_bytes(to: &mut [u8], byte: u8) {
    to.fill(byte);
}

/// Tells the compiler which way a branch usually goes.
#[inline(always)]
pub(crate) fn likely(b: bool) -> bool {
    if !b {
        core::hint::cold_path();
    }
    b
}
#[inline(always)]
pub(crate) fn unlikely(b: bool) -> bool {
    if b {
        core::hint::cold_path();
    }
    b
}

/// In a loop, this keeps the compiler from unrolling it and from working on several rounds at once, which takes a lot of
/// room, for something that doesn't run often. It makes the compiler believe that memory changes here, but that costs
/// nothing where values are in registers or in arrays.
///
/// If the compiler knows that a loop has only a few rounds, it can still write all of them down, even 16 of a short loop.
/// Sometimes it is enough for that if it knows the largest number, for example from the length of an array. Slices that come
/// out of `black_box` hide both.
#[inline(always)]
pub(crate) fn no_unrolling() {
    core::hint::black_box(());
}

/// All bits if this is true. That's for places where an `if` would become a branch that CPUs can't predict.
#[inline(always)]
pub(crate) fn mask(b: bool) -> u32 {
    (b as u32).wrapping_neg()
}

pub(crate) const BLOCK_STORED: u32 = 0;
pub(crate) const BLOCK_STATIC: u32 = 1;
pub(crate) const BLOCK_DYNAMIC: u32 = 2;
pub(crate) const MIN_MATCH: usize = 3;
pub(crate) const MAX_MATCH: usize = 258;
pub(crate) const WINDOW_SIZE: usize = 32768;
pub(crate) const NUM_LITLEN: usize = 288;
pub(crate) const NUM_OFFSET: usize = 32;
pub(crate) const NUM_PRECODE: usize = 19;
pub(crate) const EOB: usize = 256;
pub(crate) const MAX_CODELEN: usize = 15;
pub(crate) const MAX_PRE_CODELEN: usize = 7;

/// Bytes that a zlib or gzip wrapper adds (without optional gzip fields)
pub(crate) const ZLIB_OVERHEAD: usize = 6;
pub(crate) const GZIP_OVERHEAD: usize = 18;
