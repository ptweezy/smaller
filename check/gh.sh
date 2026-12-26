#!/usr/bin/env bash
# gh.sh "VARIANTS" JOB... - for GitHub's machines: speeds of instructions, builds, and times beside the other libraries
set -u
v=$1; shift
K=~/kit O=~/bench-data/libraries/out; mkdir -p $K
grep -m1 "CPU part" /proc/cpuinfo; lscpu | grep -E 'Model name|^CPU\(s\)|L1d|L2|L3' | cat
cc -O2 -march=armv8.2-a+crypto+crc+sha3 check/units.c -o $K/units && taskset -c 2 $K/units
bench/setup.sh ~/bench-data rust >$K/rust.log 2>&1 || { echo "Rust's libraries: not all built"; tail -3 $K/rust.log; }
L=; for f in gcc/libdeflate clang/libdeflate gcc/isal gcc/zlib-ng clang/zlib-ng gcc/crc32fast; do [ -e $O/$f.so ] && L="$L $O/$f.so"; done
date -u +%H:%M:%S
check/run.sh $K 60 "$v" "$L" "$@"
date -u +%H:%M:%S
echo "=== matrix"; python3 check/matrix.py $K/r.tsv | xz -9e | base64 -w 160; echo "=== end of matrix"
