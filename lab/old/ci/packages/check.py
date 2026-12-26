#!/usr/bin/env python3
"""check.py ARCHIVE... - looks into packages of the C library, without running anything from them

Most platforms can't be tested on the computer that builds their packages. This works for all of them, and finds these mistakes:
  - files are missing or too many, or the .json file beside the archive says something else
  - a library is for another CPU
  - a function of the header isn't there, or other names can be seen from outside, which could clash with other libraries
  - a library needs functions that a C library doesn't have
  - the shared library has the wrong name for programs, its links are wrong, or it needs something from the system that isn't
    everywhere: text relocations, memory that is writable and executable, a stack that is executable, small pages, jumps to
    places without a mark
  - C and C++ compilers don't accept the header (with clang, if it is here and knows the platform)
It prints one line for each package, and fails at the end if something is wrong.
"""
import json, os, re, shutil, struct, subprocess, sys, tarfile, tempfile, zipfile

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import targets
from pack import LINKER_MAKES
from targets import NAME

# The numbers that object files have for the CPUs: https://www.sco.com/developers/gabi/latest/ch4.eheader.html
ELF = {
    "sparc v8plus": 18, "aarch64": 183, "arm": 40, "avr": 83, "bpf": 247, "csky": 252, "hexagon": 164, "loongarch32": 258, "loongarch64": 258,
    "m68k": 4, "mips": 8, "mips32r6": 8, "mips64": 8, "mips64r6": 8, "msp430": 105, "powerpc": 20, "powerpc64": 21, "riscv32": 243,
    "riscv64": 243, "s390x": 22, "sparc": 2, "sparc64": 43, "x86": 3, "x86_64": 62, "xtensa": 94,
}
COFF = {"x86": 0x14C, "x86_64": 0x8664, "arm": 0x1C4, "aarch64": 0xAA64, "arm64ec": 0xA641}
# For Apple's systems, by the first word in the platform's name. The second number is the variant of the CPU.
MACH_O = {
    "aarch64": (0x0100000C, 0), "arm64_32": (0x0200000C, 1), "arm64e": (0x0100000C, 2), "armv7k": (12, 12), "armv7s": (12, 11),
    "i386": (7, 3), "i686": (7, 3), "x86_64": (0x01000007, 3), "x86_64h": (0x01000007, 8),
}

# What the library may need: functions that every C library has. Before you add one, make sure that all systems of that kind have
# it, also their oldest versions, or packages stop working there.
NEEDS = {
    r".*": rf"abort|[cm]alloc|free|mem(cmp|cpy|move|set)|{LINKER_MAKES}",
    r"aarch64.*(android|linux).*": r"getauxval",  # which features the CPU has
    r"aarch64.*(freebsd|openbsd)": r"elf_aux_info",
    r"aarch64-linux-android": r"__system_property_get",  # which CPU it is, because Android says something wrong about one of them
    r".*-linux-gnu([amt]san)": r"__[amt]san_\w+",
    r"powerpc64-ibm-aix": r"\.(abort|[cm]alloc|free|memcmp|___(bzero|memmove|memset)64)",  # AIX has its own names for some of them.
    r"sparc-.*-none-elf": r"\.u?(div|mul|rem)",  # The first SPARCs can't multiply, so every C compiler for them has these.
    r"wasm32-wasip3": r"__wasm_[gs]et_stack_pointer",
    r"wasm32-wali-linux-musl": r"bcmp",  # a memcmp() that only looks for equality. objects.py renames it for the others.
    r".*-apple-.*": r"(__)?bzero|memset_pattern16|sysctlbyname",
    # Every compiler for Windows has one of these to make room on the stack. Microsoft's C library defines _fltused, for all code
    # with floating point. __imp_malloc and the like must not be among them, because they only work in programs that have the C
    # library as a DLL.
    r".*-windows-.*": r"_*(chkstk(_ms|_arm64ec)?|alloca)|(__imp_)?IsProcessorFeaturePresent|__os_arm64x_\w+|_fltused",
    # Divisions of 64-bit numbers, and on ARM also of others. Every compiler for these 32-bit CPUs has them, too.
    r"(i[36]86|armv7).*-(windows|apple)-.*": r"__udivdi3|_aulldiv",
    r"armv7.*-apple-.*": r"__u?(div|mod)si3",
    r"thumbv7a-.*-windows-.*": r"__rt_([su]div|udiv64)",
    r".*-cygwin": r"___chkstk_ms|__imp_(abort|[cm]alloc|free)",
}
# Names that many libraries share. The linker keeps one of each: constants in COFF files, and what AddressSanitizer and SGX need.
SHARED = r"__(real|[xyz]mm)@[0-9a-f]+|___asan_globals_registered|__llvm_lvi_thunk_\w+"

