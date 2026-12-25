#!/usr/bin/env python3
"""Lists the platforms that the C library gets built for: all that the Rust compiler knows, except for a few.

targets.py [REGEX]          one line per platform: name, operating system, Rust's tier, and "ready" or "source"
targets.py --not [REGEX]    those that can't be built, and why

"ready" means that rustup has a compiled `core` for it. For the others, it has to be built from its source. The list comes
from the compiler, so a new version of Rust adds its new platforms by itself.
"""
import json, os, re, subprocess, sys

CANNOT = {
    r"avr-none|msp430-none-elf": "16-bit: the tables are too large for these",
    r"amdgcn-amd-amdhsa": "only builds for one GPU at a time, not for all",
    r"xtensa-.*": "Rust's compiler fails (LLVM can't translate it)",
    r"mipsisa(32|64)r6.*": "Rust's compiler crashes",
    r"powerpc64-ibm-aix": "Rust's compiler crashes",
}


def rustc(*args):
    env = {**os.environ, "RUSTC_BOOTSTRAP": "1"}  # The JSON is only printed for those who ask for unstable things.
    return subprocess.run(["rustc", "-Zunstable-options", *args], env=env, check=True, capture_output=True, text=True).stdout


def targets():
    specs = json.loads(rustc("--print", "all-target-specs-json"))
    ready = {line.split()[0] for line in subprocess.run(["rustup", "target", "list"], check=True, capture_output=True, text=True).stdout.splitlines()}
    for name, spec in sorted(specs.items()):
        yield name, spec.get("os", "none"), spec.get("metadata", {}).get("tier") or 3, "ready" if name in ready else "source"


def why_not(name):
    return next((why for pattern, why in CANNOT.items() if re.fullmatch(pattern, name)), None)


def main():
    args = sys.argv[1:]
    left_out = args[:1] == ["--not"]
    wanted = re.compile((args[1:] if left_out else args or [""])[0] if len(args) > left_out else "")
    for name, system, tier, std in targets():
        if wanted.search(name) and bool(why_not(name)) == left_out:
            print(name, *((why_not(name),) if left_out else (system, tier, std)), sep="\t")


if __name__ == "__main__":
    main()
