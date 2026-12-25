#!/usr/bin/env bash
# compare.sh OLD [LEVELS] - times this checkout ("new") beside another version of it ("old") and a few other libraries, in
# the most important tests. It prints a table for each and a short one for all, and takes about three minutes.
#   OLD     a commit, or a folder with another checkout
#   LEVELS  for compression, such as 1,6,9. Without them, only decompression and the checksums are timed.
# The other libraries and the test data come from setup.sh, in $BENCH_DATA (~/bench-data by default). Only compare numbers
# from the same run with each other.
set -eu
[ $# -ge 1 ] || { sed -n '2,7s/^# \{0,1\}//p' "$0"; exit 2; }
from=$1 levels=${2:-}; [ -d "$from" ] && from=$(cd "$from" && pwd)
cd "$(dirname "$0")/.."
data=${BENCH_DATA:-~/bench-data}; export OUT=$data/libraries/out
if [ "$(uname)" = Darwin ]; then G=clang; else G=gcc; fi
to=$PWD/target/compare; rm -rf "$to"; mkdir -p "$to"
if [ -d "$from" ]; then versions="new old@$from"
else # it can't be in a folder of this checkout, or Cargo builds it with the settings of this one, too
	old=$(mktemp -d); trap 'rm -rf "$old"' EXIT
	git archive "$(git rev-parse --verify "$from^{commit}")" | tar -x -C "$old"; versions="new old@$old"
fi
BUILD_ONLY=1 bench/time.sh "$versions" ""

t() { # NAME WHAT BENCH_ARGS...
	local name=$1; printf '\n== %s: %s\n' "$1" "$2"; shift 2
	SHOW=$to/$name.tsv BUILT=1 bench/time.sh "$versions" "$libraries" "$@"
}
libraries="$G/libdeflate $G/isal $G/zlib $G/libdeflate488 $G/zlib-ng" made="$G/zlib:6,$G/libdeflate:12"
t files 'decompression, files of 1 MB' -m d -r 50 -T 25 -S $made -- "$data"/corpus/s1/*
t kinds 'decompression, other kinds of data' -m d -r 50 -T 20 -S $G/zlib:6 -- "$data"/corpus/[gn]1/*
for s in 64 1024 16384; do
	t $s "decompression, pieces of $s bytes" -m d -r 50 -T 15 -s $s -B 262144 -S $made -- "$data"/corpus/s1/*
done
t sums 'checksums' -m k -r 100 -T 5 -s 16,256,4096,0 -B 262144 -- "$data"/corpus/s1/mozilla
libraries="$libraries $G/libslz"
t new 'decompression, a new decompressor for each piece' -m d -n -r 50 -T 15 -s 64,1024,65536 -B 524288 -S $G/zlib:6 -- "$data"/corpus/s1/*
if [ -n "$levels" ]; then
	libraries="$G/libdeflate $G/isal $G/zlib $G/libdeflate501 $G/zlib-ng"
	L=(); for lib in new old libdeflate zlib zlib-ng; do L+=(-L "$lib=$levels"); done; L+=(-L libdeflate+501=1 -L isa-l=1,2,3)
	t c-files 'compression, files of 1 MB' -m c -r 25 -T 45 "${L[@]}" -- "$data"/corpus/s1/*
	t c-1024 'compression, pieces of 1 KB' -m c -r 25 -T 20 -s 1024 -B 65536 "${L[@]}" -- "$data"/corpus/s1/*
	t c-new 'compression, a new compressor for each piece of 1 KB' -m c -n -r 25 -T 20 -s 1024 -B 65536 "${L[@]}" -- "$data"/corpus/s1/*
fi
printf '\n== All tests, each with everything in it added up\n'
cd "$to"; python3 ../../bench/quick.py -s $(ls -tr ./*.tsv)