problems = []


def run(*args, **options):
    return subprocess.run(args, capture_output=True, text=True, **options)


def object_file(data):
    """What an object file or a shared library is for, such as ("ELF", 64, "little", 62)"""
    if data[:4] == b"\x7fELF":
        order = "<" if data[5] == 1 else ">"
        return "ELF", 32 * data[4], "little" if data[5] == 1 else "big", struct.unpack(order + "H", data[18:20])[0]
    if data[:4] == b"\0asm":
        return ("wasm",)
    if data[:4] in (b"\xcf\xfa\xed\xfe", b"\xce\xfa\xed\xfe"):
        cpu, variant = struct.unpack("<2I", data[4:12])
        return "Mach-O", cpu, variant & 0xFFFFFF
    if data[:2] == b"\x01\xf7":
        return ("XCOFF",)
    if data[:2] == b"MZ":
        data = data[struct.unpack("<I", data[60:64])[0] + 4 :]
    return "COFF", struct.unpack("<H", data[:2])[0]


def members(library):
    """The contents of the files in a static library"""
    for name in run("llvm-ar", "t", library).stdout.splitlines():
        yield subprocess.run(["llvm-ar", "p", library, name], capture_output=True).stdout


def symbols(path, *options):
    """(defined, undefined): the global names in a library, and those that it needs from others"""
    defined, undefined = set(), set()
    out = run("llvm-nm", "-g", "-P", *options, path)
    if out.returncode or not out.stdout:
        problems.append(f"llvm-nm can't read {os.path.basename(path)}: {out.stderr.strip()}")
    for line in out.stdout.splitlines():
        if line and not line.endswith(":"):  # the name of an object in the library
            name, kind = line.split()[:2]
            (undefined if kind in "Uvw" else defined).add(name)
    return defined, undefined - defined


def check_symbols(what, defined, undefined, functions, allowed):
    others = {d for d in defined - functions if not re.fullmatch(rf"_?{NAME}_internal_.*|{SHARED}", d)}
    for names, says in (
        (functions - defined, "it doesn't have"),
        (others, "these names can be seen from outside:"),
        ({u for u in undefined if not re.fullmatch(allowed, u)}, "it needs these, which a C library doesn't have:"),
    ):
        if names:
            shown = sorted(names)
            problems.append(f"{what}: {says} {', '.join(shown[:12])}{f' and {len(shown) - 12} more' if len(shown) > 12 else ''}")


