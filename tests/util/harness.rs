//! Runs a test's cases in several processes: the CPU features are a setting of the whole process, a crash only ends one of
//! them, and one that hangs can be stopped.
//!
//! - `SEED=n`: other random numbers (the default is 1)
//! - `WORK=x`: x times as many random cases, for long runs, or fewer, like 0.1
//! - `SHARE=3/10`: of each test only every tenth case, beginning with number 3, but at least one
//! - `CASE=n`: only this case, in the test's own process. A failure prints the command for that.
//! - `PATIENCE=n`: after so many seconds, a check hangs (the default is 100).
//! - `FAIL_FAST=1`: stop everything after the first failure.
//! - `JOBS=n`: so many processes at a time. 0 = none, everything happens in the test's own process.
//! - `SMALL=1`: as little work as in Miri, to see how much that is.
use super::check::Tester;
use super::rng::Rng;
use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, MutexGuard};

fn number<T: std::str::FromStr>(name: &str) -> Option<T> {
    let v = std::env::var(name).ok()?;
    Some(v.parse().unwrap_or_else(|_| panic!("{name}={v} isn't a number")))
}
pub fn seed() -> u64 {
    number("SEED").unwrap_or(1)
}
fn work() -> f64 {
    number("WORK").unwrap_or(1.0)
}
/// Miri is about a thousand times slower, so it gets less work.
pub fn small() -> bool {
    cfg!(miri) || std::env::var_os("SMALL").is_some()
}
fn jobs() -> usize {
    static JOBS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let default = || if small() { 0 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
    *JOBS.get_or_init(|| number("JOBS").unwrap_or_else(default))
}

/// How often a random test does its work
pub fn times(count: u64) -> u64 {
    if small() { count.min(3) } else { ((count as f64 * work()) as u64).max(1) }
}

/// Runs `f` for `times(count)` cases with random numbers of their own.
pub fn random_cases<F: Fn(&mut Tester)>(count: u64, f: F) {
    run(name_of::<F>(), times(count), f)
}
/// Runs `f` for `count` cases that are always needed.
pub fn all_cases<F: Fn(&mut Tester)>(count: u64, f: F) {
    run(name_of::<F>(), count, f)
}

/// The path of the test function that a closure is in
fn name_of<F>() -> &'static str {
    let name = std::any::type_name::<F>().trim_end_matches("::{{closure}}");
    name.split_once("::").map_or(name, |n| n.1)
}

/// 3/10 in this variable stands for every tenth case, beginning with number 3.
fn part(name: &str) -> Option<(u64, u64)> {
    let v = std::env::var(name).ok()?;
    let numbers = v.split_once('/').and_then(|(first, step)| Some((first.parse().ok()?, step.parse().ok()?)));
    Some(numbers.unwrap_or_else(|| panic!("{name}={v} isn't a part like 3/10")))
}

fn run<F: Fn(&mut Tester)>(name: &'static str, count: u64, f: F) {
    if let Some(case) = number("CASE") {
        return run_here(name, case..case + 1, 1, &f);
    }
    if let Some((first, step)) = part("ZMASH_PART") {
        watch(name);
        run_here(name, first..count, step, &f);
        // The parent adds these up.
        println!("\nchecks: {}", CHECKS.load(Relaxed));
        return;
    }
    let (first, step) = part("SHARE").map_or((0, 1), |(first, step)| (first % count.max(1), step));
    if jobs() == 0 {
        return run_here(name, first..count, step, &f);
    }

    let cases = (count - first).div_ceil(step);
    let parts = cases.min(jobs() as u64);
    let results = std::thread::scope(|s| {
        let parts: Vec<_> =
            (0..parts).map(|k| s.spawn(move || run_part(name, first + k * step, parts * step))).collect();
        parts.into_iter().map(|p| p.join().unwrap()).collect::<Vec<_>>()
    });
    let errors: Vec<_> = results.iter().filter_map(|r| r.as_ref().err()).collect();
    if !errors.is_empty() {
        let shown: String = errors.iter().take(3).map(|e| format!("{e}\n")).collect();
        panic!("{} of {parts} parts have failed.\n{shown}", errors.len());
    }
    let (checks, seconds) = results.iter().flatten().fold((0, 0.0), |sum, r| (sum.0 + r.0, sum.1 + r.1));
    println!("{name}: {cases} cases, {checks} checks, {seconds:.1} s in all processes together");
}

