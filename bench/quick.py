#!/usr/bin/env python3
"""Prints one benchmark run as a table: MB/s per file and library. quick.py FILE.tsv ..."""
import sys, collections
t = collections.defaultdict(dict); names = []; files = []
total = collections.defaultdict(lambda: [0, 0.0])
for path in sys.argv[1:]:
    for line in open(path):
        c = line.rstrip("\n").split("\t")
        if len(c) < 13 or not c[11].replace(".", "").isdigit():
            continue
        name = c[3] + (f"-{c[4]}" if c[1] in ("c", "cs") else "")
        f = c[6].split("/")[-1] + (f" {c[7]}" if c[7] != "0" else "")
        n, ns = int(c[9]), float(c[11])
        if name not in names: names.append(name)
        if f not in files: files.append(f)
        old = t[f].get(name, (0, 0.0))
        t[f][name] = (old[0] + n, old[1] + ns)
        total[name][0] += n; total[name][1] += ns
w = max(9, max(map(len, names)) + 1)
print(" " * 12 + "".join(f"{n:>{w}}" for n in names))
for f in files + ["ALL"]:
    row = total if f == "ALL" else t[f]
    best = max(row[n][0] / row[n][1] for n in names if n in row and row[n][1])
    print(f"{f:12}" + "".join(f"{row[n][0] / row[n][1] * 1e3:>{w-1}.0f}{'*' if row[n][0] / row[n][1] == best else ' '}" if n in row and row[n][1] else " " * w for n in names))
