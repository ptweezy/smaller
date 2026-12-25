#!/usr/bin/env bash
# perf.sh LAB_FILE "CFLAGS" ARGS... - builds an experiment and counts events on Alder Lake's P cores (run it on an Alder Lake machine with Linux)
f=$1 cf=$2; shift 2; H=$(cd "$(dirname "$0")" && pwd); R=~/bench-work/zmash/libraries; Z=$(ls $R/out/obj-{gccn,clangn}/zlib/libz.a 2>/dev/null | head -1); b=$(mktemp)
${CC:-gcc} -O3 -march=native -w $cf -I$R/src/zlib -I$(dirname $Z) $H/$f $Z -o $b || exit 1
taskset -c 2 $b "$@" | tail -${TAIL:-1}
for e in cycles:u,instructions:u,uops_issued.any:u,branch-misses:u,ld_blocks.store_forward:u,ld_blocks_partial.address_alias:u,mem_load_retired.l1_miss:u resource_stalls.scoreboard:u,resource_stalls.sb:u,topdown.backend_bound_slots:u,exe_activity.bound_on_loads:u,exe_activity.1_ports_util:u,exe_activity.2_ports_util:u,exe_activity.3_ports_util:u,exe_activity.4_ports_util:u; do
	perf stat -x, -e $(echo $e | sed 's/\([a-z0-9_.]*\):u/cpu_core\/\1\/u/g') taskset -c 2 $b "$@" 2>&1 >/dev/null | awk -F, '{printf "%-44s %.3g\n", $3, $1}'
done; rm $b
