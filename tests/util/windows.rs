//! What memory.rs and check.rs do with mmap() and signals elsewhere
use std::ffi::{CStr, c_char, c_void};
use std::ops::Range;
use std::os::windows::io::AsRawHandle;
use std::ptr::{null, null_mut};

type Pointer = *mut c_void;
type VirtualAlloc2 = unsafe extern "system" fn(Pointer, Pointer, usize, u32, u32, *const c_void, u32) -> Pointer;
type MapViewOfFile3 =
    unsafe extern "system" fn(Pointer, Pointer, Pointer, u64, usize, u32, u32, *const c_void, u32) -> Pointer;
unsafe extern "system" {
    fn GetModuleHandleA(name: *const c_char) -> Pointer;
    fn GetProcAddress(module: Pointer, name: *const c_char) -> Pointer;
    fn VirtualFree(p: Pointer, n: usize, kind: u32) -> i32;
    fn UnmapViewOfFile(p: *const c_void) -> i32;
    fn CreateFileMappingA(
        file: Pointer,
        a: *const c_void,
        protect: u32,
        high: u32,
        low: u32,
        name: *const c_char,
    ) -> Pointer;
    fn CloseHandle(h: Pointer) -> i32;
    fn SetUnhandledExceptionFilter(f: extern "system" fn(*const *const u32) -> i32) -> Pointer;
}

const RESERVE: u32 = 0x2000;
const COMMIT: u32 = 0x1000;
const RELEASE: u32 = 0x8000;
/// Reserved memory that can be cut into parts, and these replaced one by one. Only this way can the same file be in several
/// places next to each other. It needs Windows 10 (1803).
const RESERVE_PLACEHOLDER: u32 = 0x4_0000;
const REPLACE_PLACEHOLDER: u32 = 0x4000;
const PRESERVE_PLACEHOLDER: u32 = 2;
const NO_ACCESS: u32 = 1;
const READ_WRITE: u32 = 4;

/// Files can only be at multiples of this. (Pages have 4 KB, so the memory in front of and behind a buffer starts as exactly
/// as elsewhere.)
const PAGE: usize = 1 << 16;

fn find(name: &CStr) -> Pointer {
    // SAFETY: both get valid strings, and every program has loaded this DLL.
    let p = unsafe { GetProcAddress(GetModuleHandleA(c"kernelbase.dll".as_ptr()), name.as_ptr()) };
    assert!(!p.is_null(), "this Windows is too old: there is no {name:?}");
    p
}
fn done(ok: bool, what: &str) {
    assert!(ok, "{what} failed: {}", std::io::Error::last_os_error());
}

/// Memory with an inaccessible part on both sides
pub struct Guarded {
    start: *mut u8,
    size: usize,
    /// Everything that has to be given back, and whether it is a file
    parts: Vec<(Pointer, bool)>,
}
impl Guarded {
    pub fn new(size: usize) -> Guarded {
        // SAFETY: all of it becomes accessible.
        unsafe { Guarded::with_file(size, None, 0, 0..0) }
    }
    /// The first `unit` bytes of this file fill the memory from `at` on, again and again.
    ///
    /// # Safety
    /// The caller has to know that the same bytes are there more than once.
    pub unsafe fn with_file(size: usize, file: Option<&std::fs::File>, unit: usize, at: Range<usize>) -> Guarded {
        let size = size.next_multiple_of(PAGE);
        assert!([unit, at.start, at.end].iter().all(|n| n.is_multiple_of(PAGE)) && at.end <= size);
        // In the order of their addresses, because a part is always cut off from a larger one.
        let mut pieces = vec![(0..at.start, false)];
        pieces.extend(at.clone().step_by(unit.max(1)).map(|i| (i..at.end.min(i + unit), true)));
        pieces.push((at.end..size, false));
        // SAFETY: the types are those from the documentation. The system chooses where the memory lies, and everything else stays
        // inside of that.
        unsafe {
            let alloc: VirtualAlloc2 = std::mem::transmute(find(c"VirtualAlloc2"));
            let map: MapViewOfFile3 = std::mem::transmute(find(c"MapViewOfFile3"));
            let section = file.map(|f| CreateFileMappingA(f.as_raw_handle(), null(), READ_WRITE, 0, 0, null()));
            done(section != Some(null_mut()), "CreateFileMappingA");

            let kind = RESERVE | RESERVE_PLACEHOLDER;
            let whole = alloc(null_mut(), null_mut(), size + 2 * PAGE, kind, NO_ACCESS, null(), 0);
            done(!whole.is_null(), "VirtualAlloc2");
            let cut = |p, n| done(VirtualFree(p, n, RELEASE | PRESERVE_PLACEHOLDER) != 0, "VirtualFree");
            cut(whole, PAGE);
            let start = whole.cast::<u8>().add(PAGE);
            let mut parts = vec![(whole, false)];
            for (piece, is_file) in pieces.into_iter().filter(|(piece, _)| !piece.is_empty()) {
                let (p, n) = (start.add(piece.start).cast(), piece.len());
                cut(p, n);
                let q = if is_file {
                    map(section.unwrap(), null_mut(), p, 0, n, REPLACE_PLACEHOLDER, READ_WRITE, null(), 0)
                } else {
                    alloc(null_mut(), p, n, RESERVE | COMMIT | REPLACE_PLACEHOLDER, READ_WRITE, null(), 0)
                };
                done(q == p, "using a part of the memory");
                parts.push((p, is_file));
            }
            parts.push((start.add(size).cast(), false));
            section.map(|s| CloseHandle(s));
            Guarded { start, size, parts }
        }
    }
    pub fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: `with_file` has made all of this accessible, and nobody else has a pointer.
        unsafe { std::slice::from_raw_parts_mut(self.start, self.size) }
    }
}
impl Drop for Guarded {
    fn drop(&mut self) {
        for &(p, file) in &self.parts {
            // SAFETY: these are the parts from `with_file`, and no slice of them can be left.
            unsafe { if file { UnmapViewOfFile(p) } else { VirtualFree(p, 0, RELEASE) } };
        }
    }
}

/// Crashes say what was being checked, like signals do elsewhere.
pub fn report_crashes() {
    extern "system" fn handler(what: *const *const u32) -> i32 {
        // SAFETY: it starts with a pointer to a structure that starts with the number.
        super::check::crashed(&format!("exception {:#x}", unsafe { **what }));
    }
    // SAFETY: the handler doesn't return.
    unsafe { SetUnhandledExceptionFilter(handler) };
}
