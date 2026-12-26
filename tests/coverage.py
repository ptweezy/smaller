#!/usr/bin/env python3
"""Shows the code of the library that no test reaches.

coverage.py [--toolchain T] [--llvm SUFFIX] [--conditions] [ARGUMENT of the test program...]
coverage.py [--toolchain T] [--llvm SUFFIX] [--conditions] --fuzz FUZZER...
    the same for the inputs of these fuzzers, which are in fuzz/build/*/corpus (see fuzz/run.sh)

It needs llvm-profdata and llvm-cov. They have to be at least as new as the compiler's LLVM, so another Rust may be needed:
--toolchain 1.98.1 uses that one, --llvm=-21 the programs whose names end like that. The arguments choose tests, for example
`compress::`. Code that needs other CPU features than this computer has is never reached. --conditions also shows which
conditions have never been true, or never false. That is an unstable option of the compiler.
"""
import argparse, glob, json, os, pathlib, platform, re, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent.parent
FOLDER = HERE / "target/coverage"


def run(cmd, env=None, **more):
    p = subprocess.run([str(c) for c in cmd], cwd=HERE, env={**os.environ, **(env or {})}, text=True, **more)
    if p.returncode:
        sys.exit(f"{cmd[0]} failed:\n{(p.stdout or '')[-5000:]}{(p.stderr or '')[-5000:]}")
    return p.stdout


def not_reached(segments, lines):
    """What has never run: number of a line -> first and last column"""
    parts = {}
    for this, following in zip(segments, segments[1:]):
        (line, column, count, has_count, _, is_gap), (end, end_column) = this[:6], following[:2]
        if count or not has_count or is_gap:
            continue
        for n in range(line, end + 1):
            first, last = column - 1 if n == line else 0, end_column - 1 if n == end else len(lines[n - 1])
            if re.search(r"\w", lines[n - 1][first:last]):
                old = parts.get(n, (first, last))
                parts[n] = min(first, old[0]), max(last, old[1])
    return parts


def one_sided(branches):
    """Conditions that always had the same value: position -> that value"""
    counts = {}
    for *place, true, false in (b[:6] for b in branches):
        old = counts.get(tuple(place), (0, 0))
        counts[tuple(place)] = old[0] + true, old[1] + false
    return {place: true > 0 for place, (true, false) in counts.items() if (true > 0) != (false > 0)}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--toolchain", default="")
    p.add_argument("--llvm", default="", help="the end of the names of LLVM's programs")
    p.add_argument("--conditions", action="store_true")
    p.add_argument("--fuzz", metavar="FUZZER", nargs="+", default=[])
    a, arguments = p.parse_known_args()
    tool = lambda name: shutil.which(name + a.llvm) or sys.exit(f"there is no {name}{a.llvm}")
    profdata, cov = tool("llvm-profdata"), tool("llvm-cov")

    shutil.rmtree(FOLDER / "profiles", ignore_errors=True)
    flags = ["-Cinstrument-coverage"]  # These are added to the settings in .cargo/config.toml.
    env = {"CARGO_TARGET_DIR": str(FOLDER),
           # The processes of a test add their numbers to one of a few files.
           "LLVM_PROFILE_FILE": str(FOLDER / "profiles/%8m.profraw")}
    if a.conditions:
        flags.append("-Zcoverage-options=branch")
        env["RUSTC_BOOTSTRAP"] = "1"
    cargo = ["cargo", *([f"+{a.toolchain}"] if a.toolchain else [])]
    build = ["-q", "--release", "--ignore-rust-version"]
    if a.fuzz:
        found = sorted(glob.glob("/usr/lib*/clang/*/lib/*/libclang_rt.fuzzer*.a") + glob.glob("/usr/lib/llvm-*/lib/clang/*/lib/*/libclang_rt.fuzzer*.a"))
        found = [f for f in found if platform.machine() in f and re.search(r"fuzzer(-\w+)?\.a$", f)]
        library = os.environ.get("FUZZER_LIB") or (found or sys.exit("there is no libFuzzer"))[-1]
        flags += [f"-Clink-arg={arg}" for arg in (library, "-lstdc++", "-lgcc", "-lm")]
        programs = [FOLDER / "release" / name for name in a.fuzz]
        for name, program in zip(a.fuzz, programs):
            run([*cargo, "build", *build, "--config", f"build.rustflags={flags}", "--manifest-path", "fuzz/Cargo.toml", "--bin", name], env)
            corpus = HERE / "fuzz/build" / name / "corpus"
            run([program, "-runs=0", corpus], env, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
            print(f"{len(list(corpus.iterdir()))} inputs of the fuzzer {name}")
    else:
        text = run([*cargo, "test", *build, "--config", f"build.rustflags={flags}", "--lib", "--test", "all", "--no-run", "--message-format=json"],
                   env, stdout=subprocess.PIPE)
        programs = re.findall(r'"executable":"([^"]+)"', text)  # the unit tests, and those in tests/
        for program in programs:
            print(run([program, *arguments], env, stdout=subprocess.PIPE, stderr=subprocess.PIPE).strip().splitlines()[-1])
    run([profdata, "merge", "-sparse", *(FOLDER / "profiles").glob("*.profraw"), "-o", FOLDER / "all.profdata"])
    objects = [programs[0], *(f"-object={program}" for program in programs[1:])]
    text = run([cov, "export", *objects, f"-instr-profile={FOLDER / 'all.profdata'}"], stdout=subprocess.PIPE)

    for file in sorted(json.loads(text)["data"][0]["files"], key=lambda f: f["filename"]):
        path = HERE / file["filename"]
        if not path.is_relative_to(HERE / "src") or path.name == "tests.rs":
            continue
        regions, lines = file["summary"]["regions"], file["summary"]["lines"]
        print(f"\n{path.relative_to(HERE)}: {lines['percent']:.1f} % of the lines, {regions['percent']:.1f} % of the regions")
        code = path.read_text().splitlines()
        for n, (first, last) in sorted(not_reached(file["segments"], code).items()):
            text, part = code[n - 1].strip(), code[n - 1][first:last].strip()
            print(f"{n:5}  {text}" + (f"   <- {part}" if 2 * len(part) < len(text) else ""))
        for (n, first, end, last), value in sorted(one_sided(file.get("branches", [])).items()):
            text = code[n - 1][first - 1 : last - 1 if n == end else None]
            print(f"{n:5}  always {str(value).lower()}: {text}")


main()
