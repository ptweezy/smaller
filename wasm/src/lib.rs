//! The library as a WebAssembly module. Only zmash.js calls these functions.
//!
//! A call goes like this: `room` returns the address where zmash.js puts the input, then `compress` or another function returns
//! the size of the output, and `output` its address. The memory for both stays as it is until the next call of `room`.
#![cfg(target_arch = "wasm32")]
#![no_std]

extern crate alloc;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::arch::wasm32::{memory_grow, memory_size, unreachable};
use core::cell::{Cell, RefCell, UnsafeCell};
use core::ptr::{null_mut, with_exposed_provenance_mut};
use core::slice;
use zmash::{Compressor, DecompressError, Decompressor, Format, MAX_LEVEL, compress_bound};

/// Hands out memory. The free pieces are in a list, in the order of their addresses, and none of them touches the next one. The
/// last one is everything that is left, up to the end of the address space. It gets its memory when that is needed. There are only
/// ever a few pieces, because the compressors and the decompressor keep what they have.
struct Memory {
    /// The list begins with a piece without any bytes.
    list: UnsafeCell<Piece>,
    /// Nothing has been written from this address on. A WebAssembly module's memory is 0 at first.
    clean: Cell<usize>,
}
struct Piece {
    size: usize,
    next: *mut Piece,
}
/// All sizes and addresses are multiples of this. Nothing here has to be aligned to more.
const UNIT: usize = 64;

impl Memory {
    /// Makes sure that there is memory up to this address. Returns false if there can't be that much.
    fn grow(end: usize) -> bool {
        let missing = end.div_ceil(65536).saturating_sub(memory_size(0));
        missing == 0 || memory_grow(0, missing) != usize::MAX
    }
    /// Takes the first `size` bytes of the free piece behind `before`, which has to be large enough. Returns null if there isn't
    /// enough memory.
    unsafe fn take(&self, before: *mut Piece, size: usize) -> *mut u8 {
        // SAFETY: both pieces are in the list, so nobody else uses them. What is left of one still belongs to it.
        unsafe {
            let piece = (*before).next;
            let Piece { size: all, next } = piece.read();
            if !next.is_null() && size == all {
                (*before).next = next;
                return piece.cast();
            }
            // The last piece needs memory for what gets taken and for what is written behind that.
            if next.is_null() && !(piece.addr() + UNIT).checked_add(size).is_some_and(Self::grow) {
                return null_mut();
            }
            (*before).next = piece.byte_add(size);
            (*before).next.write(Piece { size: all - size, next });
            self.clean.set(self.clean.get().max(piece.addr() + size + UNIT));
            piece.cast()
        }
    }
    /// The last free piece in front of this address, which isn't behind the last one of all
    unsafe fn before(&self, address: usize) -> *mut Piece {
        let mut before = self.list.get();
        // SAFETY: this goes through the list, and ends in front of the last piece at the latest.
        unsafe {
            while (*before).next.addr() < address {
                before = (*before).next;
            }
        }
        before
    }
}
// SAFETY: the module has no threads.
unsafe impl Sync for Memory {}
// SAFETY: no byte is both in the list and in use, or in use twice.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        unsafe extern "C" {
            /// The linker puts this behind the stack and the static data.
            static __heap_base: u8;
        }
        if l.align() > UNIT {
            return null_mut();
        }
        let size = l.size().next_multiple_of(UNIT);
        let mut before = self.list.get();
        // SAFETY: this goes through the list. At first, there is nothing in it, and nobody uses what lies behind the static data.
        unsafe {
            if (*before).next.is_null() {
                let start = (&raw const __heap_base).expose_provenance().next_multiple_of(UNIT);
                if !Self::grow(start + UNIT) {
                    return null_mut();
                }
                (*before).next = with_exposed_provenance_mut(start);
                (*before).next.write(Piece { size: start.wrapping_neg(), next: null_mut() });
            }
            loop {
                let piece = (*before).next;
                if piece.is_null() {
                    return null_mut();
                }
                if (*piece).size >= size {
                    return self.take(before, size);
                }
                before = piece;
            }
        }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        let clean = self.clean.get();
        // SAFETY: this only clears what belongs to the new block. From `clean` on, everything is still 0.
        unsafe {
            let p = self.alloc(l);
            if !p.is_null() {
                // At least the beginning, where a free piece says how large it is.
                p.write_bytes(0, clean.saturating_sub(p.addr()).max(UNIT).min(l.size()));
            }
            p
        }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let (p, mut size) = (p.cast::<Piece>(), l.size().next_multiple_of(UNIT));
        // SAFETY: nobody uses this memory any more, and the last piece lies above it.
        unsafe {
            let before = self.before(p.addr());
            let mut next = (*before).next;
            if p.addr() + size == next.addr() {
                size += (*next).size;
                next = (*next).next;
            }
            if before.addr() + (*before).size == p.addr() {
                before.write(Piece { size: (*before).size + size, next });
            } else {
                p.write(Piece { size, next });
                (*before).next = p;
            }
        }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let (old, new) = (l.size().next_multiple_of(UNIT), size.next_multiple_of(UNIT));
        let end = p.addr() + old;
        // SAFETY: both blocks are at least as large as what gets copied, and they are different ones.
        unsafe {
            // It can stay where it is if there is enough room behind it.
            let before = self.before(end);
            let behind = (*before).next;
            if new >= old
                && behind.addr() == end
                && (*behind).size >= new - old
                && !self.take(before, new - old).is_null()
            {
                return p;
            }
            let other = self.alloc(Layout::from_size_align_unchecked(size, l.align()));
            if !other.is_null() {
                other.copy_from_nonoverlapping(p, l.size().min(size));
                self.dealloc(p, l);
            }
            other
        }
    }
}
#[global_allocator]
static MEMORY: Memory = Memory { list: UnsafeCell::new(Piece { size: 0, next: null_mut() }), clean: Cell::new(0) };

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    unreachable()
}