def check_shared(folder, spec, about, version):
    """What a system's loader needs to know. Only for ELF files."""
    lib = f"{folder}/lib"
    plain = f"lib{NAME}.so"
    soname = {"plain": plain, "minor": f"{plain}.{'.'.join(version.split('.')[:2])}", "full": f"{plain}.{version.split('.')[0]}"}[about["shared"]]
    file = f"{plain}.{version}" if about["shared"] == "full" else soname
    links = {name: os.readlink(f"{lib}/{name}") for name in os.listdir(lib) if os.path.islink(f"{lib}/{name}")}
    right = {**({soname: file} if soname != file else {}), **({plain: soname} if plain != soname else {})}
    if links != right:
        problems.append(f"the links to the shared library should be {right}, not {links}")
    out = run("llvm-readobj", "--elf-output-style=GNU", "-d", "-l", "-V", f"{lib}/{plain}").stdout
    names = re.findall(r"\(SONAME\)\s+Library soname: \[(.*)\]", out)
    if names != [soname]:
        problems.append(f"programs will look for the shared library with the name {names} instead of {soname}")
    needed = re.findall(r"\(NEEDED\)\s+Shared library: \[(.*)\]", out)
    if needed != [about["c_library"]] * bool(about["c_library"]):
        problems.append(f"the shared library needs {needed} instead of {about['c_library'] or 'nothing'}")
    segments = re.findall(r"^  (\w+) +0x\w+ 0x\w+ 0x\w+ 0x\w+ 0x\w+ ([R ][W ][E ]) (0x\w+)", out, re.M)
    if spec["os"] in ("illumos", "solaris"):  # package.sh says why.
        if re.search(r"^  LOAD +0x\w+ 0x\w+ 0x\w+ 0x0+ ", out, re.M):
            problems.append("a part of the shared library is nothing but zeros, which loaders on this system don't expect")
    # Loaders for MIPS write into the table of addresses while the program runs.
    elif not any(kind == "GNU_RELRO" for kind, _, _ in segments) and not spec["arch"].startswith("mips"):
        problems.append("the shared library's tables of addresses stay writable (no RELRO)")
    if [flags for kind, flags, _ in segments if kind == "GNU_STACK"] != ["RW "]:
        problems.append("the shared library makes the stack executable")
    # Loaders for SPARC write the code that calls functions of other libraries.
    if any("W" in flags and "E" in flags for kind, flags, _ in segments if kind == "LOAD") and not spec["arch"].startswith("sparc"):
        problems.append("the shared library has memory that is writable and executable")
    # Most CPUs have relocations with the number that gets added (RELA), these have others (REL), and loaders only know one kind.
    wrong = "RELA" if spec["arch"] in ("arm", "x86") or spec["arch"].startswith("mips") else "REL"
    if re.search(rf"\({wrong}(ENT)?\)|\(PLTREL\)\s+{wrong}$", out, re.M):
        problems.append(f"the shared library has relocations of the kind {wrong}, which loaders for this CPU don't know")
    # From ARMv6 on, CPUs read their instructions with the lowest byte first, also if everything else has the highest one first.
    with open(f"{lib}/{plain}", "rb") as f:
        if spec["arch"] == "arm" and spec.get("target-endian") == "big" and not f.read(40)[37] & 0x80:
            problems.append("the shared library doesn't have the mark BE8, so its instructions are in the wrong order")
    if "TEXTREL" in out:
        problems.append("the shared library has text relocations, which many systems refuse to load")
    # Only these CPUs have no systems with larger pages than 4096 bytes.
    pages = about["pages"] or (4096 if re.fullmatch("x86.*|riscv.*|s390x", spec["arch"]) else 65536)
    if (works := min(int(align, 16) for kind, _, align in segments if kind == "LOAD")) < pages:
        problems.append(f"the shared library only works with memory pages up to {works} bytes, and some have {pages}")
    if versions := re.findall(r"Name: (\S+)\s+Flags: \S+\s+Version: \d+", out):
        problems.append(f"the shared library needs versions of the C library: {versions}")


def check_oldest(what, file, target):
    """Libraries for Apple's systems say from which version on they work."""
    out = run("llvm-objdump", "--macho", "--private-headers", file).stdout
    versions = re.findall(r"^\s+(?:minos|cmd LC_VERSION_MIN_\w+\n\s+cmdsize \d+\n\s+version) ([\d.]+)$", out, re.M)
    oldest = targets.rustc("--print", "deployment-target", "--target", target).strip().partition("=")[2]
    if set(versions) != {oldest}:
        problems.append(f"{what} works from the system's version {sorted(set(versions))} on, instead of {oldest}")


def check_dylib(folder, says, version):
    """What a system's loader needs to know, for Apple's systems"""
    short, lib = version.split("-")[0].split("."), f"{folder}/lib"
    file = f"lib{NAME}.{short[0]}.dylib"
    if not os.path.islink(f"{folder}/{says['shared']}") or os.readlink(f"{folder}/{says['shared']}") != file:
        problems.append(f"{says['shared']} should be a link to {file}")
    out = run("llvm-objdump", "--macho", "--dylibs-used", f"{lib}/{file}").stdout
    libraries = re.findall(r"^\s+(\S+) \(compatibility version ([\d.]+), current version ([\d.]+)\)", out, re.M)
    right = [(f"@rpath/{file}", f"{short[0]}.{short[1]}.0", ".".join(short)), ("/usr/lib/libSystem.B.dylib", "1.0.0", "1.0.0")]
    if libraries != right:
        problems.append(f"the shared library has these names, with versions: {libraries} instead of {right}")
    check_oldest("the shared library", f"{lib}/{file}", says["target"])


