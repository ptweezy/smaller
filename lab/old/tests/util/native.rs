//! C libraries that are loaded at run time: zlib, and others that are wrapped by `bench/library.h`
use std::ffi::{CStr, CString, c_char, c_int, c_uint, c_ulong, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicPtr, Ordering::Relaxed};
use zmash::Format;

/// Returns the library's handle, or says why there is none.
#[cfg(unix)]
fn open(path: &CStr) -> Result<*mut c_void, String> {
    unsafe extern "C" {
        fn dlopen(name: *const c_char, flags: c_int) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }
    // RTLD_NOW
    const NOW: c_int = if cfg!(target_os = "haiku") {
        1
    } else if cfg!(all(target_os = "android", target_pointer_width = "32")) {
        0
    } else {
        2
    };
    // SAFETY: a valid string. What the library does when it is loaded is up to whoever names it.
    unsafe {
        let handle = dlopen(path.as_ptr(), NOW);
        if handle.is_null() { Err(CStr::from_ptr(dlerror()).to_string_lossy().into()) } else { Ok(handle) }
    }
}
#[cfg(windows)]
fn open(path: &CStr) -> Result<*mut c_void, String> {
    unsafe extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    }
    // SAFETY: as above
    let handle = unsafe { LoadLibraryA(path.as_ptr()) };
    if handle.is_null() { Err(format!("can't load {path:?}")) } else { Ok(handle) }
}
/// WebAssembly can't load any.
#[cfg(not(any(unix, windows)))]
fn open(path: &CStr) -> Result<*mut c_void, String> {
    Err(format!("{path:?}: there are no shared libraries here"))
}
#[cfg(not(any(unix, windows)))]
unsafe fn find(_: *mut c_void, _: *const c_char) -> *mut c_void {
    null_mut()
}
#[cfg(unix)]
unsafe extern "C" {
    #[link_name = "dlsym"]
    fn find(library: *mut c_void, name: *const c_char) -> *mut c_void;
}
#[cfg(windows)]
unsafe extern "system" {
    #[link_name = "GetProcAddress"]
    fn find(library: *mut c_void, name: *const c_char) -> *mut c_void;
}

pub struct Library {
    handle: *mut c_void,
}
impl Library {
    pub fn open(path: &str) -> Result<Library, String> {
        open(&CString::new(path).unwrap()).map(|handle| Library { handle })
    }
    /// # Safety
    /// T has to be a pointer of the type that the symbol really has.
    pub unsafe fn get<T: Copy>(&self, name: &str) -> Option<T> {
        const { assert!(size_of::<T>() == size_of::<*mut c_void>()) };
        let name = CString::new(name).unwrap();
        // SAFETY: the handle is valid, since libraries are never closed; T is up to the caller.
        unsafe {
            let p = find(self.handle, name.as_ptr());
            if p.is_null() { None } else { Some(std::mem::transmute_copy(&p)) }
        }
    }
}

#[repr(C)]
struct Stream {
    next_in: *const u8,
    avail_in: c_uint,
    total_in: c_ulong,
    next_out: *mut u8,
    avail_out: c_uint,
    total_out: c_ulong,
    msg: *const c_char,
    state: *mut c_void,
    zalloc: *mut c_void,
    zfree: *mut c_void,
    opaque: *mut c_void,
    data_type: c_int,
    adler: c_ulong,
    reserved: c_ulong,
}
impl Stream {
    fn new() -> Box<Stream> {
        Box::new(Stream {
            next_in: null(),
            avail_in: 0,
            total_in: 0,
            next_out: null_mut(),
            avail_out: 0,
            total_out: 0,
            msg: null(),
            state: null_mut(),
            zalloc: null_mut(),
            zfree: null_mut(),
            opaque: null_mut(),
            data_type: 0,
            adler: 0,
            reserved: 0,
        })
    }
}

