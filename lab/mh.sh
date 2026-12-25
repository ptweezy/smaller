#!/bin/bash
# mh.sh LIBDEFLATE_SRC OUT TAG [extra CFLAGS]: libdeflate with the multi-length index in place of its binary trees, as a library for the benchmark
set -e; S=$1; O=$2; T=$3; shift 3; H=$(cd "$(dirname "$0")" && pwd); W=$O/$T; rm -rf "$W"; mkdir -p "$W"; cp -r "$S"/{lib,common_defs.h,libdeflate.h} "$W"/; cp "$H/mh_matchfinder.h" "$W/lib/"
sed -i 's/#  include "bt_matchfinder.h"/#  include "mh_matchfinder.h"/' "$W/lib/deflate_compress.c"
${CC:-gcc} -O3 -march=native -fPIC -shared -w "$@" -DRNAME="\"$T\"" -I"$W" -I"$H/../bench" "$H/../bench/adapters/ad_libdeflate.c" "$W"/lib/*.c "$W"/lib/*/*.c -o "$O/$T.so" -Wl,-Bsymbolic -fvisibility=hidden