def check_dll(file, functions, target, version):
    """What Windows needs to know. A name in a DLL has no _ in front."""
    out = run("llvm-readobj", "--file-headers", "--coff-exports", "--coff-imports", "--coff-resources", file).stdout
    exports = set(re.findall(r"^Export \{\n  Ordinal: .*\n  Name: (.*)$", out, re.M))
    check_symbols("the DLL", exports, set(), functions, "")
    allowed = "msvcrt" if "-win7-" in target else "cygwin1" if "cygwin" in target else r"api-ms-win-crt-(heap|private|runtime|string)-l1-1-0"
    if others := {dll for dll in re.findall(r"^Import \{\n  Name: (.*)$", out, re.M) if not re.fullmatch(rf"({allowed}|kernel32)\.dll", dll)}:
        problems.append(f"the DLL needs these, which not every computer has: {sorted(others)}")
    for flag in "DYNAMIC_BASE", "NX_COMPAT", *(["HIGH_ENTROPY_VA"] if "AddressSize: 64bit" in out else []):
        if f"IMAGE_DLL_CHARACTERISTICS_{flag} " not in out:
            problems.append(f"the DLL doesn't have the mark {flag}")
    if "AddressSize: 64bit" in out and "ExceptionTableSize: 0x0\n" in out:
        problems.append("the DLL has no unwind tables, so Windows can't find a program's handler when something goes wrong in it")
    with open(file, "rb") as f:
        if "Type: VERSIONINFO" not in out or f"ProductVersion\0{version}\0".encode("utf-16le") not in f.read():
            problems.append(f"the DLL doesn't say that it has the version {version}")


def check_header(folder, spec):
    """True if a compiler for this platform accepts the header, None if there is none"""
    for args in ["-xc", "-std=c99"], ["-xc", "-std=c23"], ["-xc++", "-std=c++98"], ["-xc++", "-std=c++20"]:
        out = run(
            "clang", f"--target={spec['llvm-target']}", "-fsyntax-only", "-ffreestanding", "-nostdlibinc", "-Wall", "-Wextra", "-Werror", "-pedantic",
            *args, "-", input=f'#include "{folder}/include/{NAME}.h"\n',
        )
        if re.search("unknown target|unsupported|unknown argument|not a recognized|target triple .* is invalid", out.stderr):
            return None
        if out.returncode:
            problems.append(f"clang {' '.join(args)} doesn't accept {NAME}.h: {out.stderr.strip()}")
    return True


