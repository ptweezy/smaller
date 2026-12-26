#!/usr/bin/env python3
"""same.py FOLDER... - whether the compressor makes the same bytes on every platform with the same kind of CPU

tests/portable.c prints lines like "Output of 320 rounds, seed 1, up to 100000 bytes: 1593846 bytes, checksum 2394783641".
test-package.sh keeps them in TARGET.output, beside what tested.sh writes. Every platform that did as many rounds, or more, has
to have the same line. This reads all of these files in the folders, and in the folders in them.

There are three kinds of CPUs, because the library has different match finders for them: x86-64, 64-bit ARM with NEON, and all
others, such as 64-bit ARM without NEON. On x86-64, a CPU without AVX2 makes another output than one with it. The names don't say
which one it was, so there may be two.
"""
import collections, pathlib, re, sys

# What the names of their targets have in them, and those of the jobs in run.py
KINDS = {"64-bit ARM": "aarch64(?!_be)|arm64(?!ec)|^random-mac$", "x86-64": "x86_64|^random-windows$|^avx512$", "other CPUs": ""}


def rounds(what):
    return int(re.search(r"\d+", what)[0])


def is_same(results):
    """Whether these platforms made what they should, from {what came out: platforms}"""
    kinds = {kind: set() for kind in KINDS}
    for result, names in results.items():
        for name in names:
            kinds[next(kind for kind, pattern in KINDS.items() if re.search(pattern, name))].add(result)
    others = kinds["other CPUs"]
    return len(others) <= 1 and len(kinds["64-bit ARM"] - others) <= 1 and len(kinds["x86-64"]) <= 2


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    lines = collections.defaultdict(lambda: collections.defaultdict(set))  # {what was done: {what came out: platforms}}
    for path in sorted(p for folder in sys.argv[1:] for p in pathlib.Path(folder).rglob("*.output")):
        for line in path.read_text(errors="replace").splitlines():
            if m := re.fullmatch(r"(Output of \d+ rounds, seed \d+, up to \d+ bytes(?:, levels up to \d+)?): (\d+ bytes, checksum \d+)", line.strip()):
                lines[m[1]][m[2]].add(path.stem)
    if not lines:
        sys.exit("There is nothing to compare.")
    platforms = {name for results in lines.values() for names in results.values() for name in names}
    # Whoever is different after 20 rounds is also different after 40. Only the first of such lines is worth reading.
    different = {}
    for what in sorted(lines, key=rounds, reverse=True):
        if not is_same(lines[what]):
            different[frozenset(map(frozenset, lines[what].values()))] = what
    for what in sorted(different.values(), key=rounds):
        results = lines[what]
        print(f"{what}, but not the same with the same kind of CPU:")
        for result, names in sorted(results.items(), key=lambda x: -len(x[1])):
            print(f"  {result}: {', '.join(sorted(names))}")
    # As many rounds as most platforms did
    usual = max(lines, key=lambda what: (sum(map(len, lines[what].values())), rounds(what)))
    groups = " and ".join(str(n) for n in sorted(map(len, lines[usual].values()), reverse=True))
    done = "they are different" if different else f"{groups} of them made the same output in {rounds(usual)} rounds of tests/portable.c"
    print(f"Did: compared {len(platforms)} platforms; {done}")
    sys.exit(bool(different))


main()
