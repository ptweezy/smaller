#!/usr/bin/env bash
# rb.sh LEVEL FILES... - builds and runs lab/rb.c with a copy of the library that calls its capture function.
# ONLY=n runs only loop n, ROUNDS=n more or fewer rounds, and PERF="perf stat -e ..." counts events.
H=$(cd "$(dirname "$0")" && pwd); d=$(mktemp -d); PIN=; command -v taskset >/dev/null && PIN="taskset -c 2"
mkdir $d/lab; cp -r $H/../src $H/../include $d; cp $H/{rb.c,rb_loops.h,cyc.h,prof.h} $d/lab
sed -i.bak -e 's/w\.replay = .*;/w.replay = rb_capture;/' $d/src/inflate_lanes.h; { echo 'u8 *rb_capture(REPLAY_ARGS);'; cat $d/src/inflate_lanes.h; } >$d/x; mv $d/x $d/src/inflate_lanes.h
${CC:-clang} -std=gnu11 -O3 ${CFLAGS--march=native} -w $ZLIB_CFLAGS $d/lab/rb.c $d/src/{cpu,checksum,inflate_tables}.c ${ZLIB_LIBS:--lz} -o $d/rb && ~/bin/bench-lock run "$HOSTNAME/zmash: replay experiment, <1 min" $PIN $PERF $d/rb "$@"; r=$?; rm -rf $d; exit $r
