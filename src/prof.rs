//! Where the time goes: `prof!(name, expression)` adds up the time that an expression takes and
//! `count!(name, n)` counts something, for lab/. Without the feature "prof", there is nothing left of them.
#[cfg(feature = "prof")]
mod counters {
    macro_rules! counters {
        ($($name:ident)*) => {
            /// Clock ticks and events since the last [`take_counters`]
            #[derive(Clone, Copy, Default, Debug)]
            #[allow(missing_docs)]
            pub struct Counters { $(pub $name: i64),* }
            pub(crate) static mut NOW: Counters = Counters { $($name: 0),* };
        };
    }
    counters!(tables header scan lanes meet replay single total
        blocks single_out steps fixes meets failed useful rounds segments);

    /// The counters of everything so far, which start again from 0. Only for programs with one thread.
    pub fn take_counters() -> Counters {
        // SAFETY: the counters are only for programs with one thread.
        #[allow(unsafe_code)]
        unsafe {
            core::mem::take(&mut *(&raw mut NOW))
        }
    }

    #[allow(dead_code)]
    #[inline(always)]
    pub(crate) fn tick() -> i64 {
        #[cfg(target_arch = "x86_64")]
        // SAFETY: only reads a clock
        #[allow(unsafe_code)]
        return unsafe { core::arch::x86_64::_rdtsc() } as i64;
        #[cfg(target_arch = "aarch64")]
        // SAFETY: only reads a clock
        #[allow(unsafe_code)]
        unsafe {
            let t: i64;
            core::arch::asm!("mrs {}, cntvct_el0", out(reg) t, options(nomem, nostack));
            t
        }
        #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
        0
    }
}
#[cfg(feature = "prof")]
pub use counters::{Counters, take_counters};
#[cfg(feature = "prof")]
#[allow(unused_imports)]
pub(crate) use counters::{NOW, tick};

#[cfg(feature = "prof")]
#[allow(unused_macros)]
macro_rules! prof {
    ($name:ident, $e:expr) => {{
        let start = crate::prof::tick();
        let result = $e;
        // SAFETY: the counters are only for programs with one thread.
        #[allow(unsafe_code)]
        unsafe {
            crate::prof::NOW.$name += crate::prof::tick() - start
        };
        result
    }};
}
#[cfg(feature = "prof")]
#[allow(unused_macros)]
macro_rules! count {
    ($name:ident, $n:expr) => {
        // SAFETY: the counters are only for programs with one thread.
        #[allow(unsafe_code)]
        unsafe {
            crate::prof::NOW.$name += $n as i64
        }
    };
}
#[cfg(not(feature = "prof"))]
#[allow(unused_macros)]
macro_rules! prof {
    ($name:ident, $e:expr) => {
        $e
    };
}
#[cfg(not(feature = "prof"))]
#[allow(unused_macros)]
macro_rules! count {
    ($name:ident, $n:expr) => {};
}
