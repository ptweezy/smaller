#!/bin/bash
# ap.sh LIBDEFLATE_SRC OUT TAG [CFLAGS]: libdeflate with ap.h in place of its near-optimal compressor (levels 10-12), as a library for the benchmark
set -e; S=$1; O=$2; T=$3; shift 3; H=$(cd "$(dirname "$0")" && pwd); W=$O/$T; rm -rf "$W"; mkdir -p "$W"; cp -r "$S"/{lib,common_defs.h,libdeflate.h} "$W"/; cp "$H"/ap*.h "$W/lib/"
python3 -I - "$W/lib/deflate_compress.c" <<'P'
import sys,re
f=sys.argv[1]; s=open(f).read(); m=re.search(r'\n/\*(?:(?!\*/).)*?\*/\nstatic void\ndeflate_compress_near_optimal\(', s, re.S) or re.search(r'\nstatic void\ndeflate_compress_near_optimal\(', s)
i=s.rfind('\n}\n',0,s.index('deflate_init_near_optimal_compressor('))+3
s='#include <stdio.h>\n#include <stdlib.h>\n'+s[:i]+'#include "ap.h"\n'+s[i:]
s=s.replace('c->impl = deflate_compress_near_optimal;','c->impl = deflate_compress_ap;'); open(f,'w').write(s)
P
${CC:-gcc} -O3 -march=native -fPIC -shared -w "$@" -DRNAME="\"$T\"" -I"$W" -I"$H/../bench" "$H/../bench/adapters/ad_libdeflate.c" "$W"/lib/*.c "$W"/lib/*/*.c -o "$O/$T.so" -Wl,-Bsymbolic -fvisibility=hidden