struct State {
    /// One for each level that has been used
    compressors: [Option<Compressor>; MAX_LEVEL as usize + 1],
    decompressor: Decompressor,
    /// Only their capacity is used. Their length says how much has to stay when they get more room.
    input: Vec<u8>,
    output: Vec<u8>,
}
struct Shared(RefCell<State>);
// SAFETY: the module has no threads.
unsafe impl Sync for Shared {}
static STATE: Shared = Shared(RefCell::new(State {
    compressors: [const { None }; MAX_LEVEL as usize + 1],
    decompressor: Decompressor::new(),
    input: Vec::new(),
    output: Vec::new(),
}));

/// The first `size` bytes of a buffer's capacity. Returns None if there isn't enough memory.
fn bytes(v: &mut Vec<u8>, size: usize) -> Option<&mut [u8]> {
    v.try_reserve_exact(size.saturating_sub(v.len())).ok()?;
    // SAFETY: the capacity is large enough, and WebAssembly has no memory without a value: at first, everything is 0.
    Some(unsafe { slice::from_raw_parts_mut(v.as_mut_ptr(), size) })
}
fn format(f: u32) -> Format {
    match f {
        0 => Format::Raw,
        1 => Format::Zlib,
        _ => Format::Gzip,
    }
}

#[unsafe(no_mangle)]
extern "C" fn min_level() -> u32 {
    zmash::MIN_LEVEL
}
#[unsafe(no_mangle)]
extern "C" fn max_level() -> u32 {
    MAX_LEVEL
}