type Version = extern "C" fn() -> *const c_char;
type InflateInit2 = unsafe extern "C" fn(*mut Stream, c_int, *const c_char, c_int) -> c_int;
type DeflateInit2 = unsafe extern "C" fn(*mut Stream, c_int, c_int, c_int, c_int, c_int, *const c_char, c_int) -> c_int;
type Run = unsafe extern "C" fn(*mut Stream, c_int) -> c_int;
type SetDictionary = unsafe extern "C" fn(*mut Stream, *const u8, c_uint) -> c_int;
type End = unsafe extern "C" fn(*mut Stream) -> c_int;
type Checksum = unsafe extern "C" fn(c_ulong, *const u8, c_uint) -> c_ulong;

const OK: c_int = 0;
const STREAM_END: c_int = 1;
const NEED_DICT: c_int = 2;
const DATA_ERROR: c_int = -3;
const BUF_ERROR: c_int = -5;
const FINISH: c_int = 4;

/// What zlib says about a stream
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Valid {
        read: usize,
        written: usize,
    },
    Invalid,
    /// It needs more input or more room.
    More,
}

pub struct Zlib {
    pub version: String,
    version_ptr: *const c_char,
    inflate_init2: InflateInit2,
    inflate: Run,
    inflate_reset: End,
    inflate_end: End,
    deflate_init2: DeflateInit2,
    deflate: Run,
    deflate_end: End,
    deflate_set_dictionary: SetDictionary,
    crc32: Checksum,
    adler32: Checksum,
    /// One for each format
    inflaters: [Box<Stream>; 3],
}

/// How zlib compresses
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub level: i32,
    pub strategy: i32,
    pub mem: i32,
    pub window_bits: i32,
}

fn window(format: Format, bits: i32) -> i32 {
    match format {
        Format::Raw => -bits,
        Format::Zlib => bits,
        Format::Gzip => bits + 16,
    }
}

impl Zlib {
    /// The library that ZLIB names, or else the system's. `None` if ZLIB is "none", or on Windows, which has none.
    pub fn load() -> Option<Zlib> {
        let named = std::env::var("ZLIB").ok();
        if named.as_deref() == Some("none") {
            return None;
        }
        let places = match &named {
            Some(path) => vec![path.as_str()],
            None if cfg!(windows) => return None,
            None => vec!["libz.so.1", "libz.so", "/usr/lib/libz.1.dylib"],
        };
        let mut errors = String::new();
        for path in places {
            match Library::open(path) {
                Ok(l) => return Some(Zlib::from(&l)),
                Err(e) => errors += &format!("{e}\n"),
            }
        }
        panic!(
            "{errors}zlib isn't there. Set ZLIB to the path of a shared library, or to \"none\" to test without it."
        );
    }

    fn from(l: &Library) -> Zlib {
        // SAFETY: these are the types that zlib.h declares.
        unsafe {
            let version: Version = l.get("zlibVersion").expect("this isn't zlib");
            let version_ptr = version();
            let mut z = Zlib {
                version: CStr::from_ptr(version_ptr).to_string_lossy().into(),
                version_ptr,
                inflate_init2: l.get("inflateInit2_").unwrap(),
                inflate: l.get("inflate").unwrap(),
                inflate_reset: l.get("inflateReset").unwrap(),
                inflate_end: l.get("inflateEnd").unwrap(),
                deflate_init2: l.get("deflateInit2_").unwrap(),
                deflate: l.get("deflate").unwrap(),
                deflate_end: l.get("deflateEnd").unwrap(),
                deflate_set_dictionary: l.get("deflateSetDictionary").unwrap(),
                crc32: l.get("crc32").unwrap(),
                adler32: l.get("adler32").unwrap(),
                inflaters: [Stream::new(), Stream::new(), Stream::new()],
            };
            for (s, format) in z.inflaters.iter_mut().zip([Format::Raw, Format::Zlib, Format::Gzip]) {
                let r = (z.inflate_init2)(&mut **s, window(format, 15), version_ptr, size_of::<Stream>() as c_int);
                assert_eq!(r, OK, "inflateInit2");
            }
            z
        }
    }

