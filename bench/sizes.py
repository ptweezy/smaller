#!/usr/bin/env python3
"""sizes.py SRC OUT [LIBRARY...] - what each library adds to a program, in bytes.

Builds the libraries in SRC and this checkout with build_libraries.sh, never for a certain CPU: with each project's own
settings for a release, and with -O2, -O3 and -Os for all. On Linux, gcc and clang both make the first of these builds, and
the smaller number counts. Prints a line for each, with tabs between:
  settings library whole compresses decompresses both file

"whole" is the code and the read-only data in the complete shared library, counted like size.sh does it, and "file" is that
library's file without its symbols, as strip leaves it. The other numbers are how much a small C program grows (static and
without unused functions on Linux) that only compresses, only decompresses, or does both: everything that is loaded from its
file, compared with the same program without the library. A dash means that the library doesn't have this part. Every program
has to work before its size counts. Static programs need a static C library, which is a package of its own on some systems,
such as glibc-static on Fedora.

Then the same for Rust ("rust" as the settings): a program with one of the Rust libraries (sizes-rs), as `cargo build
--release` makes it if nobody changes its settings. And the shared libraries that this Linux system has installed: the
settings are "package" and the system's name, and the library's name has the package's version behind it.
"""
import glob, os, re, shutil, subprocess, sys, tempfile, zlib

LIBRARIES = "zmash libdeflate zlib zlibng isal cloudflare chromium zlibrs miniz slz wuffs zopfli 7z"
CRATES = "zmash miniz_oxide zlib-rs fdeflate zune-inflate"
HERE = os.path.dirname(os.path.abspath(__file__))
MAC = os.uname().sysname == "Darwin"
# What counts for "whole": the code and the data that nobody writes to, without tables for the loader and for debuggers
WHOLE = {".text", ".rodata", ".data.rel.ro", "__TEXT,__text", "__TEXT,__const", "__TEXT,__cstring", "__DATA_CONST,__const"}
PACKAGES = {"libdeflate": ("libdeflate.so.0", "libdeflate0"), "zlib": ("libz.so.1", "zlib1g")}  # their files, and what Debian calls them


def sections(path):
    """{name: size} of what is loaded from the file"""
    out = {}
    if MAC:
        text = subprocess.run(["size", "-m", path], stdout=subprocess.PIPE, text=True, check=True).stdout
        segment = ""
        for line in text.splitlines():
            if m := re.match(r"Segment (\w+)", line):
                segment = m[1]
            elif (m := re.match(r"\s+Section (?:\((\w+), )?(\w+)\)?: (\d+)", line)) and m[2] not in ("__bss", "__common"):
                out[f"{segment},{m[2]}"] = int(m[3])
    else:
        text = subprocess.run(["readelf", "-SW", path], stdout=subprocess.PIPE, text=True, check=True).stdout
        for m in re.finditer(r"\] (\S+)\s+(\S+)\s+\w+ \w+ (\w+) \w+ +(\w*) ", text):
            if "A" in m[4] and m[2] != "NOBITS":
                out[m[1]] = int(m[3], 16)
    return out


def loaded(path):
    return sum(sections(path).values())


def whole(path):
    return sum(size for name, size in sections(path).items() if name in WHOLE)


def stripped(path):
    """The size of a library's file without its symbols. On a Mac, those that programs need stay"""
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["strip", *["-x"] * MAC, "-o", f"{folder}/library", path], check=True, stderr=subprocess.DEVNULL)
        return os.path.getsize(f"{folder}/library")


