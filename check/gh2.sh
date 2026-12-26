#!/usr/bin/env bash
# gh2.sh - for GitHub's machines: the tests of the checksums, then times beside the other libraries, with more variants on the CPU that comes rarely
set -u
K=~/kit O=~/bench-data/libraries/out; mkdir -p $K
grep -m1 "CPU part" /proc/cpuinfo; grep -m1 Features /proc/cpuinfo
t() { cargo test -q --lib checksum "$@" 2>&1 | grep -E "test result|FAILED|panicked|^error" | head -5; }
t; t --release; RUSTFLAGS="-Ctarget-cpu=native" CARGO_TARGET_DIR=target/native t --release
bench/setup.sh ~/bench-data rust >$K/rust.log 2>&1 || { echo "Rust's libraries: not all built"; tail -3 $K/rust.log; }
L=; for f in gcc/libdeflate clang/libdeflate gcc/isal gcc/zlib-ng clang/zlib-ng gcc/crc32fast; do [ -e $O/$f.so ] && L="$L $O/$f.so"; done
if grep -q "CPU part.*0xd49" /proc/cpuinfo; then v="now0 now fmov" n=60; else v="now0 now fmov m97 m161 r48 h2" n=60; fi
date -u +%H:%M:%S
check/run.sh $K $n "$v" "$L" short chain mixed mid long ashort achain amixed amid along
date -u +%H:%M:%S
echo "=== matrix"; python3 check/matrix.py $K/r.tsv | xz -9e | base64 -w 160; echo "=== end of matrix"
