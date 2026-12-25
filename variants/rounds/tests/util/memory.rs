//! Buffers whose neighbourhood can't be touched unnoticed

/// Where a buffer lies
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// Right in front of memory that can't be accessed
    End,
    /// Right behind such memory
    Start,
    /// So many bytes behind the start, between bytes that are checked afterwards
    Middle(usize),
}

/// Bytes on both sides of a buffer that have to stay the same
const CANARY: usize = 320;

#[cfg(all(unix, not(miri)))]
mod map {
    use std::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn mmap(p: *mut c_void, n: usize, prot: c_int, flags: c_int, file: c_int, at: isize) -> *mut c_void;
        fn mprotect(p: *mut c_void, n: usize, prot: c_int) -> c_int;
        fn munmap(p: *mut c_void, n: usize) -> c_int;
        fn getpagesize() -> c_int;
    }
    const NONE: c_int = 0;
    const READ_WRITE: c_int = 3;
    const SHARED: c_int = 1;
    const PRIVATE: c_int = 2;
    const FIXED: c_int = 0x10;
    const ANONYMOUS: c_int = if cfg!(target_os = "macos") { 0x1000 } else { 0x20 };

    pub fn page() -> usize {
        // SAFETY: this is always allowed.
        unsafe { getpagesize() as usize }
    }

    /// Memory with an inaccessible page on both sides
    pub struct Guarded {
        whole: *mut u8,
        whole_size: usize,
    }
    impl Guarded {
        pub fn new(size: usize) -> Guarded {
            // SAFETY: all of it becomes accessible.
            unsafe { Guarded::with_file(size, None, 0, 0..0) }
        }
        /// The start of this file fills the memory from `at` on, again and again.
        ///
        /// # Safety
        /// The caller has to know that the same bytes are there more than once.
        pub unsafe fn with_file(
            size: usize,
            file: Option<&std::fs::File>,
            unit: usize,
            at: std::ops::Range<usize>,
        ) -> Guarded {
            use std::os::fd::AsRawFd;
            let size = size.next_multiple_of(page());
            let whole_size = size + 2 * page();
            assert!([unit, at.start, at.end].iter().all(|n| n.is_multiple_of(page())) && at.end <= size);
            assert!(at.len().is_multiple_of(unit.max(1)), "the last one doesn't fit");
            // SAFETY: the system chooses where the memory lies, and everything else stays inside of that.
            unsafe {
                let whole = mmap(std::ptr::null_mut(), whole_size, NONE, PRIVATE | ANONYMOUS, -1, 0);
                assert!(whole as isize != -1, "mmap failed");
                let start = whole.cast::<u8>().add(page());
                for part in [0..at.start, at.end..size] {
                    if !part.is_empty() {
                        assert_eq!(
                            mprotect(start.add(part.start).cast(), part.len(), READ_WRITE),
                            0,
                            "mprotect failed"
                        );
                    }
                }
                for i in at.step_by(unit.max(1)) {
                    let p = start.add(i).cast();
                    let q = mmap(p, unit, READ_WRITE, SHARED | FIXED, file.unwrap().as_raw_fd(), 0);
                    assert!(q == p, "mmap failed");
                }
                Guarded { whole: whole.cast(), whole_size }
            }
        }
        pub fn bytes(&mut self) -> &mut [u8] {
            // SAFETY: `with_file` has made all but the first and the last page accessible, and nobody else has a pointer.
            unsafe { std::slice::from_raw_parts_mut(self.whole.add(page()), self.whole_size - 2 * page()) }
        }
    }
    impl Drop for Guarded {
        fn drop(&mut self) {
            // SAFETY: this is what mmap() returned, and no slice of it can be left.
            unsafe { munmap(self.whole.cast(), self.whole_size) };
        }
    }
}
#[cfg(all(unix, not(miri)))]
pub use map::Guarded;

/// Without mmap(), there is only the check of the bytes around a buffer.
#[cfg(not(all(unix, not(miri))))]
pub struct Guarded(Vec<u8>);
#[cfg(not(all(unix, not(miri))))]
impl Guarded {
    pub fn new(size: usize) -> Guarded {
        Guarded(vec![0; size])
    }
    pub fn bytes(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

/// A buffer that can be used for many sizes
pub struct Buffer {
    pub memory: Guarded,
    /// Where the bytes lie that the last call of [`at`](Self::at) returned
    pub now: std::ops::Range<usize>,
    canary: std::ops::Range<usize>,
}

impl Buffer {
    pub fn new(max: usize) -> Buffer {
        let size = if cfg!(miri) { 0 } else { max + 2 * CANARY + 64 };
        Buffer { memory: Guarded::new(size), now: 0..0, canary: 0..0 }
    }

    /// `n` bytes there. What they contain is left over from earlier.
    pub fn at(&mut self, place: Place, n: usize) -> &mut [u8] {
        if cfg!(miri) {
            // Miri knows where memory ends, so every use gets some of its own.
            *self = Buffer { memory: Guarded::new(n), now: 0..n, canary: 0..n };
            return self.memory.bytes();
        }
        let all = self.memory.bytes().len();
        assert!(n + 2 * CANARY + 64 <= all, "{n} bytes don't fit");
        let edge = if cfg!(unix) { 0 } else { CANARY };
        let from = match place {
            Place::End => all - edge - n,
            Place::Start => edge,
            Place::Middle(at) => CANARY + at % 64,
        };
        self.now = from..from + n;
        self.canary = from.saturating_sub(CANARY)..(from + n + CANARY).min(all);
        let bytes = self.memory.bytes();
        bytes[self.canary.start..from].fill(0xa5);
        bytes[from + n..self.canary.end].fill(0xa5);
        &mut bytes[self.now.clone()]
    }
    /// The bytes from the last call of [`at`](Self::at)
    pub fn now(&mut self) -> &mut [u8] {
        &mut self.memory.bytes()[self.now.clone()]
    }
    /// Whether nothing around them has changed
    pub fn intact(&mut self) -> bool {
        let (now, canary) = (self.now.clone(), self.canary.clone());
        let bytes = self.memory.bytes();
        let same = |from: usize, to: usize| bytes[from..to] == [0xa5; CANARY][..to - from];
        same(canary.start, now.start) && same(now.end, canary.end)
    }
}
