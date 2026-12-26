//! What must never happen has to be noticed when it does: these tests are about the others.
#![cfg(all(any(unix, windows), not(miri)))]
use crate::util::harness::{all_cases, program, share};
use crate::util::memory::{Buffer, Place};
use std::process::Command;
use std::time::Duration;

#[test]
fn writes_outside() {
    let mut b = Buffer::new(1000);
    for (place, behind) in
        [(Place::Start, true), (Place::End, false), (Place::Middle(5), true), (Place::Middle(5), false)]
    {
        b.at(place, 100);
        assert!(b.intact());
        let at = if behind { b.now.end } else { b.now.start - 1 };
        b.memory.bytes()[at] ^= 1;
        assert!(!b.intact(), "{place:?}, behind: {behind}");
    }
}

#[test]
fn shares() {
    for (count, parts) in [(1, 1), (1, 79), (5, 11), (90, 1), (900, 3), (900, 9), (905, 10), (2000, 11)] {
        let mut often = vec![0; count as usize];
        for k in 0..parts {
            let cases: Vec<_> = (0..count).filter(share(count, (k, parts))).collect();
            cases.iter().for_each(|&case| often[case as usize] += 1);
            assert!(!cases.is_empty(), "nothing of {count} cases for part {k} of {parts}");
            // Whatever a test takes in turn, such as the levels, each share has all of it.
            for turn in (2..=10).filter(|turn| count >= 10 * turn * parts) {
                let found = (0..turn).filter(|i| cases.iter().any(|case| case % turn == *i)).count() as u64;
                assert!(found == turn, "part {k} of {parts} only has {found} of {turn} levels");
            }
        }
        // Together, they have each case once.
        assert!(often.iter().all(|&n| n == 1 || count < parts && n != 0), "{count} cases in {parts} parts: {often:?}");
    }
}

#[test]
#[ignore = "fails on purpose"]
fn accident() {
    all_cases(3, |t| {
        let mut b = Buffer::new(1000);
        let (place, at) = [(Place::End, 100), (Place::Start, -1), (Place::Start, 0)][t.case as usize];
        let p = b.at(place, 100).as_mut_ptr();
        // SAFETY: the first two aren't allowed, and end the process, because that memory can't be accessed.
        unsafe { p.offset(at).write_volatile(0) };
        std::thread::sleep(Duration::from_secs(1000));
    });
}

#[test]
fn accidents_are_reported() {
    // Two crashes, and something that hangs
    let crash = if cfg!(windows) { "exception 0xc0000005" } else { "signal 1" };
    let reports = [("20", crash), ("20", crash), ("5", "nothing has happened for 5 seconds")];
    for (case, (patience, report)) in reports.into_iter().enumerate() {
        let output = Command::new(program())
            .args(["itself::accident", "--exact", "--ignored", "--nocapture"])
            .env_remove("CASE")
            .env_remove("SHARE")
            .env("ZMASH_PART", format!("{case}/3"))
            .env("PATIENCE", patience)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stderr);
        let good = text.contains(report) && text.contains(&format!("in itself::accident, case {case}."));
        assert!(!output.status.success() && good, "case {case}: {}\n{text}", output.status);
    }
}
