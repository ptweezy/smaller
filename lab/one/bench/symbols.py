#!/usr/bin/env python3
"""symbols.py LIBRARY.so [OLD_LIBRARY.so] - where the bytes of the library are, and what has grown.

Counts code and read-only data by module and lists the largest functions, for a build of `cargo build --release -p
zmash-capi` on Linux, beside an older one if there is one. Both count like size.sh, which has the limit. A function
that the compiler has put into another one counts there.
"""
import re, subprocess, sys
from collections import Counter

import sizes

COUNTED = ".text", ".rodata", ".data.rel.ro"  # the sections that size.sh adds up
REST = "padding, C runtime"


def module(name):
    """The module that a demangled symbol belongs to: inflate::tables for <zmash::inflate::tables::Tables>::build"""
    path = re.search(r"\bzmash((?:::\w+)+)", name)
    if path:
        words = path[1].removesuffix("::inner").split("::")[1:]  # simd_fn! calls every function that
        types = [i for i, w in enumerate(words) if w[0].isupper()]
        return "::".join(words[: types[0] if types else -1]) or "lib"
    return "C interface" if name.startswith("zmash_") else "Rust's core library" if re.search(r"\b(core|alloc|std)::", name) else REST


def read(path):
    """({module: bytes}, {symbol: bytes})"""
    out = subprocess.run(["nm", "-C", "-f", "sysv", "-t", "d", path], stdout=subprocess.PIPE, text=True, check=True).stdout
    symbols, seen = Counter(), set()
    for line in out.splitlines():
        name, at, _, _, size, _, section = map(str.strip, line.rsplit("|", 6)) if line.count("|") >= 6 else [""] * 7
        if section in COUNTED and size and at not in seen:  # the same function can have several names
            seen.add(at)
            symbols[re.sub(r"::<.*>$|\[[0-9a-f]+\]", "", name)] += int(size)
    modules = Counter()
    for name, size in symbols.items():
        modules[module(name)] += size
    sections = sizes.sections(path)
    whole = sum(sections[s][0] for s in COUNTED if s in sections)
    modules[REST] += whole - sum(modules.values())
    modules["all"] = whole
    return modules, symbols


def table(title, new, old, rows):
    """old is None if there is nothing to compare with"""
    lines = [[title, "bytes", "before", "change"], ["---", "---:", "---:", "---:"]]
    for r in rows:
        grown = new[r] - old[r] if old else 0
        lines.append([r, f"{new[r]:,}", f"{old[r]:,}" if old else "", f"{grown:+,}" if grown else ""])
    print("\n".join("| " + " | ".join(line if old else line[:2]) + " |" for line in lines) + "\n")


def main():
    if not 2 <= len(sys.argv) <= 3:
        sys.exit(__doc__)
    builds = [read(path) for path in sys.argv[1:]]
    for title, kind, most in (("Module", 0, None), ("Function or table", 1, 15)):
        new, old = builds[0][kind], builds[1][kind] if builds[1:] else None
        if old:  # what has changed the most, and then the largest
            order = sorted({*new, *old}, key=lambda x: (x != "all", -abs(new[x] - old[x]), -new[x], x))
        else:
            order = sorted(new, key=lambda x: (-new[x], x))
        table(title, new, old, order[:most])


if __name__ == "__main__":
    main()