def check(archive, temporary, specs):
    """Adds to the list of problems, and returns a few words"""
    name = os.path.basename(archive).removesuffix(".tar.gz").removesuffix(".zip")
    with open(archive.removesuffix(".tar.gz").removesuffix(".zip") + ".json", encoding="utf-8") as f:
        says = json.load(f)
    target, version = says["target"], says["version"]
    spec, about = specs[target], targets.about(target, specs[target])
    if (says["archive"], name) != (os.path.basename(archive), f"{NAME}-{version}-{target}"):
        problems.append(f"the .json file is about {says['archive']}")
    if archive.endswith(".zip"):
        zipfile.ZipFile(archive).extractall(temporary)
    else:
        with tarfile.open(archive) as t:
            t.extractall(temporary, filter="data")
    folder = f"{temporary}/{name}"
    if os.listdir(temporary) != [name]:
        problems.append(f"the archive has {os.listdir(temporary)} instead of one folder with its name")
        return ""
    files = {os.path.relpath(os.path.join(where, f), folder).replace(os.sep, "/") for where, _, there in os.walk(folder) for f in there}
    if files != set(says["files"]):
        problems.append(f"the .json file and the archive don't have the same files: {sorted(files ^ set(says['files']))}")
    needed = {
        "README.md", "LICENSE-MIT", "LICENSE-APACHE", f"include/{NAME}.h", f"lib/pkgconfig/{NAME}.pc",
        f"lib/cmake/{NAME}/{NAME}-config.cmake", f"lib/cmake/{NAME}/{NAME}-config-version.cmake",
    }
    if missing := needed - files:
        problems.append(f"the archive doesn't have {sorted(missing)}")
        return ""

    with open(f"{folder}/include/{NAME}.h", encoding="utf-8") as f:
        functions = set(re.findall(rf"^{NAME.upper()}_API .*?\b({NAME}_\w+)\(", f.read(), re.M))
    before = "_" if spec["arch"] == "x86" and about["format"] in ("coff", "windows") or about["format"] == "apple" else ""
    functions = {before + f for f in functions}
    if about["format"] == "xcoff":  # A function has two names there: one for its code, and one for what describes it.
        functions |= {"." + f for f in functions}
    if not functions:
        problems.append("the header has no functions")
    allowed = "|".join(names for platforms, names in NEEDS.items() if re.fullmatch(platforms, target))
    allowed = f"{before}({allowed})" if before else allowed
    right = {
        "elf": ("ELF", spec["target-pointer-width"], spec.get("target-endian", "little"),
                ELF.get("sparc v8plus" if "+v8plus" in spec.get("features", "") else spec["arch"])),
        "wasm": ("wasm",), "xcoff": ("XCOFF",), "coff": ("COFF", COFF.get(spec["arch"])), "windows": ("COFF", COFF.get(spec["arch"])),
        "apple": ("Mach-O", *MACH_O.get(target.split("-")[0], ())),
    }[about["format"]]

    objects = list(members(f"{folder}/{says['static']}"))
    if wrong := sorted({object_file(data) for data in objects} - {right}):
        problems.append(f"the static library is for {wrong} instead of {right}")
    if about["format"] in ("apple", "windows") and len(objects) != 1:
        problems.append(f"the static library has {len(objects)} objects instead of one")
    # If one object doesn't have this mark, GNU's linker takes it for old assembler code that needs an executable stack. The linkers
    # of Solaris and illumos don't know it.
    marks = run("llvm-size", "-A", f"{folder}/{says['static']}").stdout.count("\n.note.GNU-stack ")
    if about["format"] == "elf" and marks != len(objects) and says["system"] not in ("illumos", "solaris"):
        problems.append("the static library makes the stack of programs executable: it has no .note.GNU-stack")
    # targets.py says why these are needed.
    if says["system"] == "openbsd" and (mark := {"aarch64": "BTI", "x86_64": "IBT"}.get(spec["arch"])):
        for file in says["static"], says["shared"]:
            if not re.search(rf"feature: .*\b{mark}\b", run("llvm-readobj", "--elf-output-style=GNU", "-n", f"{folder}/{file}").stdout):
                problems.append(f"{file} doesn't say that it has the marks ({mark}) without which OpenBSD stops programs")
    defined, undefined = symbols(f"{folder}/{says['static']}")
    if about["format"] == "windows":
        # Names with @ are constants, of which the linker keeps one of each. ARM64EC has functions with a # in front (the names
        # without it are only links to them), and helpers with a $ for calls from and to programs for x86-64.
        defined, undefined = ({n.removeprefix("#") for n in names if not re.search("[@$]", n)} for names in (defined, undefined))
    check_symbols("the static library", defined, undefined - defined, functions, allowed)
    if about["format"] == "apple":
        check_oldest("the static library", f"{folder}/{says['static']}", target)
    if bool(about["shared"]) != bool(says["shared"]):
        problems.append("the shared library is missing" if about["shared"] else "nobody expects a shared library for this platform")
    elif says["shared"]:
        file = f"{folder}/{says['shared']}"
        if about["format"] == "apple":
            check_dylib(folder, says, version)
        if (size := os.path.getsize(file)) > 2 * says["code"] + 65536:
            problems.append(f"the shared library has {size} bytes, although only {says['code']} of them are code and constants")
        with open(file, "rb") as f:
            if (kind := object_file(f.read(1024))) != right:
                problems.append(f"the shared library is for {kind} instead of {right}")
        if about["format"] == "windows":
            check_dll(file, {f.removeprefix(before) for f in functions}, target, version)
        else:
            names = symbols(file, *(["-D"] if about["format"] == "elf" else []))
            mark = {"_gSharedObjectHaikuABI"} if says["system"] == "haiku" else set()  # package.sh says why.
            check_symbols("the shared library", *names, functions | mark, f"{allowed}|dyld_stub_binder")  # Apple's loader has that one.
            if about["format"] == "elf":
                check_shared(folder, spec, about, version)
    header = check_header(folder, spec) if shutil.which("clang") else None
    return f"{says['code']} bytes of code, {'static and shared' if says['shared'] else 'static'}" + (
        "" if header else ", header not checked because clang doesn't know the platform")


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    os.environ["PATH"] = targets.tools() + os.pathsep + os.environ["PATH"]
    specs, bad = targets.specs(), []
    for archive in sys.argv[1:]:
        problems.clear()
        with tempfile.TemporaryDirectory() as temporary:
            try:
                words = check(archive, temporary, specs)
            except Exception as e:  # A damaged file can lead to any of them, and the other packages have to be looked at, too.
                problems.append(f"{type(e).__name__}: {e}")
        name = os.path.basename(archive)
        if problems:
            bad.append(name)
            print("\n    ".join([f"WRONG {name}", *problems]))
        else:
            print(f"ok    {name}: {words}")
    if bad:
        sys.exit(f"check.py: {len(bad)} of {len(sys.argv) - 1} packages are wrong: {' '.join(bad)}")


if __name__ == "__main__":
    main()
