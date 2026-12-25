#!/usr/bin/env bash
# remote.sh BENCH_ARGS... - on a test machine, in a copy of this repository: builds zmash and times it against the
# libraries in ~/bench-work/zmash/libraries/out. Runs under the machine's lock, so build with NOBUILD= first if that matters.
#   LIBRARIES="clangn/libdeflate ..."   VARIANTS="name:compiler:flags ..." (flags joined by +)
set -u
R=$(cd "$(dirname "$0")/.." && pwd); O=~/bench-work/zmash/libraries/out; D=$R/build/remote; mkdir -p "$D"
if [ "$(uname)" = Darwin ]; then V=${VARIANTS:-clangn:cc:-mcpu=native} EXT=dylib LINK= PIN=; else V=${VARIANTS:-"gccn:gcc:-march=native clangn:clang:-march=native"} EXT=so LINK=-Wl,-Bsymbolic PIN="taskset -c 2"; fi
l=
for v in $V; do IFS=: read -r n cc fl <<<"$v"; l=$l,$D/$n.$EXT
	$cc -std=gnu11 -O3 -fPIC ${fl//+/ } -fvisibility=hidden -shared $LINK -DRNAME="\"$n\"" -I"$R/include" "$R/bench/adapters/ad_zmash.c" "$R"/src/*.c -o "$D/$n.$EXT" || exit 1
done
for r in ${LIBRARIES:-clangn/libdeflate clangn/libdeflate488 clangn/isal}; do [ -f "$O/$r.$EXT" ] && l=$l,$O/$r.$EXT; done
cd "$O" && $PIN ./bench -R "${l#,}" "$@" >"$D/last.tsv" 2>"$D/last.err" || { cat "$D/last.err"; exit 1; }
sort -u "$D/last.err" | head -5
python3 "$R/bench/quick.py" "$D/last.tsv"
