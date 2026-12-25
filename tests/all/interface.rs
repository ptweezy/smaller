//! What the documentation promises about the interface, and what programs rely on without asking: no memory, little stack,
//! several threads.
use crate::util::check::FORMATS;
use crate::util::harness::{all_cases, alone, small};
use crate::util::random;
use crate::util::rng::Rng;
use crate::util::stream::wrap;
use crate::util::{data, subject};
use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::hint::black_box;
use zmash::DecompressError::{BadData, NoMemory, NoSpace, Truncated};
use zmash::{Compressor, Decompressed, Decompressor, Format, MAX_LEVEL, MIN_LEVEL};

/// The memory of this program. It can run out.
struct Memory;
thread_local! {
    /// How many more allocations this thread gets
    static LEFT: Cell<usize> = const { Cell::new(usize::MAX) };
    /// Allocations that haven't been given back
    static IN_USE: Cell<isize> = const { Cell::new(0) };
}
fn allowed() -> bool {
    let left = LEFT.get();
    if left != usize::MAX && left != 0 {
        LEFT.set(left - 1);
    }
    IN_USE.set(IN_USE.get() + (left != 0) as isize);
    left != 0
}
// SAFETY: it does what the system's allocator does, or returns null, which is always allowed.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SAFETY: the caller promises the same as this needs, here and below.
        if allowed() { unsafe { System.alloc(l) } } else { std::ptr::null_mut() }
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        // SAFETY: see above
        if allowed() { unsafe { System.alloc_zeroed(l) } } else { std::ptr::null_mut() }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        IN_USE.set(IN_USE.get() - 1);
        // SAFETY: see above
        unsafe { System.dealloc(p, l) }
    }
}
#[global_allocator]
static MEMORY: Memory = Memory;

/// Runs this with so many allocations. After those, there is no memory left.
fn with_allocations<R>(n: usize, f: impl FnOnce() -> R) -> R {
    let (mut f, mut r) = (Some(f), None);
    let mut call = || r = f.take().map(|f| f());
    LEFT.set(n);
    // The compiler may assume that an allocation changes none of our variables, so it must not know what this calls.
    black_box::<&mut dyn FnMut()>(&mut call)();
    LEFT.set(usize::MAX);
    r.unwrap()
}

#[test]
fn usual() {
    fn can_change_threads<T: Send + Sync>() {}
    can_change_threads::<Decompressor>();
    can_change_threads::<Compressor>();
    const NEW: Decompressor = Decompressor::new();
    let plain = b"This is a test. This is only a test.";
    for format in FORMATS {
        let packed = Compressor::new(MIN_LEVEL).unwrap().compress_to_vec(format, plain);
        let mut out = [0; 36];
        let done = { NEW }.decompress(format, &packed, &mut out);
        assert_eq!(done, Ok(Decompressed { read: packed.len(), written: 36 }));
        assert_eq!(&out, plain);
        // The largest size that a slice can have
        assert!(zmash::compress_bound(format, isize::MAX as usize) > isize::MAX as usize);
    }
    let r = &mut Rng::new(1);
    for level in MIN_LEVEL..=MAX_LEVEL {
        let mut c = Compressor::new(level).unwrap();
        for n in [0, 1, 100, if small() { 1000 } else { 100_000 }] {
            let (plain, format) = (data::any(r, n), r.pick(&FORMATS));
            let mut out = vec![0; zmash::compress_bound(format, n)];
            let size = c.compress(format, &plain, &mut out).unwrap();
            assert!(c.compress_to_vec(format, &plain) == out[..size], "level {level}, {n} bytes");
        }
    }
    for (a, b) in [(BadData, "invalid"), (Truncated, "too early"), (NoSpace, "too small"), (NoMemory, "memory")] {
        assert!(a.to_string().contains(b));
    }
    assert!(zmash::NoSpace.to_string().contains("too small"));
}

