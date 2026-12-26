#!/usr/bin/env bash
# cpus.sh [compress|decompress|pieces|checksums] - times this library beside the fastest others on this machine, in the tests that the tables
# of docs/design.md and RESULTS.md are made from, and prints one line per measurement. Takes about four minutes, or with a word, only
# this part of them.
# The other libraries and the test data come from "setup.sh ~/bench-data" (or the folder that BENCH_DATA names).
#   BUILT=1  uses what was built last time.  BUILD_ONLY=1  stops after building.  CPU=N  runs on this one (Linux, default 2)
# Example: bench/cpus.sh >raw.tsv; bench/cpus.py add zen5 raw.tsv; bench/cpus.py
set -eu
cd "$(dirname "$0")/.."; R=$PWD; PATH=$HOME/.cargo/bin:$PATH; what=${1:-all}
B=${BENCH_DATA:-~/bench-data}; to=$R/target/cpus; mkdir -p "$to"
if [ "$(uname)" = Darwin ]; then X=dylib PIN= LINK="-dynamiclib -Wl,-exported_symbol,_library_get -Wl,-dead_strip"
	cpu=$(sysctl -n machdep.cpu.brand_string)
else X=so PIN="taskset -c ${CPU:-2}" LINK="-shared -Wl,-Bsymbolic -Wl,--exclude-libs,ALL -Wl,--gc-sections"
	cpu=$(lscpu | sed -n 's/^ *Model name: *//p' | head -1); fi
if [ -z "${BUILT:-}" ]; then
	CARGO_TARGET_DIR=$to/lib cargo build -q --release -p zmash-capi >&2
	cc -O2 -fPIC -fvisibility=hidden $LINK -DRNAME='"zmash"' -Icapi/include bench/adapters/ad_zmash.c "$to/lib/release/libzmash.a" -o "$to/zmash.$X"
	cc -std=gnu11 -O2 bench/bench.c -o "$to/bench" -ldl
fi
[ -z "${BUILD_ONLY:-}" ] || exit 0
printf 'cpu\t%s\n' "$cpu"
# Each library as the compiler that suits it best makes it, for this CPU (folders with an n) or for any. clang takes a Cortex-A72 for one
# that has PMULL, and what it makes for that crashes.
makers="clangn gccn clang gcc"
if grep -qs '^Features' /proc/cpuinfo && ! grep -q pmull /proc/cpuinfo; then makers="gccn gcc"; fi
find_it() { for d in $makers; do [ ! -e "$B/libraries/out/$d/$1.$X" ] || { echo "$B/libraries/out/$d/$1.$X"; return; }; done; echo "cpus.sh: no $1" >&2; }
libs=$to/zmash.$X levels=()
add() { local f; f=$(find_it "$1"); [ -z "$f" ] || { libs=$libs,$f; [ -z "${2:-}" ] || levels+=(-L "$2"); }; }
# TEST BENCH_ARGS...
t() {
	local n=$1; shift
	(cd "$B/corpus/s1" && { $PIN "$to/bench" -R "$libs" "$@" -- * 2>"$to/err" || echo "cpus.sh: the benchmark for '$n' ended with exit code $?" >&2; } | sed "s/^/$n	/")
	grep -E 'FAILED|skipped' "$to/err" >&2 || true
}
wants() { [ "$what" = all ] || [ "$what" = "$1" ]; }
if wants compress; then
	libs=$to/zmash.$X; levels=(-L zmash=1,2,3,4,5,6,7,8)
	add libdeflate-prs libdeflate+PRs=1,2,3,4,5,6,7,8,9,10,11,12; add libdeflate libdeflate=1; add isal isa-l=0,1,2,3
	add libslz libslz=1; add zlib-ng zlib-ng=1,2,3,6,9; add zlib zlib=6,9
	t c -m c -r 9 -T 45 "${levels[@]}"
	t c -m c -r 25 -T 35 -s 64,256,1024,4096 -B 32768 "${levels[@]}"
fi
if wants decompress; then
	libs=$to/zmash.$X; for l in libdeflate-prs libdeflate isal zlib-ng zlib; do add $l; done
	z=$(find_it zlib) l=$(find_it libdeflate)
	t d -m d -r 40 -T 20 -S "$z:6"
	t d -m d -r 40 -T 20 -s 64,256,1024,4096,65536 -B 131072 -S "$z:6,$l:12"
fi
if wants pieces; then
	# gzip files that arrive bit by bit, like everything that a program gets from a network
	libs=$to/zmash.$X; for l in isal zlib-ng zlib zlib-rs dougallj chromium cloudflare; do add $l; done 2>/dev/null
	for n in 1024 4096 65536; do t "s$n" -m ds -f gzip -k "$n,65536" -r 40 -T 6 -S "$(find_it zlib):6"; done
fi
if wants checksums; then
	libs=$to/zmash.$X; for l in libdeflate isal zlib-ng zlib crcfast crc32fast dougallj; do add $l; done 2>/dev/null
	t k -m k -r 60 -T 6 -s 64,-64,1024,-1024,65536,0 -B 262144
fi
