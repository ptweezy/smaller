//! What the fuzzers share
#[path = "../../tests/util/mod.rs"]
pub mod util;

/// Makes `$f(&mut Tester, &[u8])` a target for libFuzzer.
#[macro_export]
macro_rules! target {
    ($f:path) => {
        /// # Safety
        /// `data` has `size` bytes.
        #[unsafe(no_mangle)]
        pub unsafe extern "C" fn LLVMFuzzerTestOneInput(data: *const u8, size: usize) -> i32 {
            use std::cell::RefCell;
            use $crate::util::check::Tester;
            thread_local!(static TESTER: RefCell<Tester> = RefCell::new(Tester::new("fuzz")));
            // SAFETY: libFuzzer passes a pointer and its size, and doesn't change the bytes meanwhile.
            let data = if size == 0 { &[] } else { unsafe { std::slice::from_raw_parts(data, size) } };
            TESTER.with_borrow_mut(|t| $f(t, data));
            0
        }
    };
}
