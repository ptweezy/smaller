"""table.py LOG...: speed and ratio of all levels, in the order of their ratios. * = no other one of another library is as good in both."""
import sys
from collections import defaultdict
runs=defaultdict(lambda:[0,0,0,0]); size=None
for f in sys.argv[1:]:
    for l in open(f,errors='replace'):
        r=l.rstrip('\n').split('\t')
        if l.startswith('size '): print(l.strip())
        if len(r)>13 and r[0]=='front':
            # front - c raw lib level - file size count input output ns
            x=runs[r[8],r[4],int(r[5])]; x[0]+=int(r[10]); x[1]+=int(r[11]); x[2]+=float(r[12]); x[3]+=1
for size in sorted({k[0] for k in runs},key=int):
    t=[(a/b,1000*a/c,n,lib,lev) for (s,lib,lev),(a,b,c,n) in runs.items() if s==size]; t.sort()
    print(f"inputs of {size} bytes" if size!='0' else 'whole files')
    for ratio,speed,n,lib,lev in t:
        others=[(q,v) for q,v,_,l2,_ in t if l2.split('+')[0]!=lib.split('+')[0]]
        best=not any(q>=ratio and v>=speed for q,v in others)
        # how much faster than what a mix of other libraries' levels would be at this ratio: the fastest one with at least this ratio
        faster=max((v for q,v in others if q>=ratio*0.9995),default=0)
        print(f"  {'*' if best else ' '} {ratio:.3f} {speed:7.0f} MB/s  {lib+' -'+str(lev):20s}" + (f" {speed/faster:5.2f} x the fastest other one with this ratio" if faster and lib.startswith('zmash') else ''))
