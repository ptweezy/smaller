#!/bin/bash
# prof.sh OUT_DIR FILE...: counters and hot functions per library and level (needs perf; run under bench-lock)
O=$1; shift; B=~/bench-work/zmash/libraries/out/bench; D=~/bench-work/zmash/libraries/out/gccn; mkdir -p $O
E=cpu_core/cycles/u,cpu_core/instructions/u,cpu_core/branch-misses/u,cpu_core/mem_load_retired.l1_miss/u,cpu_core/mem_load_retired.l2_miss/u,cpu_core/branches/u
one() { # name so mode level rounds
	taskset -c 2 perf record -q -o $O/$1.data -e cpu_core/cycles/u -c 2000003 $B -m $3 -f raw -r $5 -B 262144 -T 30 -L $2=$4 $6 -R $D/$2.so -- "${F[@]}" >/dev/null 2>&1
	taskset -c 2 perf stat -x, -o $O/$1.stat -e $E $B -m $3 -f raw -r $5 -B 262144 -T 30 -L $2=$4 $6 -R $D/$2.so -- "${F[@]}" > $O/$1.tsv 2>/dev/null
}
F=("$@")
one ld1 libdeflate c 1 200; one ld6 libdeflate c 6 100; one ld9 libdeflate c 9 40; one ld10 libdeflate c 10 20; one ld12 libdeflate c 12 12
one isal1 isal c 1 300; one isal3 isal c 3 200; one zng1 zlib-ng c 1 200; one zng6 zlib-ng c 6 80; one z6 zlib c 6 40; one ld501 libdeflate501 c 1 300
one dld libdeflate d 1 400 "-S $D/zlib.so:6"; one disal isal d 1 400 "-S $D/zlib.so:6"; one dzng zlib-ng d 1 400 "-S $D/zlib.so:6"
