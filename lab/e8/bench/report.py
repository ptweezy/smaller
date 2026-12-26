#!/usr/bin/env python3
"""Summaries of bench TSV files.  report.py [-m] FILE... : total-time speed (MB/s) and ratio
per library and level, one column per block size. -m uses medians instead of best times."""
import sys, collections
def rows(files):
    for f in files:
        for l in open(f):
            c = l.rstrip('\n').split('\t')
            if len(c) < 13: continue
            yield dict(host=c[0], mode=c[1], fmt=c[2], library=c[3], level=int(c[4]), src=c[5], file=c[6], size=int(c[7]), n=int(c[8]), raw=int(c[9]), comp=int(c[10]), best=c[11], med=c[12])
def main():
    a = sys.argv[1:]; key = 'best'
    if a and a[0] == '-m': key = 'med'; a = a[1:]
    T = collections.defaultdict(lambda: [0, 0, 0.0, 0]); sizes = set(); bad = set()
    for r in rows(a):
        k = (r['mode'], r['src'] + (f":{r['level']}" if r['mode'][0] == 'd' else ''), r['library'], r['level'] if r['mode'][0] != 'd' else 0); sizes.add(r['size'])
        if r['best'] in ('FAILED', 'SLOW'): bad.add((k, r['size'])); continue
        t = T[(k, r['size'])]; t[0] += r['raw']; t[1] += r['comp']; t[2] += float(r[key]); t[3] += 1
    sz = sorted(sizes, key=lambda s: s or 1 << 60); most = max((t[3] for t in T.values()), default=0)
    ks = sorted({k for k, _ in T} | {k for k, _ in bad}, key=lambda k: (k[0], k[1], k[2], k[3])); last = None
    for k in ks:
        if (k[0], k[1]) != last: last = (k[0], k[1]); print(f"\n== {k[0]} {k[1]}\n{'':28}" + ''.join(f"{('whole' if not s else s):>16}" for s in sz))
        line = f"{k[2]+(' -'+str(k[3]) if k[0][0]=='c' else ''):28}"
        for s in sz:
            t = T.get((k, s))
            if not t or t[3] < most: line += f"{'-' if not (k,s) in bad else 'failed':>16}"
            else: line += f"{t[0]/t[2]*1000:9.1f}" + (f" {t[0]/t[1]:6.3f}" if k[0][0] == 'c' else ' ' * 7)
        print(line)
if __name__ == '__main__': main()
