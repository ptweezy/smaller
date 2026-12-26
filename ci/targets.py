#!/usr/bin/env python3
"""Lists the platforms that the C library gets built for: all that the Rust compiler knows, except for a few.

targets.py [REGEX]          one line per platform: name, operating system, Rust's tier, and "ready" or "source"
targets.py --not [REGEX]    those that can't be built, and why
targets.py --about TARGET   what package.sh has to know about one, as variables for the shell
targets.py --linkers        the packages of Ubuntu that have linkers for platforms that Rust has none for

"ready" means that rustup has a compiled `core` for it. For the others, it has to be built from its source. The list comes
from the compiler, so a new version of Rust adds its new platforms by itself.
"""
import functools, json, os, re, shlex, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
with open(os.path.join(ROOT, "Cargo.toml"), encoding="utf-8") as f:
    NAME, VERSION = re.search(r'^name = "(.*)"\nversion = "(.*)"', f.read(), re.M).groups()

CANNOT = {
    r"avr-none|msp430-none-elf": "16-bit: the library needs more memory than these can address",
    r"amdgcn-amd-amdhsa": "a library for this only works on one kind of GPU",
    r"bpf(eb|el)-unknown-none|nvptx64-nvidia-cuda": "Rust makes no machine code for these, only LLVM's intermediate code",
    r"m68k-.*": "this CPU needs LLVM 24 (its issue 152816), and Rust 1.100 has LLVM 23",
    r"xtensa-.*": "these CPUs need LLVM 24 (its issues 195412 and 241308), and Rust 1.100 has LLVM 23",
    r"powerpc64-ibm-aix": "this system needs Rust 1.101",
}

# What some platforms need from the compiler besides its usual settings
FLAGS = {
    # Unwind tables would need functions of the C compiler's own library. C libraries usually have no such tables on ARM. Those of
    # Windows and of Apple's systems are different: they need nothing, and Windows doesn't work without them.
    r"(arm|thumb)(?!.*-(apple|windows)-).*": "-Cforce-unwind-tables=no",
    # OpenBSD stops programs that jump to a place without a mark, if the CPU can do that: Intel's since 2020, and ARM's since v8.5.
    # C compilers make these marks there, but Rust's has to be asked. Other CPUs take them for instructions that do nothing.
    r"x86_64-.*-openbsd": "-Zcf-protection=branch",
    r"aarch64-.*-openbsd": "-Zbranch-protection=bti",
}
# Before LLVM 24, compiler_builtins needs many small pieces for these CPUs (LLVM's issue 228690).
SPLIT = r"mipsisa(32|64)r6.*"

# The systems with shared libraries, and what their C library is called. Our shared library says that it needs that one. With "",
# it doesn't, because the name isn't known for sure, or because that is the custom (OpenBSD). It works without, too: a program has
# loaded its C library anyway.
C_LIBRARY = {
    "android": "libc.so",
    "dragonfly": "libc.so.8",
    "freebsd": "libc.so.7",
    "fuchsia": "libc.so",
    "haiku": "libroot.so",
    "helenos": "",
    "hurd": "libc.so.0.3",
    "illumos": "libc.so.1",
    "l4re": "",
    "linux gnu": "libc.so.6",
    "linux musl": "libc.so",
    "linux ohos": "libc.so",
    "linux uclibc": "",
    "managarm": "",
    "netbsd": "libc.so.12",
    "nto": "",
    "openbsd": "",
    "qnx": "",
    "qurt": "",
    "redox": "",
    "solaris": "libc.so.1",
    "vxworks": "",
}
# Rust's linker (LLVM's) doesn't know C-SKY, 32-bit SPARC, 64-bit ARM with 32-bit pointers, and an old convention of 64-bit
# PowerPC, and it isn't ready for the shared libraries of 64-bit SPARC. GNU's linker is good at all of them. The names are those of
# Ubuntu's packages (binutils-sparc64-linux-gnu and so on). It has none for C-SKY.
OTHER_LINKER = {
    "aarch64 ilp32": "aarch64-linux-gnu-ld -m aarch64linux32",
    "csky": "",
    "powerpc64 elfv1": "powerpc64-linux-gnu-ld",
    "sparc": "sparc64-linux-gnu-ld -m elf32_sparc",
    "sparc64": "sparc64-linux-gnu-ld",
}
# Rust's linker doesn't know the CPUs of Apple's oldest computers, phones and watches, nor the variants arm64e and x86_64h.
# Programs for ARM64EC can also use the DLL for x86-64. Windows 11 doesn't run programs for 32-bit ARM any more, so nothing here
# could test a DLL for them. HelenOS can't load shared libraries on ARM64, and on PowerPC only those with old jump tables, which
# Rust's linker doesn't make.
NOT_SHARED = r"(arm64e|armv7|i[36]86|x86_64h).*-apple-.*|arm64ec-.*|thumbv7a-.*-windows-.*|(aarch64|powerpc)-.*-helenos"