/// Runs a part of the cases in a process of its own. Returns the number of checks and the seconds, or what went wrong.
fn run_part(name: &str, k: u64, parts: u64) -> Result<(u64, f64), String> {
    static FREE: Mutex<Option<usize>> = Mutex::new(None);
    static CHANGED: Condvar = Condvar::new();
    let program = program(); // This can fail. Later, the others would wait forever for the place that this part has taken.
    {
        let mut free = FREE.lock().unwrap();
        while *free.get_or_insert_with(jobs) == 0 {
            free = CHANGED.wait(free).unwrap();
        }
        *free.as_mut().unwrap() -= 1;
    }
    let start = std::time::Instant::now();
    let output = Command::new(program)
        .args([name, "--exact", "--include-ignored", "--nocapture", "--test-threads=1"])
        .env("ZMASH_PART", format!("{k}/{parts}"))
        .output();
    let seconds = start.elapsed().as_secs_f64();
    *FREE.lock().unwrap().as_mut().unwrap() += 1;
    CHANGED.notify_one();

    let output = output.map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let text = if output.stderr.is_empty() { text } else { String::from_utf8_lossy(&output.stderr) };
        let e = format!("part {k} of {parts}: {}\n{}\n", output.status, text.trim());
        if std::env::var_os("FAIL_FAST").is_some() {
            // Not with eprintln!, whose output the test framework keeps back until the test ends
            let _ = writeln!(std::io::stderr(), "{name} failed, {e}");
            std::process::exit(101);
        }
        return Err(e);
    }
    let checks = text.lines().find_map(|l| l.strip_prefix("checks: ")?.parse().ok());
    checks.map(|n| (n, seconds)).ok_or_else(|| format!("there is no test {name}, says part {k}:\n{text}"))
}

/// The path of this program. OpenBSD has only had a function for that for a short time, and Rust uses it since version 1.101. So
/// there, it is what the program was called with.
pub fn program() -> std::path::PathBuf {
    if cfg!(target_os = "openbsd") {
        std::env::args_os().next().unwrap().into()
    } else {
        std::env::current_exe().unwrap()
    }
}

/// Only one test at a time can change the CPU features. (After a failure, the others go on.)
pub fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(|e| e.into_inner())
}

fn run_here<F: Fn(&mut Tester)>(name: &'static str, cases: std::ops::Range<u64>, step: u64, f: &F) {
    let _alone = alone();
    super::check::report_crashes();
    let mut t = Tester::new(name);
    for case in cases.step_by(step as usize) {
        t.begin(case, Rng::for_case(seed(), name, case));
        f(&mut t);
        t.finish();
    }
    if jobs() == 0 {
        // In all tests up to now, for scripts that want to know whether anything has been checked
        println!("\nchecks: {}", CHECKS.load(Relaxed));
    }
}

/// Counts what has been checked, and shows that something still happens.
pub static CHECKS: AtomicUsize = AtomicUsize::new(0);

/// Ends the process if a check takes far too long, or if nobody waits for the result any more.
fn watch(name: &str) {
    // One check of a big stream takes seconds, and far longer on a busy machine.
    let patience: u64 = number("PATIENCE").unwrap_or(100) * if name.starts_with("big") { 10 } else { 1 };
    #[cfg(unix)]
    let orphan = {
        let parent = std::os::unix::process::parent_id();
        move || std::os::unix::process::parent_id() != parent
    };
    #[cfg(not(unix))]
    let orphan = || false;
    // Without threads, as in WebAssembly, nobody watches.
    let _ = std::thread::Builder::new().spawn(move || {
        let (mut last, mut since) = (0, 0);
        loop {
            std::thread::sleep(std::time::Duration::from_millis(200));
            if orphan() {
                std::process::exit(1);
            }
            let now = CHECKS.load(Relaxed);
            since = if now == last { since + 1 } else { 0 };
            last = now;
            if since == 5 * patience {
                super::check::crashed(&format!("nothing has happened for {patience} seconds"));
            }
        }
    });
}
