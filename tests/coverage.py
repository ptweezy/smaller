#!/usr/bin/env python3
"""Shows the code of the library that no test reaches.

coverage.py [--toolchain T] [--llvm SUFFIX] [ARGUMENT of the test program...]

It needs llvm-profdata and llvm-cov. They have to be at least as new as the compiler's LLVM, so another Rust may be needed:
--toolchain 1.98.1 uses that one, --llvm=-21 the programs whose names end like that. The arguments choose tests, for example
`compress::`. Code that needs other CPU features than this computer has is never reached.
"""
import argparse, json, os, pathlib, re, shutil, subprocess, sys

HERE = pathlib.Path(__file__).resolve().parent.parent
FOLDER = HERE / "target/coverage"


def run(cmd, env=None, **more):
    p = subprocess.run([str(c) for c in cmd], cwd=HERE, env={**os.environ, **(env or {})}, text=True, **more)
    if p.returncode:
        sys.exit(f"{cmd[0]} failed:\n{(p.stdout or '')[-5000:]}{(p.stderr or '')[-5000:]}")
    return p.stdout


def not_reached(segments, lines):
    """The parts of a file that have never run: (line number, text)"""
    parts = []
    for this, following in zip(segments, segments[1:]):
        (line, column, count, has_count, _, is_gap), (end, end_column) = this[:6], following[:2]
        if count or not has_count or is_gap:
            continue
        for n in range(line, end + 1):
            text = lines[n - 1]
            part = text[column - 1 if n == line else 0 : end_column - 1 if n == end else len(text)]
            if re.search(r"\w", part):
                parts.append((n, part.strip() if part.strip() == text.strip() else f"{text.strip()}   <- {part.strip()}"))
    return parts


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--toolchain", default="")
    p.add_argument("--llvm", default="", help="the end of the names of LLVM's programs")
    a, arguments = p.parse_known_args()
    tool = lambda name: shutil.which(name + a.llvm) or sys.exit(f"there is no {name}{a.llvm}")
    profdata, cov = tool("llvm-profdata"), tool("llvm-cov")

    shutil.rmtree(FOLDER / "profiles", ignore_errors=True)
    env = {"RUSTFLAGS": "-Cinstrument-coverage", "CARGO_TARGET_DIR": str(FOLDER),
           # The processes of a test add their numbers to one of a few files.
           "LLVM_PROFILE_FILE": str(FOLDER / "profiles/%8m.profraw")}
    cargo = ["cargo", *([f"+{a.toolchain}"] if a.toolchain else []), "test", "-q", "--release", "--ignore-rust-version"]
    text = run([*cargo, "--test", "all", "--no-run", "--message-format=json"], env, stdout=subprocess.PIPE)
    program = re.findall(r'"executable":"([^"]*/all-[^"]+)"', text)[0]
    print(run([program, *arguments], env, stdout=subprocess.PIPE, stderr=subprocess.PIPE).strip().splitlines()[-1])
    run([profdata, "merge", "-sparse", *(FOLDER / "profiles").glob("*.profraw"), "-o", FOLDER / "all.profdata"])
    text = run([cov, "export", program, f"-instr-profile={FOLDER / 'all.profdata'}"], stdout=subprocess.PIPE)

    for file in sorted(json.loads(text)["data"][0]["files"], key=lambda f: f["filename"]):
        path = HERE / file["filename"]
        if not path.is_relative_to(HERE / "src"):
            continue
        regions, lines = file["summary"]["regions"], file["summary"]["lines"]
        print(f"\n{path.relative_to(HERE)}: {lines['percent']:.1f} % of the lines, {regions['percent']:.1f} % of the regions")
        for line, part in dict.fromkeys(not_reached(file["segments"], path.read_text().splitlines())):
            print(f"{line:5}  {part}")


main()