    pub fn decompress(&mut self, format: Format, input: &[u8], output: &mut [u8]) -> Answer {
        let s = &mut *self.inflaters[format as usize];
        let mut none = 0;
        // SAFETY: the stream is initialized, and the pointers and sizes belong together.
        unsafe {
            assert_eq!((self.inflate_reset)(s), OK, "inflateReset");
            s.next_in = input.as_ptr();
            s.avail_in = input.len().try_into().unwrap();
            s.next_out = if output.is_empty() { &mut none } else { output.as_mut_ptr() };
            s.avail_out = output.len().try_into().unwrap();
            match (self.inflate)(s, FINISH) {
                STREAM_END => Answer::Valid {
                    read: input.len() - s.avail_in as usize,
                    written: output.len() - s.avail_out as usize,
                },
                DATA_ERROR | NEED_DICT => Answer::Invalid,
                BUF_ERROR | OK => Answer::More,
                e => panic!("zlib's inflate returned {e}"),
            }
        }
    }

    /// Compresses the pieces, with a flush of the given kind after each but the last.
    pub fn compress(&self, format: Format, set: Settings, pieces: &[(&[u8], i32)]) -> Vec<u8> {
        self.compress_with(format, set, None, pieces)
    }
    /// The same with a preset dictionary
    pub fn compress_with(
        &self,
        format: Format,
        set: Settings,
        dictionary: Option<&[u8]>,
        pieces: &[(&[u8], i32)],
    ) -> Vec<u8> {
        let size: usize = pieces.iter().map(|p| p.0.len()).sum();
        let mut out = vec![0; size + size / 4 + 1000 + 100 * pieces.len()];
        let mut s = Stream::new();
        // SAFETY: the stream is initialized first, and the pointers and sizes belong together.
        unsafe {
            let bits = window(format, set.window_bits);
            let (v, n) = (self.version_ptr, size_of::<Stream>() as c_int);
            let r = (self.deflate_init2)(&mut *s, set.level, 8, bits, set.mem, set.strategy, v, n);
            assert_eq!(r, OK, "deflateInit2 with {set:?}");
            if let Some(d) = dictionary {
                let r = (self.deflate_set_dictionary)(&mut *s, d.as_ptr(), d.len().try_into().unwrap());
                assert_eq!(r, OK, "deflateSetDictionary");
            }
            s.next_out = out.as_mut_ptr();
            s.avail_out = out.len().try_into().unwrap();
            for (i, (piece, flush)) in pieces.iter().enumerate() {
                s.next_in = piece.as_ptr();
                s.avail_in = piece.len().try_into().unwrap();
                let last = i + 1 == pieces.len();
                let r = (self.deflate)(&mut *s, if last { FINISH } else { *flush });
                assert!(
                    r == if last { STREAM_END } else { OK } || !last && r == BUF_ERROR,
                    "zlib's deflate returned {r}"
                );
                assert_eq!(s.avail_in, 0);
            }
            out.truncate(out.len() - s.avail_out as usize);
            (self.deflate_end)(&mut *s);
        }
        out
    }

    #[allow(clippy::unnecessary_cast)] // c_ulong has 32 bits on Windows
    pub fn crc32(&self, crc: u32, data: &[u8]) -> u32 {
        // SAFETY: a pointer and its size. (For a null pointer, zlib would return the initial value.)
        unsafe { (self.crc32)(crc as c_ulong, data.as_ptr(), data.len().try_into().unwrap()) as u32 }
    }
    #[allow(clippy::unnecessary_cast)] // c_ulong has 32 bits on Windows
    pub fn adler32(&self, adler: u32, data: &[u8]) -> u32 {
        // SAFETY: as above
        unsafe { (self.adler32)(adler as c_ulong, data.as_ptr(), data.len().try_into().unwrap()) as u32 }
    }
}

impl Drop for Zlib {
    fn drop(&mut self) {
        for s in &mut self.inflaters {
            // SAFETY: all of them are initialized.
            unsafe { (self.inflate_end)(&mut **s) };
        }
    }
}

