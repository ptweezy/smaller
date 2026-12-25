#!/usr/bin/env bash
# lane.sh LEVEL FILES... - builds and runs lab/lane.c (x86 only)
H=$(cd "$(dirname "$0")" && pwd); b=$(mktemp)
${CC:-clang} -std=gnu11 -O2 -march=native -w $ZLIB_CFLAGS $H/lane.c $H/../src/{cpu,checksum,inflate_tables}.c ${ZLIB_LIBS:--lz} -o $b && ~/bin/bench-lock run "$HOSTNAME/zmash: lane loop experiment, <1 min" taskset -c 2 $b "$@"; r=$?; rm -f $b; exit $r