/// The bound is the largest size that is possible, and not just a safe guess: level 0 makes exactly that.
#[test]
fn bound() {
    let mut c = subject::Compressor::new(0).unwrap();
    for n in [0, 1, 65534, 65535, 65536, 2 * 65535, 2 * 65535 + 1].into_iter().take(if small() { 2 } else { 7 }) {
        for format in FORMATS {
            let mut out = vec![0; subject::compress_bound(format, n) + 100];
            assert_eq!(c.compress(format, &vec![0; n], &mut out), Some(out.len() - 100), "{n} bytes");
        }
    }
}

/// The header for C says the same as the crate.
#[test]
fn header_for_c() {
    let header = include_str!("../../capi/include/zmash.h");
    let value = |name: &str| {
        let start = format!("#define ZMASH_{name} ");
        header.lines().find_map(|l| l.strip_prefix(&start)).unwrap_or_else(|| panic!("no {name}")).trim_matches('"')
    };
    assert_eq!(value("VERSION"), env!("CARGO_PKG_VERSION"));
    assert_eq!((value("MIN_LEVEL").parse(), value("MAX_LEVEL").parse()), (Ok(MIN_LEVEL), Ok(MAX_LEVEL)));
}

/// How many allocations `f` needs. With fewer, it has to return `None`, and give back what it got.
fn needs<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> usize {
    for n in 0.. {
        let before = IN_USE.get();
        // The compiler can leave out an allocation that nobody uses.
        if with_allocations(n, || black_box(f()).is_some()) {
            assert_eq!(IN_USE.get(), before, "{what} leaks memory");
            return n;
        }
        assert_eq!(IN_USE.get(), before, "{what} leaks memory if there is only enough for {n} allocations");
    }
    unreachable!()
}

/// Without memory, there is no compressor, and a decompressor says so when it needs some. Once they have theirs, they never need
/// more. (tests/capi.c does this for C.)
#[test]
fn no_memory() {
    if !subject::is_crate() {
        return;
    }
    // A static block with the letter a
    const TINY: [u8; 3] = [0x4b, 4, 0];
    all_cases(1, |t| {
        let mut a = [0; 2];
        let n = needs("a tiny stream", || Decompressor::new().decompress(Format::Raw, &TINY, &mut a).ok());
        assert_eq!((n, a[0]), (0, b'a'));
        // This takes all there is: tables for a block with codes of its own, and buffers for a small output.
        let s = random::large_block(&mut t.rng, if small() { 500 } else { 1500 });
        let mut out = vec![0; s.out.len()];
        let mut try_with = |d: &mut Decompressor, n| {
            let result = with_allocations(n, || d.decompress(Format::Raw, &s.bytes, &mut out));
            assert!(result == Err(NoMemory) || result.is_ok() && out == s.out);
            result.ok()
        };
        let n = needs("a decompressor", || {
            let left = LEFT.get();
            try_with(&mut Decompressor::new(), left)
        });
        assert!(n > 0, "this doesn't notice allocations");
        // It keeps what it got.
        let mut d = Decompressor::new();
        let tries = (0..).find(|_| try_with(&mut d, 1).is_some());
        assert_eq!(tries, Some(n - 1));

        for level in MIN_LEVEL..=MAX_LEVEL {
            needs(&format!("Compressor::new({level})"), || Compressor::new(level));
            let mut c = Compressor::new(level).unwrap();
            for n in [0, 1, 1000, if small() { 2000 } else { 300_000 }] {
                let (plain, format) = (data::any(&mut t.rng, n), t.rng.pick(&FORMATS));
                let mut packed = vec![0; zmash::compress_bound(format, n)];
                let mut out = vec![0; n];
                with_allocations(0, || {
                    let size = c.compress(format, &plain, &mut packed).unwrap();
                    let _ = c.compress(format, &plain, &mut packed[size..][..0]);
                    zmash::crc32(0, &plain);
                    zmash::adler32(1, &plain);
                });
                let size = c.compress(format, &plain, &mut packed).unwrap();
                let done = with_allocations(0, || d.decompress(format, &packed[..size], &mut out));
                assert_eq!(done, Ok(Decompressed { read: size, written: n }));
            }
        }
        for _ in 0..if small() { 2 } else { 100 } {
            let s = random::valid(&mut t.rng, if small() { 500 } else { 100_000 });
            let mut out = vec![0; s.out.len()];
            let done = with_allocations(0, || d.decompress(Format::Raw, &s.bytes, &mut out));
            assert!(done.is_ok() && out == s.out);
            let _ = with_allocations(0, || d.decompress(Format::Raw, &s.bytes[..s.bytes.len() / 2], &mut out));
        }
    });
}

