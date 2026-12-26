#!/usr/bin/env bash
# gh3.sh "VARIANTS" JOB... - for GitHub's ARM machines: speeds of instructions and of shapes of the long loop, and variants beside the other libraries
set -u
v=$1; shift; K=~/kit O=~/bench-data/libraries/out; mkdir -p $K
p=$(grep -m1 "CPU part" /proc/cpuinfo | grep -oE "0x[0-9a-f]+"); echo "CPU part $p"
# ONLY: go on with this CPU only, because one gets either of two by chance
[ -z "${ONLY:-}" ] || [ "$p" = "$ONLY" ] || { echo "another CPU"; exit 0; }
cc -O2 -march=armv8.2-a+crypto+crc+sha3 check/units.c -o $K/units && taskset -c 2 $K/units
python3 check/loops.py > $K/loops.c; cc -O2 -march=armv8.2-a+crypto+crc+sha3 $K/loops.c -o $K/loops && taskset -c 2 $K/loops
bench/setup.sh ~/bench-data rust >$K/rust.log 2>&1 || { echo "Rust's libraries: not all built"; tail -3 $K/rust.log; }
L=; for f in gcc/libdeflate clang/libdeflate gcc/isal gcc/zlib-ng clang/zlib-ng gcc/crc32fast; do [ -e $O/$f.so ] && L="$L $O/$f.so"; done
date -u +%H:%M:%S
check/run.sh $K ${N:-60} "$v" "$L" "$@"
date -u +%H:%M:%S
echo "=== matrix"; python3 check/matrix.py $K/r.tsv | xz -9e | base64 -w 160; echo "=== end of matrix"