type New = unsafe extern "C" fn(c_int, c_int, usize) -> *mut c_void;
type NewDecoder = unsafe extern "C" fn(c_int) -> *mut c_void;
type Process = unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u8, usize) -> usize;
type Free = unsafe extern "C" fn(*mut c_void);

/// `struct library` in bench/library.h, as far as it is needed
#[repr(C)]
struct Table {
    name: *const c_char,
    version: *const c_char,
    levels: *const c_int,
    num_levels: c_int,
    formats: c_uint,
    c_new: Option<New>,
    c_run: Option<Process>,
    c_free: Option<Free>,
    d_new: Option<NewDecoder>,
    d_run: Option<Process>,
    d_free: Option<Free>,
}

/// The name of the other library that runs right now, or null, for reports of crashes
static RUNNING: AtomicPtr<c_char> = AtomicPtr::new(null_mut());

pub fn running() -> Option<String> {
    let name = RUNNING.load(Relaxed);
    // SAFETY: names are constants in the other libraries, which are never closed.
    (!name.is_null()).then(|| unsafe { CStr::from_ptr(name) }.to_string_lossy().into())
}

/// Another library
pub struct Judge {
    pub name: String,
    pub levels: Vec<i32>,
    table: &'static Table,
}
impl Judge {
    /// Those whose paths are in JUDGES, with spaces in between
    pub fn load_all() -> Vec<Judge> {
        let paths = std::env::var("JUDGES").unwrap_or_default();
        paths.split_whitespace().map(|p| Judge::load(p).unwrap_or_else(|e| panic!("{p}: {e}"))).collect()
    }
    fn load(path: &str) -> Result<Judge, String> {
        let l = Library::open(path)?;
        // SAFETY: the declarations in library.h
        unsafe {
            let get: extern "C" fn() -> &'static Table = l.get("library_get").ok_or("it has no library_get()")?;
            let table = get();
            let mut levels = Vec::new();
            if !table.levels.is_null() && table.c_run.is_some() {
                levels = std::slice::from_raw_parts(table.levels, table.num_levels as usize).to_vec();
            }
            Ok(Judge { name: CStr::from_ptr(table.name).to_string_lossy().into(), levels, table })
        }
    }
    pub fn supports(&self, format: Format) -> bool {
        self.table.formats >> format as u32 & 1 != 0
    }
    pub fn decodes(&self) -> bool {
        self.table.d_run.is_some()
    }
    /// Decompresses to a buffer of just the right size. Returns whether it worked.
    pub fn decompress(&self, format: Format, input: &[u8], output: &mut [u8]) -> bool {
        let t = self.table;
        let mut none = [0u8; 8];
        let p = if output.is_empty() { none.as_mut_ptr() } else { output.as_mut_ptr() };
        RUNNING.store(t.name.cast_mut(), Relaxed);
        // SAFETY: the pointers and sizes belong together.
        let n = unsafe {
            let d = t.d_new.unwrap()(format as c_int);
            let n = t.d_run.unwrap()(d, input.as_ptr(), input.len(), p, output.len());
            t.d_free.unwrap()(d);
            n
        };
        RUNNING.store(null_mut(), Relaxed);
        n == output.len()
    }
    pub fn compress(&self, format: Format, level: i32, input: &[u8]) -> Option<Vec<u8>> {
        let t = self.table;
        let mut out = vec![0; input.len() + input.len() / 4 + 5000];
        RUNNING.store(t.name.cast_mut(), Relaxed);
        // SAFETY: the pointers and sizes belong together.
        let n = unsafe {
            let c = t.c_new.unwrap()(level, format as c_int, input.len());
            if c.is_null() {
                usize::MAX
            } else {
                let n = t.c_run.unwrap()(c, input.as_ptr(), input.len(), out.as_mut_ptr(), out.len());
                t.c_free.unwrap()(c);
                n
            }
        };
        RUNNING.store(null_mut(), Relaxed);
        if n > out.len() {
            return None;
        }
        out.truncate(n);
        Some(out)
    }
}
