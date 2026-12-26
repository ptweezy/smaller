"""matrix.py RESULT.tsv - the same numbers with one line per length: SUM MODE LEN and a column per library"""
import sys
rows = [l.rstrip("\n").split("\t") for l in open(sys.argv[1])]
names = list(dict.fromkeys(r[3] for r in rows))
print("sum mode len", *names)
t = {}
for s, m, n, lib, best, median in rows:
    t.setdefault((s, m, n), {})[lib] = best if m in ("same", "chain") else median
for k, v in t.items():
    print(*k, *(v.get(n, "-") for n in names))
