#!/usr/bin/env python3
"""miri.py TARGET [FLAG...] - the small tests and the unit tests in Miri, on all cores: one process for each test and seed

TARGET    one of Rust's platforms. Miri can stand in for any of them, also for 32-bit and big-endian CPUs.
FLAG      for Miri, such as -Zmiri-tree-borrows
SEED      of the first round (default: 1). Miri itself uses it, too: for the addresses of memory, and for the order of threads.
MINUTES   After this, no test begins any more, and those that still run 5 minutes later get stopped. The seed chooses which
          come first, and a second round has the next seed. Without MINUTES, it is one round with all tests, which can take an hour.
CPU       that the program is compiled for, by its name in rustc, such as znver3: Miri doesn't choose between versions of the
          code while it runs. It doesn't know all instructions, so some tests may not work. The last line says which.
NIGHTLY   the version of Rust (default: nightly), which needs the components miri and rust-src
"""
import collections, concurrent.futures, os, pathlib, random, re, shlex, signal, subprocess, sys, time

ROOT = pathlib.Path(__file__).resolve().parents[2]


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    target, flags = sys.argv[1], sys.argv[2:]
    first, minutes = int(os.environ.get("SEED") or 1), float(os.environ.get("MINUTES") or 0)
    env = {"CARGO_PROFILE_TEST_OPT_LEVEL": "0"}  # Miri has no optimizations, and complains if it should.
    cpu = os.environ.get("CPU", "")
    cargo = ["cargo", "+" + os.environ.get("NIGHTLY", "nightly"), "miri", "test", "-q", "--target", target]
    if cpu:
        cargo += ["--config", f"build.rustflags=['-Ctarget-cpu={cpu}']"]

    def run(*arguments, seed=first, limit=None):
        settings = {**env, "SEED": str(seed), "MIRIFLAGS": " ".join(["-Zmiri-env-forward=SEED", f"-Zmiri-seed={seed}", *flags])}
        # Every kind of build has its own folder, so that they don't replace each other.
        p = subprocess.Popen([*cargo, *arguments], cwd=ROOT, text=True, errors="replace", stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                             env={**os.environ, **settings, "CARGO_TARGET_DIR": str(ROOT / "target/miri" / cpu)}, start_new_session=True)
        try:
            text, _ = p.communicate(timeout=limit)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)  # with everything that Cargo has started
            p.communicate()
            return None, "", ""
        settings = " ".join(f"{k}={shlex.quote(v)}" for k, v in settings.items())
        return p.returncode, text, f"Again: {settings} {shlex.join([*cargo, *arguments])}"

    names = {}
    for program in ["--test all", "--lib"]:
        code, text, again = run(*program.split(), "--", "--list")
        found = re.findall(r"^(\S+): test$", text, re.M)
        if code or not found:
            sys.exit(f"Miri can't build the tests, or there are none:\n{text}\n{again}")
        names |= {name: program for name in found}

    order = random.Random(first).sample(sorted(names), len(names))
    end = time.monotonic() + 60 * minutes if minutes else float("inf")
    begun, seconds, runs, failed, unknown, stopped, ignored = set(), {}, collections.Counter(), [], {}, set(), set()

    def test(name, seed):
        # A second round doesn't wait for the slowest tests of the first one, so it leaves them out.
        if failed or name in ignored or name in unknown or time.monotonic() + seconds.get(name, 0) > end or name in begun and name not in seconds:
            return
        begun.add(name)
        start = time.monotonic()
        code, text, again = run(*names[name].split(), "--", name, "--exact", seed=seed, limit=end + 300 - start if minutes else None)
        if code is None:
            stopped.add(name)
            print(f"stopped {time.monotonic() - start:4.0f} s  seed {seed}  {name}", flush=True)
            return
        if not code and "1 ignored" in text:
            ignored.add(name)
            return
        seconds[name] = time.monotonic() - start
        passed = not code and "1 passed" in text
        instruction = None if passed else re.search(r"unsupported operation: can't call LLVM intrinsic `(?:llvm\.)?([^`]+)`", text)
        print(f"{'ok' if passed else '-' if instruction else 'FAILED':6} {seconds[name]:5.0f} s  seed {seed}  {name}", flush=True)
        if instruction:
            unknown[name] = instruction[1]
            return
        runs[seed] += 1
        if not passed:
            # The test prints a command of its own, for a normal build.
            failed.append(re.sub(r" Again: SEED=.*", "", text) + f"\n{again}")

    with concurrent.futures.ThreadPoolExecutor(os.cpu_count()) as pool:
        for seed in range(first, first + 1000 if minutes else first + 1):
            for name in order:
                pool.submit(test, name, seed)
    print(f"Did: {len(seconds) - len(unknown)} of {len(names) - len(ignored)} tests, {sum(runs.values())} runs, the longest {max(seconds.values(), default=0):.0f} s"
          + f"; stopped before their end: {', '.join(sorted(stopped))}" * bool(stopped)
          + f"; {len(unknown)} more don't work, because Miri doesn't know {', '.join(sorted(set(unknown.values())))}" * bool(unknown))
    if failed or not runs:
        sys.exit("\n".join(failed) or "None of the tests works.")


main()
