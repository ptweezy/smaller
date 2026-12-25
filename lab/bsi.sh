#!/bin/bash
# bsi.sh LIBDEFLATE_SRC OUT TAG [CFLAGS]: libdeflate with bsi.h in place of its hash chains and binary trees, as a library for the benchmark.
# -DDEPTH_MUL=n multiplies every level's search depth.
set -e; S=$1; O=$2; T=$3; shift 3; H=$(cd "$(dirname "$0")" && pwd); W=$O/$T; rm -rf "$W"; mkdir -p "$W"; cp -r "$S"/{lib,common_defs.h,libdeflate.h} "$W"/; cp "$H"/bsi*.h "$W/lib/"
sed -i 's/include "bt_matchfinder.h"/include "bsi_bt.h"/; s/include "hc_matchfinder.h"/include "bsi_hc.h"/; s/^\t(\*c->impl)(c, in, in_nbytes, &os);/\tbsi_in = in; bsi_end = bsi_in + in_nbytes;\n&/; s/\(c->max_search_depth = [0-9]*\);/\1 * DEPTH_MUL;/' "$W/lib/deflate_compress.c"
${CC:-gcc} -O3 -march=native -fPIC -shared -w -DDEPTH_MUL=${DM:-1} "$@" -DRNAME="\"$T\"" -I"$W" -I"$H/../bench" "$H/../bench/adapters/ad_libdeflate.c" "$W"/lib/*.c "$W"/lib/*/*.c -o "$O/$T.so" -Wl,-Bsymbolic -fvisibility=hidden