def rustc(*args):
    # The JSON is only printed for those who ask for unstable things. Variables like MACOSX_DEPLOYMENT_TARGET would change which
    # versions of the systems the packages are for.
    env = {name: value for name, value in os.environ.items() if not name.endswith("_DEPLOYMENT_TARGET")} | {"RUSTC_BOOTSTRAP": "1"}
    return subprocess.run(["rustc", "-Zunstable-options", *args], env=env, check=True, capture_output=True, text=True).stdout


@functools.cache
def specs():
    return json.loads(rustc("--print", "all-target-specs-json"))


def targets():
    ready = {line.split()[0] for line in subprocess.run(["rustup", "target", "list"], check=True, capture_output=True, text=True).stdout.splitlines()}
    for name, spec in sorted(specs().items()):
        yield name, spec.get("os", "none"), spec.get("metadata", {}).get("tier") or 3, "ready" if name in ready else "source"


def first(table, name, default=None):
    return next((value for pattern, value in table.items() if re.fullmatch(pattern, name)), default)


def tools():
    """The folder with Rust's own copies of LLVM's tools: llvm-nm, rust-lld and so on"""
    return os.path.join(os.path.dirname(rustc("--print", "target-libdir").strip()), "bin")


def about(name, spec):
    """{variable: value} for package.sh"""
    system, env, arch = spec.get("os", "none"), spec.get("env", ""), spec["arch"]
    linker = OTHER_LINKER.get(f"{arch} {spec.get('abi')}", OTHER_LINKER.get(arch, "rust-lld -flavor gnu"))
    if spec.get("target-endian") == "big":
        # GNU's linker wants to know it, and new ARM CPUs still read their instructions with the lowest byte first (BE8).
        linker += {"aarch64 ilp32": " -EB", "arm eabi": " --be8", "arm eabihf": " --be8"}.get(f"{arch} {spec.get('abi')}", "")
    # The format of its object files, or who makes the package: package-apple.sh or package-windows.sh
    kind = ("apple" if "-apple-" in name else "windows" if re.search("-windows-|cygwin", name) else
            "wasm" if arch.startswith("wasm") else spec.get("binary-format", "elf"))
    v = {
        "format": kind,
        "archive_format": spec.get("archive-format", "gnu").replace("aix_big", "bigarchive"),  # as llvm-ar calls it
        "flags": first(FLAGS, name, ""),
        # In how many parts compiler_builtins gets compiled. In COFF files, all code is in sections with the same name. objects.py
        # can only take out single functions there if each has a file of its own.
        "units": 10000 if kind == "coff" or re.fullmatch(SPLIT, name) else 1,
        "linker": linker,
        # What is behind the .so in the names of the shared library, or nothing if there is none. plain: nothing, minor: .0.1,
        # full: .0.1.0, with a link from .0
        "shared": "",
        "c_library": "",
        # The largest pages of memory that the shared library works with. Linkers know for every CPU what is usual. For SPARC, that is
        # 1 MB, which makes the file as large, but no system there has more than 16 KB. Android has its own rule:
        # https://developer.android.com/guide/practices/page-sizes
        "pages": "",
        "hash_style": "sysv" if arch.startswith("mips") else "both",
    }
    if system == "android" or arch in ("sparc", "sparc64"):
        v["pages"] = 4096 if system == "android" and spec["target-pointer-width"] == 32 else 16384
    key = f"{system} {env}" if system == "linux" else system
    if re.fullmatch(NOT_SHARED, name):
        return v
    if kind == "elf" and spec.get("dynamic-linking") and linker and key in C_LIBRARY:
        v["shared"] = "plain" if system in ("android", "fuchsia") or env == "ohos" else "minor" if system == "openbsd" else "full"
        v["c_library"] = C_LIBRARY[key]
    if kind in ("apple", "windows"):
        v["shared"] = "full"
    return v


def main():
    args = sys.argv[1:]
    if args == ["--linkers"]:
        print(*sorted({f"binutils-{linker.split('-ld')[0]}" for linker in OTHER_LINKER.values() if linker}))
        return
    if args[:1] == ["--about"]:
        name, all_specs = args[1], specs()
        if name not in all_specs:
            sys.exit(f"targets.py: {subprocess.check_output(['rustc', '--version'], text=True).strip()} doesn't know the platform {name}")
        for variable, value in about(name, all_specs[name]).items():
            print(f"{variable}={shlex.quote(str(value))}")
        return
    left_out = args[:1] == ["--not"]
    wanted = re.compile((args[1:] if left_out else args or [""])[0] if len(args) > left_out else "")
    for name, system, tier, std in targets():
        why_not = first(CANNOT, name)
        if wanted.search(name) and bool(why_not) == left_out:
            print(name, *((why_not,) if left_out else (system, tier, std)), sep="\t")


if __name__ == "__main__":
    main()
