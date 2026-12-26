#!/usr/bin/env python3
"""Everything for Apple's systems, Windows, phones and browsers: what there is, how it is built, and what tests it.

run.py --list                   the jobs that test something, and what each of them tests
run.py --plan [REGEX]           the same for the workflow bundles.yml
run.py --build [REGEX]          builds and checks everything with a matching name into $OUT (target/packages)
run.py --same FOLDER [NAME...]  builds these again, and fails if something isn't the same as in the folder, byte for byte

REGEX is for the names of platforms (aarch64-apple-darwin), bundles (xcframework, android, wasm) and jobs (mac-arm64). With the
name of a job, everything gets built that it tests. Building needs Linux, what package.sh needs, and LLVM's llvm-rc.
"""
import glob, json, os, re, shutil, subprocess, sys, tempfile, time

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path[:0] = [f"{ROOT}/ci", f"{ROOT}/ci/packages"]
import run as packages
import targets

# The scripts that make the bundles, and the platforms whose packages have to be there first
BUNDLES = {
    "xcframework": ("ci/bundle-xcframework.py", r".*-apple-.*"),
    "android": ("ci/bundle-android.sh", ""),
    "wasm": ("ci/bundle-wasm.sh", ""),
}
# check.py looks into every package. test_check.py damages these, to see whether check.py would notice if something was wrong.
DAMAGED = ["x86_64-pc-windows-msvc", "aarch64-apple-darwin"]
# The jobs that test something: the machine, what is tested there, and the command that gets the names of all that
JOBS = {
    "windows-x86_64": ("windows-2025", r"(x86_64|i686)-.*-(windows-.*|cygwin)", "ci/windows/test.sh"),
    "windows-arm64": ("windows-11-arm", r"(aarch64|arm64ec)-.*-windows-.*", "ci/windows/test.sh"),
    "mac-arm64": ("macos-15", r".*-apple-.*|xcframework|wasm", "ci/apple/test.sh"),
    "mac-x86_64": ("macos-15-intel", r"x86_64.*-apple-.*|xcframework", "ci/apple/test.sh"),
    "android": ("ubuntu-24.04", r"android", "ci/android/test.sh"),
    "web": ("ubuntu-24.04", r"wasm", "wasm/test/test.sh"),
    "same": ("ubuntu-24.04-arm", r".*", "ci/bundles/run.py --same target/packages"),
}


def choose(pattern):
    """({job: what it tests}, everything that gets built)"""
    everything = [name for name, spec in sorted(targets.specs().items()) if targets.about(name, spec)["format"] in ("apple", "windows")]
    everything += BUNDLES
    chosen, jobs = {t for t in everything if re.search(pattern, t)}, {}
    for job, (_, what, _) in JOBS.items():
        among = everything if re.search(pattern, job) else [t for t in everything if t in chosen]
        jobs[job] = [t for t in among if re.fullmatch(what, t)]
    chosen.update(*jobs.values())
    for bundle in chosen & BUNDLES.keys():
        chosen |= {t for t in everything if re.fullmatch(BUNDLES[bundle][1], t)}
    return {job: tests for job, tests in jobs.items() if tests}, [t for t in everything if t in chosen]


def table(out, things):
    lines = ["", "| | Bytes of the archive | of code | Shared library |", "|---|--:|--:|---|"]
    for path in sorted(glob.glob(f"{out}/*.json")):
        with open(path, encoding="utf-8") as f:
            say = json.load(f)
        if say["target"] in things:
            size, code = os.path.getsize(os.path.join(out, say["archive"])), f"{say['code']:,}" if "code" in say else ""
            lines.append(f"| {say['target']} | {size:,} | {code} | {say.get('shared') or ''} |")
    return "\n".join(lines)


def build(pattern, out):
    """Returns whether something has failed. In that case, everything else is there."""
    things, failed = choose(pattern)[1], []

    def run(script, argument):
        done = subprocess.run([f"{ROOT}/{script}", argument], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        return done.returncode == 0, done.stdout[-3000:]

    def done(name, seconds, fine, log):
        print(f"{'ok    ' if fine else 'FAILED'} {name}, {seconds:.0f} s", flush=True)
        if not fine:
            failed.append(name)
            packages.error(f"{name} failed", log)

    for name, seconds, archive, log in packages.build_all([t for t in things if t not in BUNDLES], out):
        fine = bool(archive)
        if fine and name in DAMAGED:
            fine, log = run("ci/packages/test_check.py", archive)
        done(name, seconds, fine, log)
    for name in [t for t in things if t in BUNDLES]:
        start = time.time()
        fine, log = run(BUNDLES[name][0], out)
        done(name, time.time() - start, fine, log)
    text = f"{len(things) - len(failed)} of {len(things)} packages and bundles built."
    if failed:
        text += f"\n\n**These failed: {', '.join(failed)}.** To repeat it: `ci/bundles/run.py --build '^{failed[0]}$'`"
    packages.summary(text + "\n" + table(out, things))
    return bool(failed)


def same(folder, things):
    with tempfile.TemporaryDirectory() as other:
        # In another folder, because that must not make a difference, either
        shutil.copytree(ROOT, f"{other}/copy", symlinks=True, ignore=shutil.ignore_patterns("target"))
        command = [f"{other}/copy/ci/bundles/run.py", "--build", f"^({'|'.join(things)})$"]
        failed = subprocess.run(command, env={**os.environ, "OUT": f"{other}/out", "GITHUB_STEP_SUMMARY": ""}).returncode != 0
        files, different = sorted(os.listdir(f"{other}/out")), []
        for name in files:
            paths = f"{folder}/{name}", f"{other}/out/{name}"
            if not all(map(os.path.exists, paths)) or len({open(path, "rb").read() for path in paths}) > 1:
                different.append(name)
    packages.summary(f"{len(files) - len(different)} of {len(files)} files are the same when everything is built again in another folder here." + (
        "\n\n**Not everything could be built.**" if failed else "") + (f"\n\n**Different: {', '.join(different)}**" if different else ""))
    return failed or bool(different) or not files


def main():
    command, *args = sys.argv[1:] or [""]
    if command == "--list" and not args:
        for job, tests in choose("")[0].items():
            print(f"{job} ({JOBS[job][0]}): {' '.join(tests)}")
    elif command == "--plan" and len(args) <= 1:
        jobs = choose((args or [""])[0])[0]
        print("jobs=" + json.dumps([
            {"name": job, "machine": JOBS[job][0], "command": " ".join([JOBS[job][2], *tests])} for job, tests in jobs.items()]))
    elif command == "--build" and len(args) <= 1:
        sys.exit(build((args or [""])[0], os.path.abspath(os.environ.get("OUT", f"{ROOT}/target/packages"))))
    elif command == "--same" and args:
        sys.exit(same(args[0], args[1:] or choose("")[1]))
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
