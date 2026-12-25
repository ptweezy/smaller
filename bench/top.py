#!/usr/bin/env python3
"""top.py RESULTS_DIR...: the fastest entries per size, and the entries no other one beats on both speed and size (whole files)."""
import csv, os, sys, collections
def load(f):
    d = collections.defaultdict(lambda: [0, 0, 0, 0])
    for r in csv.reader(open(f), delimiter='\t'):
        if len(r) < 13 or 'FAILED' in r: continue
        try: raw, comp, ns = float(r[9]), float(r[10]), float(r[11])
        except ValueError: continue
        x = d[(r[3], r[4], r[2])]; x[0] += raw; x[1] += comp; x[2] += ns; x[3] += 1
    n = max((x[3] for x in d.values()), default=0)
    return {k: (x[0] / x[2] * 1000, x[0] / x[1]) for k, x in d.items() if x[3] == n}
for R in sys.argv[1:]:
    print('==', os.path.basename(R.rstrip('/')))
    for s in (64, 256, 1024, 4096, 16384, 65536):
        for m in 'cd':
            f = f'{R}/{m}-{s}.tsv'
            if not os.path.exists(f): continue
            b = sorted(((v, q, k) for k, (v, q) in load(f).items()), reverse=True)
            print(f'{m} {s:6d}', ' | '.join(('%s -%s %.0f (%.2f)' % (k[0], k[1], v, q)) if m == 'c' else '%s %.0f' % (k[0], v) for v, q, k in b[:7]))
    f = f'{R}/c-whole.tsv'
    if os.path.exists(f):
        best, out = 0, []
        for v, q, k in sorted(((v, q, k) for k, (v, q) in load(f).items()), reverse=True):
            if q > best: best = q; out.append('%s -%s %.0f (%.3f)' % (k[0], k[1], v, q))
        print('frontier, whole files:', ' | '.join(out))
