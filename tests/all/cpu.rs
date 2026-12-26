//! What the library finds out about the CPU
use crate::util::harness::alone;
use crate::util::subject;

/// The bits in `cpu_features()`, and whether Rust's standard library also says that the CPU can do this
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
fn expected() -> Vec<(&'static str, bool)> {
    use std::arch::is_x86_feature_detected as is;
    let seen = |bit: u32| subject::features() >> bit & 1 != 0;
    let mut bmi2 = is!("bmi1") && is!("bmi2") && is!("lzcnt") && is!("popcnt");
    if !is!("xsave") {
        // If the operating system doesn't save the registers of AVX, it says that Intel's CPUs have no BMI2 either, which
        // doesn't need them.
        bmi2 = seen(1);
    }
    let avx2 = bmi2 && is!("avx2");
    let pclmul = is!("pclmulqdq") && is!("sse4.1");
    let vpclmul = avx2 && pclmul && is!("vpclmulqdq");
    let avx512 = is!("avx512f") && is!("avx512bw") && is!("avx512dq") && is!("avx512vl");
    let mut avx512 = vpclmul && avx512 && is!("avx512vbmi") && is!("avx512vbmi2") && is!("avx512vnni");
    if cfg!(target_vendor = "apple") {
        // It doesn't know that these systems only save the registers of AVX-512 once a thread has used them.
        avx512 = vpclmul && seen(5);
    }
    let vnni = avx2 && is!("avxvnni");
    vec![("BMI2", bmi2), ("AVX2", avx2), ("PCLMUL", pclmul), ("VPCLMUL", vpclmul), ("AVX512", avx512), ("VNNI", vnni)]
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
fn expected() -> Vec<(&'static str, bool)> {
    use std::arch::is_aarch64_feature_detected as is;
    vec![("CRC32", is!("crc")), ("PMULL", is!("pmull")), ("SHA3", is!("sha3")), ("DOTPROD", is!("dotprod"))]
}
/// All others get the plain code.
#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
fn expected() -> Vec<(&'static str, bool)> {
    Vec::new()
}

#[test]
fn features() {
    let _alone = alone();
    subject::limit_features(!0);
    let (features, expected) = (subject::features(), expected());
    let names: Vec<_> = (1..).zip(&expected).filter(|(bit, _)| features >> bit & 1 != 0).map(|(_, e)| e.0).collect();
    // ci/emulators/run.py compares this with what the emulated CPU should have.
    println!("\nCPU features: {}", names.join(" "));
    // A library for users doesn't say what it has found, but those that tests/mutants.py makes do.
    let name = b"zmash_detect_cpu";
    let says_it = |library| std::fs::read(library).unwrap().windows(name.len()).any(|part| part == name);
    if subject::allowed_features() == !0 && std::env::var("LIBRARY").map_or(true, says_it) {
        let wrong: Vec<_> = expected.iter().filter(|e| e.1 != names.contains(&e.0)).map(|e| e.0).collect();
        assert!(
            wrong.is_empty(),
            "the library finds {names:?}, and Rust's standard library doesn't agree about {wrong:?}"
        );
    }
}