/// Forgets the last call, and returns the address for an input of `size` bytes, or 0 if there isn't enough memory. `level` is what
/// the call is for: compression with that level, or -1 for everything else.
#[unsafe(no_mangle)]
extern "C" fn room(level: i32, size: usize) -> usize {
    let s = &mut *STATE.0.borrow_mut();
    s.output = Vec::new();
    s.input = Vec::new();
    if level >= 0 {
        let Some(c) = s.compressors.get_mut(level as usize) else { return 0 };
        *c = c.take().or_else(|| Compressor::new(level as u32));
        if c.is_none() {
            return 0;
        }
    }
    bytes(&mut s.input, size).map_or(0, |input| input.as_ptr().addr())
}
#[unsafe(no_mangle)]
extern "C" fn output() -> usize {
    STATE.0.borrow().output.as_ptr().addr()
}

/// Compresses the input. Returns the size of the output, or 0 if there isn't enough memory.
#[unsafe(no_mangle)]
extern "C" fn compress(level: usize, f: u32, size: usize) -> usize {
    let s = &mut *STATE.0.borrow_mut();
    let f = format(f);
    let Some(Some(c)) = s.compressors.get_mut(level) else { return 0 };
    let (Some(input), Some(output)) = (bytes(&mut s.input, size), bytes(&mut s.output, compress_bound(f, size))) else {
        return 0;
    };
    c.compress(f, input, output).unwrap_or(0)
}

const BAD_DATA: isize = -1;
const TRUNCATED: isize = -2;
const TOO_LARGE: isize = -3;
const NO_MEMORY: isize = -4;

/// Decompresses the input: one stream, or for gzip, any number of members. Returns the size of the output, or one of the errors.
/// `guess` is how large the output probably is, and `max` how large it may be.
#[unsafe(no_mangle)]
extern "C" fn decompress(f: u32, size: usize, guess: usize, max: usize) -> isize {
    let s = &mut *STATE.0.borrow_mut();
    let f = format(f);
    let Some(input) = bytes(&mut s.input, size) else { return NO_MEMORY };
    let most = max.min(isize::MAX as usize); // No buffer can be larger.
    let mut room = guess.min(most);
    // If the end of a gzip file is missing, the guess can be anything. So it isn't an error yet if there is less memory than that.
    while room > 1 << 20 && bytes(&mut s.output, room).is_none() {
        room /= 2;
    }
    let (mut read, mut written) = (0, 0);
    loop {
        // SAFETY: that many bytes have been written.
        unsafe { s.output.set_len(written) };
        let Some(output) = bytes(&mut s.output, room) else { return NO_MEMORY };
        match s.decompressor.decompress(f, &input[read..], &mut output[written..]) {
            Ok(done) => {
                read += done.read;
                written += done.written;
                if read == size {
                    return written as isize;
                }
                // Something else is behind the stream if it isn't gzip, or if this isn't how a member begins.
                if f != Format::Gzip || !input[read..].iter().zip(&[0x1f, 0x8b]).all(|(a, b)| a == b) {
                    return BAD_DATA;
                }
            }
            // This member starts again with more room: twice as much, or if there isn't enough memory for that, something in
            // between. Those in front of it are done.
            Err(DecompressError::NoSpace) if room < most => {
                let mut more = room.saturating_mul(2).max(1 << 16).min(most) - room;
                while bytes(&mut s.output, room + more).is_none() {
                    more /= 2;
                    if more <= room / 16 {
                        return NO_MEMORY;
                    }
                }
                room += more;
            }
            Err(DecompressError::NoSpace) => return if most < max { NO_MEMORY } else { TOO_LARGE },
            Err(DecompressError::BadData) => return BAD_DATA,
            Err(DecompressError::Truncated) => return TRUNCATED,
            Err(DecompressError::NoMemory) => return NO_MEMORY,
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn crc32(crc: u32, size: usize) -> u32 {
    bytes(&mut STATE.0.borrow_mut().input, size).map_or(0, |input| zmash::crc32(crc, input))
}
#[unsafe(no_mangle)]
extern "C" fn adler32(adler: u32, size: usize) -> u32 {
    bytes(&mut STATE.0.borrow_mut().input, size).map_or(0, |input| zmash::adler32(adler, input))
}
