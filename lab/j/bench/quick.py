#!/usr/bin/env python3
"""quick.py [-s] FILE.tsv... - prints what bench has measured as a table: MB/s for each file and library.

A star marks the fastest one. The last line says how many times as fast the first library is as each of the others.
-s: a line for each FILE.tsv (and each level) instead, with everything in it added up. The first library is the new version,
and the second one the old version. The other columns say how many times as fast the new version is as the others: always
as their fastest level whose output isn't larger.
"""
import collections, csv, os, sys

import results, run

SUMS = {"0": "crc32", "1": "adler32"}


def rows(path):
    """(library, level or checksum, file, size, bytes, compressed bytes, ns)"""
    with open(path, newline="") as f:
        for r in csv.reader(f, delimiter="\t"):
            if len(r) > 12 and r[11].replace(".", "").isdigit():
                what = r[4] if r[1][0] == "c" else SUMS[r[4]] if r[1] == "k" else ""
                yield r[3], what, f"{r[6]} {r[7]}".removesuffix(" 0"), int(r[9]), int(r[10]), float(r[11])


def add(cells):
    return [sum(c[i] for c in cells) for i in range(3)]


def by_file(paths):
    t = collections.defaultdict(lambda: collections.defaultdict(list))  # {file: {library: [(bytes, compressed, ns)]}}
    for path in paths:
        for lib, what, file, *numbers in rows(path):
            sums = what in SUMS.values()
            t[f"{file} {what}" if sums else file][f"{lib}-{what}" if what and not sums else lib].append(numbers)
    names = list(dict.fromkeys(n for row in t.values() for n in row))
    everywhere = {n: [c for row in t.values() for c in row[n]] for n in names if all(n in row for row in t.values())}
    speed = lambda cells: 1000 * add(cells)[0] / max(add(cells)[2], 1)
    left, wide = max(map(len, [*t, "ALL"])) + 1, max(9, *(len(n) + 1 for n in names))
    print(" " * left + "".join(f"{n:>{wide}}" for n in names))
    for file, row in [*t.items(), ("ALL", everywhere)]:
        speeds = {n: speed(row[n]) for n in names if row.get(n)}
        best = max(speeds.values(), default=0)
        print(f"{file:{left}}" + "".join(f"{f'{speeds[n]:.0f}' + ' *'[speeds[n] == best]:>{wide}}" if n in speeds else " " * wide for n in names))
    if names[0] in everywhere:
        print(f"{'':{left}}" + "".join(f"{f'{speed(everywhere[names[0]]) / speed(everywhere[n]):.2f}x ':>{wide}}" if n in everywhere else " " * wide for n in names))


def one_line_each(paths):
    lines = []
    for path in paths:
        d = run.read(path)
        new, old = list(dict.fromkeys(lib for lib, _ in d))[:2]
        with open(path) as f:
            sums = f.readline().split("\t")[1] == "k"  # their "level" says which checksum it is
        for level in [level for lib, level in d if lib == new]:
            theirs = {k: v for k, v in d.items() if k[0] != old and (k[1] == level or not sums)}
            row = results.Row(theirs, new, list(d[new, level]), level)
            before = results.Row(d, old, list(d[new, level]), level) if (old, level) in d else None
            speed = lambda r: [f"{r.speed:.0f}", f"{r.ratio:.3f}" if level and not sums else ""] if r else ["-", ""]
            what = list(SUMS.values())[level] if sums else f"-{level}" if level else ""
            against = [row.cell(who, level and not sums) for who in [*results.MAIN, results.BEST]]
            name = os.path.basename(path).removesuffix(".tsv")
            lines.append([f"{name} {what}", *speed(row), *speed(before), results.verdict(row.speed / before.speed) if before else "-", *against])
    lines.insert(0, ["", new, "ratio", old, "ratio", f"beside {old}", *results.MAIN.values(), results.BEST])
    lines = [[cell.replace("*", "") for cell in line] for line in lines]
    wide = [max(len(line[i]) for line in lines) for i in range(len(lines[0]))]
    for line in lines:
        print(line[0].ljust(wide[0]), *(x.rjust(w) for x, w in zip(line[1:], wide[1:])), sep="  ")


if len(sys.argv) < 2:
    sys.exit(__doc__)
if sys.argv[1] == "-s":
    one_line_each(sys.argv[2:])
else:
    by_file(sys.argv[1:])
