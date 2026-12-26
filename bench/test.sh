#!/usr/bin/env bash
# test.sh - tests the benchmark: its judge beside zlib, every mode and format with this library, on unusual streams, too, and
# all scripts together. It needs gcc and clang (on a Mac only clang), Rust and zlib's header, and downloads nothing. It takes
# a minute or two. The numbers mean nothing.
set -euo pipefail
cd "$(dirname "$0")/.."
to=$PWD/target/bench-test; mkdir -p "$to/data"
if [ "$(uname)" = Darwin ]; then tag=clang X=dylib; else tag=gcc X=so; fi
no() { if grep "$@"; then echo "That shouldn't be there."; exit 1; fi; } # because "set -e" ignores "! grep"
strict="-std=gnu11 -O1 -g -Wall -Wextra -fsanitize=address,undefined -fno-sanitize-recover=all"

for f in bench/*.sh; do bash -n "$f"; done
python3 -c 'import ast, sys; [ast.parse(open(f).read(), f) for f in sys.argv[1:]]' bench/*.py
python3 bench/test_results.py
cc $strict bench/test_judge.c -lz -o "$to/test_judge"; "$to/test_judge" 200

bench/build_libraries.sh bench "$to" $tag zmash shapes | tee "$to/built"; no FAIL "$to/built"
cc $strict bench/bench.c -ldl -o "$to/bench"
: >"$to/data/empty"; printf x >"$to/data/byte"; head -c 100000 "$to/$tag/zmash.$X" >"$to/data/binary"; cat src/*.rs src/checksum/*.rs >"$to/data/text"
lib=$to/$tag/zmash.$X shapes=$to/$tag/shapes.$X
try() { # MODE ARGS...: nothing may fail, and there has to be a result if the library has this mode
	"$to/bench" -m "$@" -r 2 -R "$lib" -- "$to"/data/* >"$to/out.tsv" 2>"$to/err" || { cat "$to/err"; exit 1; }
	no FAILED "$to/err" "$to/out.tsv"
	if ! [ -s "$to/out.tsv" ] && [[ " $modes " == *" $1 "* ]]; then echo "nothing was timed"; exit 1; fi
	printf '%4d results are right: -m %s\n' "$(wc -l <"$to/out.tsv")" "$(sed "s|$to/[a-z]*/||g" <<<"$*")"
}
modes=$("$to/bench" -i -R "$lib" | cut -f 5)
all=$shapes:1,$shapes:2,$shapes:3,$shapes:4,$shapes:5
for m in d ds; do for more in "" -n; do try $m $more -s 0,1,64,1000 -B 20000 -S $all; done; done
"$to/bench" -m d -w "$to/streams" -S $all -- "$to"/data/*
try d -S "$to/streams/shapes-1,$to/streams/shapes-5"
# Few pieces are enough, because nothing is timed.
for f in raw zlib gzip; do for more in "" -n; do try c $more -f $f -s 0,1,64,1000 -B 100; try cs $more -f $f -k 1000,77; try cs $more -f $f -k 1000,0; done; done
try c -L zmash=0,99 # one that doesn't exist is left out
try k -s 0,1,63,1000 -B 100000
try k -a -s 1000 # The last column has the times of all rounds.
awk -F '\t' 'split($15, times, ",") != $14 || $14 != 2 { exit 1 }' "$to/out.tsv" || { echo "-a doesn't say what every round took"; exit 1; }
if [ "$(uname)" = Linux ]; then # its malloc and that of the sanitizers don't get along
	cc -std=gnu11 -O2 -Wall -Wextra -rdynamic bench/memory.c -ldl -lpthread -o "$to/memory"
	"$to/memory" "$shapes:3" "$to/data/text" "$lib" "$shapes" | tee "$to/out.tsv"; [ "$(wc -l <"$to/out.tsv")" -gt 6 ]
fi

# All scripts together, as bench/README.md explains it: a baseline, a run beside the libraries from it, and the page. The
# system's zlib is the only other library, and the files are small. The names of the folders have the library's name in them, so
# this also finds a script that takes one for the other. Whoever runs this may have the lock already, so it asks for none.
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CPU=${CPU:-1}
unset BENCH_LOCK BENCH_JOB BENCH_JOB_DIR
rm -rf "$to/zmash"; export HOME=$to/zmash/home BENCH_DATA=$to/zmash/data; out=$BENCH_DATA/libraries/out
mkdir -p "$HOME" "$out"/{gcc,clang} "$BENCH_DATA"/{libraries/src,corpus/{s1,n1,silesia}}
cc -O2 -fPIC -shared -DRNAME='"zlib"' bench/adapters/ad_zlib.c -lz -o "$out/gcc/zlib.$X"; cp "$lib" "$out/gcc/"; cp "$out"/gcc/* "$out/clang/"; cp "$to/bench" "$out/"
lib=$out/gcc/zlib.$X modes=cs try cs -k 100,0 # messages with a flush behind each, or the judge complains
for d in s1/mozilla s1/text n1/text silesia/text; do cat "$to"/data/{text,binary,text} >"$BENCH_DATA/corpus/$d"; done
bench/run_baseline.sh "$out" "$BENCH_DATA/corpus" "$BENCH_DATA/results/here" | tee "$to/out"
if grep -qv " exit 0 " "$to/out"; then echo "Not all could be timed:"; cat "$BENCH_DATA"/results/here/*.err | sort | uniq -c | sort -rn | head -30; exit 1; fi
if CI=1 bench/compare.sh . >"$to/out" 2>&1 || ! grep -q "/libslz.*No such file\|/libslz.*no such file" "$to/out"; then echo "compare.sh should stop, and say what is missing:"; cat "$to/out"; exit 1; fi
run() { bench/run.py -qqq -o "$to/zmash/results" here '[!s]*'; } # all but the sizes, which need everybody's source code
run | grep -v skipped; run | grep "^Everything .*is there"
cut -f 1 "$to/zmash/results/here/libraries.tsv" >"$to/out"; [ "$(sort -u "$to/out" | xargs)" = "zlib zmash" ]; [ "$(grep -c zmash "$to/out")" = 1 ]
bench/run.py -k -o "$to/zmash/results" here sizes | grep -v ^FAIL # only of this library: with -O2, -O3, its own settings, and in Rust
sizes=$to/zmash/results/here/sizes.1.tsv; [ ! -e "$sizes" ] || [ "$(awk '$2 == "zmash" && $5 > 1000' "$sizes" | wc -l)" -eq 4 ]
page=$to/zmash/RESULTS.md; python3 bench/results.py -o "$page" "$to/zmash/results"; [ "$(grep -c "(zlib)" "$page")" -gt 50 ]; grep -q "</svg>" "$to/zmash/docs/decompression.svg"
sed -n 's/^Not measured: //p' "$page" | tr ';' '\n' >"$to/out"; no -vE "old x86 CPUs|Binary size|Memory" "$to/out" # not all machines can do these

# This version beside the last one that it has in common with the main branch, whose interface can be older
old=$(git merge-base HEAD origin/main 2>/dev/null) || old=.
CI= bench/compare.sh "$old" 0 >"$to/out" || { cat "$to/out"; exit 1; }
sed -n '/^== All tests/,$p' "$to/out" | tee "$to/all"; [ "$(sed -n '/ new .* old /,$p' "$to/all" | wc -l)" -ge 10 ]
echo "All scripts work together."