def works(path, how, arg, data, right):
    r = subprocess.run([path, how, str(arg)], input=data, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    try:
        return r.returncode == 0 and right(r.stdout)
    except zlib.error:
        return False


def grown(path, data, window_bits):
    """How much larger the programs PATH.1 to PATH.3 are than PATH.0: they compress, decompress, or do both. 0 if it doesn't
    work. window_bits: how zlib calls the format"""
    packer = zlib.compressobj(6, zlib.DEFLATED, window_bits)
    stream = packer.compress(data) + packer.flush()
    can = [
        works(f"{path}.1", "c", 1, data, lambda b: b and zlib.decompress(b, window_bits) == data),
        works(f"{path}.2", "d", len(data), stream, lambda b: b == data),
    ]
    return [loaded(f"{path}.{k}") - loaded(f"{path}.0") if ok else 0 for k, ok in enumerate([*can, all(can)], 1)]


def show(settings, name, *numbers):
    print(settings, name, *(n or "-" for n in numbers), sep="\t", flush=True)


def rust_programs(source, out, crates, data):
    project = f"{out}/rust"
    os.makedirs(f"{project}/src", exist_ok=True)
    for old, new in ("Cargo.toml.in", "Cargo.toml"), ("src/main.rs", "src/main.rs"):
        with open(f"{HERE}/sizes-rs/{old}") as f:
            text = f.read().replace("@SRC@", os.path.abspath(source)).replace("@ROOT@", os.path.dirname(HERE))
        # Cargo wants to see all libraries, also those that aren't used. So the ones that aren't there have to go.
        text = re.sub(r'.* path = "(.*?)".*\n', lambda m: m[0] if os.path.isdir(m[1]) else "", text)
        with open(f"{project}/{new}", "w") as f:
            f.write(text)
    # The Rust libraries of build_libraries.sh have loaded what these need. Nothing else gets loaded from the network here.
    build = ["cargo", "build", "-q", "--release", "--offline", "--target-dir", f"{project}/target", "--features"]
    # With RUSTFLAGS, Cargo ignores the compiler settings of this checkout (.cargo), which other people's programs don't get either.
    usual = {**os.environ, "RUSTFLAGS": ""}
    for name in crates:
        for k, features in enumerate(["", f"{name},c", f"{name},d", f"{name},c,d"]):
            done = subprocess.run([*build, features], cwd=project, env=usual, stderr=subprocess.PIPE, text=True)
            if done.returncode:  # otherwise there are only warnings about other people's code
                print(f"FAIL rust {name}\n{done.stderr}", file=sys.stderr)
                break
            shutil.copy(f"{project}/target/release/size", f"{project}/{name}.{k}")
        else:
            show("rust", name, 0, *grown(f"{project}/{name}", data, 15))


def packages():
    """The libraries that come with this system"""
    try:
        with open("/etc/os-release") as f:
            system = re.search(r'^PRETTY_NAME="?(.*?)"?$', f.read(), re.M)[1]
    except (OSError, TypeError):
        return  # only Linux has this
    for name, (file, package) in PACKAGES.items():
        if paths := glob.glob(f"/usr/lib*/{file}") + glob.glob(f"/usr/lib/*-linux-gnu/{file}"):
            try:
                asked = subprocess.run(["dpkg-query", "-W", "-f", "${Version}", package], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
                version = re.search(r"(?:.*really)?(\d[\d.]*\d)", asked.stdout.split(":")[-1])
            except OSError:
                version = None
            path = os.path.realpath(paths[0])
            show(f"package {system}", f"{name} {version[1]}" if version else name, whole(path), 0, 0, 0, stripped(path))


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    source, out, names = sys.argv[1], os.path.abspath(sys.argv[2]), sys.argv[3:]
    crates = [n for n in CRATES.split() if n in names or not names]
    libraries = [n for n in names if n in LIBRARIES.split() or n not in crates] if names else LIBRARIES.split()
    with open(os.path.abspath(__file__), "rb") as f:
        data = f.read() * 5
    for settings in ("O2", "O3", "Os", "own") if libraries else ():
        sizes = {}  # {library: [its numbers with one compiler, and with the other one]}
        for compiler in ["clang"] if MAC else ["gcc", "clang"] if settings == "own" else ["gcc"]:
            tag = f"{compiler}-{settings}"
            shutil.rmtree(f"{out}/{tag}", ignore_errors=True)  # what is left of another run would count as built now
            subprocess.run(["bash", f"{HERE}/build_libraries.sh", source, out, tag, *libraries], check=True, stdout=sys.stderr)
            for path in sorted(p[:-2] for p in (f"{out}/{tag}/{f}" for f in os.listdir(f"{out}/{tag}")) if p.endswith(".3")):
                library = f"{path}.{'dylib' if MAC else 'so'}"
                all_of_it = (whole(library), stripped(library)) if os.path.exists(library) else (0, 0)
                sizes.setdefault(os.path.basename(path), []).append([all_of_it[0], *grown(path, data, -15), all_of_it[1]])
        for name, numbers in sorted(sizes.items()):
            if name != "zlib-small":  # the same library with other parameters
                show(settings, name, *(min(filter(None, column), default=0) for column in zip(*numbers)))
    rust_programs(source, out, crates, data)
    packages()


if __name__ == "__main__":
    main()
