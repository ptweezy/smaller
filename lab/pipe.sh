#!/bin/bash
# pipe.sh LIBDEFLATE501_SRC OUT TAG [CFLAGS]: PR #501's libdeflate with pipe.h as its level 1, as a library for the benchmark
set -e; S=$1; O=$2; T=$3; shift 3; H=$(cd "$(dirname "$0")" && pwd); W=$O/$T; rm -rf "$W"; mkdir -p "$W"; cp -r "$S"/{lib,common_defs.h,libdeflate.h} "$W"/; cp "$H"/pipe.h "$W/lib/"; B=$H/../bench; [ -e $B ] || B=$H/../repo/bench
python3 -I - "$W/lib/deflate_compress.c" <<'P'
import sys
f=sys.argv[1]; s=open(f).read(); i=s.index('\n}\n', s.index('\ndeflate_compress_fastest('))+3
s=s[:i]+'#include <stdio.h>\n#include <stdlib.h>\n#include <time.h>\n#include "pipe.h"\n'+s[i:]; s=s.replace('c->impl = deflate_compress_fastest;','c->impl = deflate_compress_pipe;'); open(f,'w').write(s)
P
EXT=so; F=-march=native; [ $(uname) = Darwin ] && { EXT=dylib; F=-mcpu=native; } || F="$F -Wl,-Bsymbolic"
${CC:-gcc} -O3 $F -fPIC -shared -w -Wno-incompatible-pointer-types "$@" -DRNAME="\"$T\"" -I"$W" -I"$B" "$B/adapters/ad_libdeflate.c" "$W"/lib/*.c "$W"/lib/*/*.c -o "$O/$T.$EXT" -fvisibility=hidden
