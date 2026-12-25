//! Tests against the definitions. `tests/` has more of them, against zlib.
//!
//! `ZMASH_SEED` sets the seed, `ZMASH_WORK` multiplies the amount of work.
extern crate std;
use super::{adler32, crc32};
use crate::cpu::{cpu_features, limit_cpu_features};
use std::sync::Mutex;
use std::vec::Vec;

/// CRC-32 one byte at a time. The table has the definition's eight steps for each byte.
fn judge_crc(crc: u32, data: &[u8]) -> u32 {
    static TABLE: [u32; 256] = {
        let mut t = [0; 256];
        let mut i = 0;
        while i < 8 * 256 {
            let c = if i % 8 == 0 { i as u32 / 8 } else { t[i / 8] };
            t[i / 8] = c >> 1 ^ (c & 1) * 0xedb8_8320;
            i += 1;
        }
        t
    };
    !data.iter().fold(!crc, |c, &b| c >> 8 ^ TABLE[(c as u8 ^ b) as usize])
}

/// Adler-32 with the modulo after every byte, as defined
fn judge_adler(adler: u32, data: &[u8]) -> u32 {
    let (mut a, mut b) = (adler & 0xffff, adler >> 16);
    for &x in data {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

fn seed() -> u64 {
    std::env::var("ZMASH_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1)
}

fn work(n: usize) -> usize {
    let w: usize = std::env::var("ZMASH_WORK").ok().and_then(|s| s.parse().ok()).unwrap_or(1);
    n * w
}

/// SplitMix64
struct Rng(u64);
impl Rng {
    fn new(salt: u64) -> Rng {
        Rng(seed() ^ salt.wrapping_mul(0x9e37_79b9_7f4a_7c15))
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ z >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
    /// A valid Adler-32
    fn adler(&mut self) -> u32 {
        let v = self.next();
        (v % 65521) as u32 | (((v >> 32) % 65521) as u32) << 16
    }
}

/// The CPU features are global, so tests that change them take turns.
static TURN: Mutex<()> = Mutex::new(());

/// Runs `f` with each set of CPU features that can choose other code: all of them, all but one, and then always one
/// less, the best first.
fn each_variant(mut f: impl FnMut(u32)) {
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    limit_cpu_features(!0);
    let all = cpu_features() & !1;
    let mut masks: Vec<u32> = (1..32).filter(|b| all >> b & 1 != 0).map(|b| all & !(1 << b)).collect();
    let mut m = all;
    masks.push(m);
    while m != 0 {
        m &= !(1 << (31 - m.leading_zeros()));
        masks.push(m);
    }
    masks.sort_unstable_by(|a, b| b.cmp(a));
    masks.dedup();
    for m in masks {
        limit_cpu_features(m);
        f(cpu_features());
    }
    limit_cpu_features(!0);
}

/// `n` bytes that start at a multiple of 64 bytes, and a few more
fn aligned(rng: &mut Rng, n: usize) -> (Vec<u8>, usize) {
    let v = rng.bytes(n + 64);
    let at = v.as_ptr().align_offset(64);
    (v, at)
}

#[test]
fn known_values() {
    each_variant(|cpu| {
        assert_eq!(crc32(0, b"123456789"), 0xcbf4_3926, "{cpu:#x}");
        assert_eq!(crc32(0, b""), 0, "{cpu:#x}");
        assert_eq!(adler32(1, b"Wikipedia"), 0x11e6_0398, "{cpu:#x}");
        assert_eq!(adler32(1, b""), 1, "{cpu:#x}");
    });
}

/// Every length up to 1000 at every alignment, from random states
#[test]
fn short() {
    let (lens, aligns) = if cfg!(miri) { (100, 4) } else { (1000, 64) };
    let mut rng = Rng::new(2);
    let (data, at) = aligned(&mut rng, lens + 64);
    each_variant(|cpu| {
        for n in 0..=lens {
            for align in 0..aligns {
                let d = &data[at + align..][..n];
                let (c, a) = (rng.next() as u32, rng.adler());
                assert_eq!(crc32(c, d), judge_crc(c, d), "crc32 {cpu:#x} {n} {align} {c:#x} seed {}", seed());
                assert_eq!(adler32(a, d), judge_adler(a, d), "adler32 {cpu:#x} {n} {align} {a:#x} seed {}", seed());
            }
        }
    });
}

/// Long inputs, also of bytes that make the sums of Adler-32 as large as they get
#[test]
fn long() {
    let mut rng = Rng::new(3);
    // Around the lengths where the x86 CRC-32 changes its parts (see `crc_x86::MIX_MIN`)
    let lens: &[usize] = if cfg!(miri) {
        &[1000, 5553]
    } else {
        &[
            4096,
            16383,
            16384,
            16385,
            32767,
            32832,
            49151,
            65537,
            98305,
            262399,
            300_000,
            1 << 20,
            (2 << 20) - 1,
            2 << 20,
            5 << 20,
        ]
    };
    for &n in lens {
        let (random, at) = aligned(&mut rng, n);
        let ones = std::vec![0xff; n + 64];
        for data in [&random[at..][..n], &ones[7..][..n], &random[at + 3..][..n - 3]] {
            let (c, a) = (rng.next() as u32, rng.adler());
            let want = (judge_crc(c, data), judge_adler(a, data), judge_adler(0xfff0_fff0, data));
            each_variant(|cpu| {
                assert_eq!(crc32(c, data), want.0, "crc32 {cpu:#x} {n} seed {}", seed());
                assert_eq!(adler32(a, data), want.1, "adler32 {cpu:#x} {n} seed {}", seed());
                assert_eq!(adler32(0xfff0_fff0, data), want.2, "adler32 {cpu:#x} {n} seed {}", seed());
            });
        }
    }
}

/// Splits at random places give the same as the whole.
#[test]
fn splits() {
    let mut rng = Rng::new(4);
    let n = if cfg!(miri) { 3000 } else { 1 << 19 };
    let data = rng.bytes(n);
    let want = (judge_crc(0, &data), judge_adler(1, &data));
    let rounds = if cfg!(miri) { 2 } else { work(20) };
    each_variant(|cpu| {
        for _ in 0..rounds {
            let (mut c, mut a, mut at) = (0, 1, 0);
            while at < n {
                // Mostly short pieces, some long ones
                let most = [16, 300, 5000, 100_000][rng.below(4)];
                let len = rng.below(most + 1).min(n - at);
                c = crc32(c, &data[at..][..len]);
                a = adler32(a, &data[at..][..len]);
                at += len;
            }
            assert_eq!((c, a), want, "{cpu:#x} seed {}", seed());
        }
    });
}

/// The plain code, which most targets here only use for short inputs, for all lengths
#[test]
fn plain_code() {
    let mut rng = Rng::new(7);
    let lens = if cfg!(miri) { 200 } else { 2000 };
    let data = rng.bytes(70000);
    for n in (0..=lens).chain([5503, 5504, 5505, 11008, 11009, 70000]) {
        let d = &data[..n];
        let (c, a) = (rng.next() as u32, rng.adler());
        assert_eq!(!super::plain::crc(!c, d), judge_crc(c, d), "crc32 {n} seed {}", seed());
        assert_eq!(super::plain::adler(a, d), judge_adler(a, d), "adler32 {n} seed {}", seed());
    }
    let ones = std::vec![0xff; 70000];
    assert_eq!(super::plain::adler(0xfff0_fff0, &ones), judge_adler(0xfff0_fff0, &ones));
}

/// Inputs in memory of their own size, so that Miri finds any read before or after them
#[test]
fn edges() {
    let mut rng = Rng::new(5);
    let lens = if cfg!(miri) { 80 } else { 300 };
    each_variant(|cpu| {
        for n in 0..=lens {
            let d = rng.bytes(n).into_boxed_slice();
            let (c, a) = (rng.next() as u32, rng.adler());
            assert_eq!(crc32(c, &d), judge_crc(c, &d), "crc32 {cpu:#x} {n} seed {}", seed());
            assert_eq!(adler32(a, &d), judge_adler(a, &d), "adler32 {cpu:#x} {n} seed {}", seed());
        }
    });
}

/// 64 KiB that can be read between two areas that can't, from the system, as Miri doesn't know masked loads
#[cfg(all(not(miri), target_pointer_width = "64", any(target_os = "linux", target_vendor = "apple")))]
#[allow(unsafe_code)]
mod guarded {
    use core::ffi::{c_int, c_void};
    unsafe extern "C" {
        fn mmap(addr: *mut c_void, len: usize, prot: c_int, flags: c_int, fd: c_int, off: i64) -> *mut c_void;
        fn mprotect(addr: *mut c_void, len: usize, prot: c_int) -> c_int;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
    const AREA: usize = 1 << 16;
    const ANONYMOUS: c_int = if cfg!(target_os = "linux") { 0x20 } else { 0x1000 };
    pub(super) struct Guarded(*mut u8);
    impl Guarded {
        pub(super) fn new() -> Guarded {
            // SAFETY: a new private mapping of three areas, all but the middle one then made unreadable
            unsafe {
                let p = mmap(core::ptr::null_mut(), 3 * AREA, 3, 2 | ANONYMOUS, -1, 0);
                assert!(p as isize != -1, "mmap");
                assert_eq!(mprotect(p, AREA, 0), 0);
                assert_eq!(mprotect(p.cast::<u8>().add(2 * AREA).cast(), AREA, 0), 0);
                Guarded(p.cast::<u8>().add(AREA))
            }
        }
        pub(super) fn bytes(&mut self) -> &mut [u8] {
            // SAFETY: the middle area is readable and writable, and only borrowed through `self`.
            unsafe { core::slice::from_raw_parts_mut(self.0, AREA) }
        }
    }
    impl Drop for Guarded {
        fn drop(&mut self) {
            // SAFETY: the mapping that `new` made
            unsafe { munmap(self.0.sub(AREA).cast(), 3 * AREA) };
        }
    }
}

/// Inputs right after and right before memory that can't be read
#[cfg(all(not(miri), target_pointer_width = "64", any(target_os = "linux", target_vendor = "apple")))]
#[test]
fn guarded() {
    let mut rng = Rng::new(6);
    let mut g = guarded::Guarded::new();
    let area = g.bytes();
    area.copy_from_slice(&rng.bytes(area.len()));
    let area = &*area;
    each_variant(|cpu| {
        for n in 0..=300 {
            for d in [&area[..n], &area[area.len() - n..]] {
                let (c, a) = (rng.next() as u32, rng.adler());
                assert_eq!(crc32(c, d), judge_crc(c, d), "crc32 {cpu:#x} {n} seed {}", seed());
                assert_eq!(adler32(a, d), judge_adler(a, d), "adler32 {cpu:#x} {n} seed {}", seed());
            }
        }
    });
}

/// Any start, valid or not, gives a result without a panic.
#[test]
fn any_start() {
    let data = [0xff; 300];
    for start in [0, 1, 0xffff, 0xffff_0000, 0xfff1_fff1, !0] {
        for n in [0, 1, 15, 16, 17, 31, 64, 65, 100, 300] {
            crc32(start, &data[..n]);
            adler32(start, &data[..n]);
        }
    }
}