/// Threads can have little stack: 128 KB is usual with musl, and embedded systems have less.
const STACK: usize = 48 << 10;

#[test]
fn small_stack() {
    all_cases(1, |t| {
        let size = if small() { 2000 } else { 1_000_000 };
        let s = random::large_block(&mut t.rng, size);
        let plain = data::make(&mut t.rng, 3, size);
        let (mut out, mut packed) = (vec![0; s.out.len()], vec![0; 2 * size + 100]);
        for &v in &t.variants {
            subject::limit_features(v);
            let work = || {
                let mut d = subject::Decompressor::new();
                d.decompress(Format::Raw, &s.bytes, &mut out).unwrap();
                for level in subject::levels() {
                    let mut c = subject::Compressor::new(level).unwrap();
                    let n = c.compress(Format::Gzip, &plain, &mut packed).unwrap();
                    d.decompress(Format::Gzip, &packed[..n], &mut vec![0; size]).unwrap();
                }
            };
            std::thread::scope(|scope| {
                let thread = std::thread::Builder::new().stack_size(STACK).spawn_scoped(scope, work).unwrap();
                thread.join().unwrap_or_else(|_| panic!("it fails in a thread, features {v:#x}"));
            });
        }
        subject::limit_features(!0);
    });
}

/// Every thread has its own compressor and decompressor. If nothing else has run before, they also find out at the same
/// time what the CPU can do.
#[test]
fn threads() {
    let _alone = alone();
    let (size, count) = if small() { (300, 2) } else { (100_000, 60) };
    std::thread::scope(|scope| {
        for k in 0..if small() { 3 } else { 8 } {
            scope.spawn(move || {
                let r = &mut Rng::for_case(1, "threads", k);
                let mut d = subject::Decompressor::new();
                let mut compressors: Vec<_> = subject::levels().map(|l| subject::Compressor::new(l).unwrap()).collect();
                for _ in 0..count {
                    let format = r.pick(&FORMATS);
                    let s = random::valid(r, size);
                    let c = r.below(compressors.len());
                    let mut packed = vec![0; subject::compress_bound(format, s.out.len())];
                    let n = compressors[c].compress(format, &s.out, &mut packed).unwrap();
                    packed.truncate(n);
                    for stream in [wrap(format, &s.bytes, &s.out), packed] {
                        let mut out = vec![0; s.out.len()];
                        let done = d.decompress(format, &stream, &mut out);
                        assert_eq!(done, Ok(Decompressed { read: stream.len(), written: s.out.len() }));
                        assert!(out == s.out, "wrong output in thread {k}");
                    }
                }
            });
        }
    });
}

/// A decompressor that is kept for a long time sees streams of all kinds, and fails now and then.
#[test]
fn long_life() {
    all_cases(1, |t| {
        let mut d = subject::Decompressor::new();
        for _ in 0..if small() { 4 } else { 3000 } {
            let s = random::valid(&mut t.rng, if small() { 500 } else { 3000 });
            let n = if t.rng.one_in(3) { t.rng.below(s.bytes.len()) } else { s.bytes.len() };
            let mut out: Vec<u8> = s.out.iter().map(|b| !b).collect();
            let done = d.decompress(Format::Raw, &s.bytes[..n], &mut out);
            if n < s.bytes.len() {
                assert_eq!(done, Err(Truncated));
            } else {
                assert_eq!(done, Ok(Decompressed { read: n, written: s.out.len() }));
                assert!(out == s.out, "wrong output from a decompressor that isn't new");
            }
        }
    });
}
