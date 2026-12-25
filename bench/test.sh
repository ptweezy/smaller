#!/usr/bin/env bash
# test.sh - tests the benchmark: its judge beside zlib, and then every mode and format with this library, on unusual
# streams, too. It needs a C compiler, Rust and zlib's header, and downloads nothing. It only takes a few seconds.
set -euo pipefail
cd "$(dirname "$0")/.."
to=$PWD/target/bench-test; mkdir -p "$to/data"
if [ "$(uname)" = Darwin ]; then tag=clang X=dylib; else tag=gcc X=so; fi
strict="-std=gnu11 -O1 -g -Wall -Wextra -fsanitize=address,undefined -fno-sanitize-recover=all"

for f in bench/*.sh; do bash -n "$f"; done
python3 -c 'import ast, sys; [ast.parse(open(f).read(), f) for f in sys.argv[1:]]' bench/*.py
python3 bench/test_results.py
cc $strict bench/test_judge.c -lz -o "$to/test_judge"; "$to/test_judge" 200

bench/build_libraries.sh bench "$to" $tag zmash shapes | tee "$to/built"; ! grep -q FAIL "$to/built"
cc $strict bench/bench.c -ldl -o "$to/bench"
: >"$to/data/empty"; printf x >"$to/data/byte"; head -c 200000 "$to/$tag/zmash.$X" >"$to/data/binary"; cat src/*.rs src/*/*.rs >"$to/data/text"
lib=$to/$tag/zmash.$X shapes=$to/$tag/shapes.$X
try() { # MODE ARGS...: nothing may fail, and there has to be a result if the library has this mode
	"$to/bench" -m "$@" -r 2 -R "$lib" -- "$to"/data/* >"$to/out.tsv" 2>"$to/err" || { cat "$to/err"; exit 1; }
	if grep FAILED "$to/err" "$to/out.tsv"; then exit 1; fi
	if ! [ -s "$to/out.tsv" ] && [[ " $modes " == *" $1 "* ]]; then echo "nothing was timed"; exit 1; fi
	printf '%4d results are right: -m %s\n' "$(wc -l <"$to/out.tsv")" "$(sed "s|$to/[a-z]*/||g" <<<"$*")"
}
modes=$("$to/bench" -i -R "$lib" | cut -f 5)
all=$shapes:1,$shapes:2,$shapes:3,$shapes:4,$shapes:5
for m in d ds; do for more in "" -n; do try $m $more -s 0,1,64,1000 -B 20000 -S $all; done; done
"$to/bench" -m d -w "$to/streams" -S $all -- "$to"/data/*
try d -S "$to/streams/shapes-1,$to/streams/shapes-5"
for f in raw zlib gzip; do for more in "" -n; do try c $more -f $f -s 0,1,64,1000 -B 20000; try cs $more -f $f -k 1000,77; done; done
try c -L zmash=0,99 # one that doesn't exist is left out
try k -s 0,1,63,1000 -B 100000
if [ "$(uname)" = Linux ]; then # its malloc and that of the sanitizers don't get along
	cc -std=gnu11 -O2 -Wall -Wextra -rdynamic bench/memory.c -ldl -lpthread -o "$to/memory"
	"$to/memory" "$shapes:3" "$to/data/text" "$lib" "$shapes" | tee "$to/out.tsv"; [ "$(wc -l <"$to/out.tsv")" -gt 6 ]
fi
