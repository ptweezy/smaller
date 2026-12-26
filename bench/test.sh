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
: >"$to/data/empty"; printf x >"$to/data/byte"; head -c 200000 "$to/$tag/zmash.$X" >"$to/data/binary"; cat src/*.rs src/*/*.rs >"$to/text"; head -c 300000 "$to/text" >"$to/data/text"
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
for f in raw zlib gzip; do for more in "" -n; do try c $more -f $f -s 0,1,64,1000 -B 1000; try cs $more -f $f -k 1000,77; try cs $more -f $f -k 1000,0; done; done
try c -L zmash=0,99 # one that doesn't exist is left out
# A library with another structure is refused: a longer one, and one without library_size
for change in 's/^} library;/	void *more; &/' '/^R_EXPORT .*library_size/d'; do
	mkdir -p "$to/other/adapters"; cp bench/adapters/ad_shapes.c "$to/other/adapters/"; sed "$change" bench/library.h >"$to/other/library.h"
	cc -fPIC -shared "$to/other/adapters/ad_shapes.c" -o "$to/other/shapes.$X"
	if "$to/bench" -i -R "$to/other/shapes.$X" 2>"$to/err" || ! grep -q "has to be built again: .*other/shapes" "$to/err"; then echo "bench should refuse this library:"; cat "$to/err"; exit 1; fi
done
try k -s 0,1,63,1000 -B 100000
if [ "$(uname)" = Linux ]; then # its malloc and that of the sanitizers don't get along
	cc -std=gnu11 -O2 -Wall -Wextra -rdynamic bench/memory.c -ldl -lpthread -o "$to/memory"
	"$to/memory" "$shapes:3" "$to/data/text" "$lib" "$shapes" | tee "$to/out.tsv"; [ "$(wc -l <"$to/out.tsv")" -gt 6 ]
fi

# setup.sh, with two tiny repositories in place of the sources, and without the test data: it takes a folder again that is as after
# an interruption, builds what it can, and says what is missing.
s=$to/setup; rm -rf "$s"; mkdir -p "$s"; cp -R bench "$s/"; : >"$s/bench/corpus.py"; git init -q "$s/data/libraries/src/one"
for r in one two; do
	git init -q "$s/$r"; echo $r >"$s/$r/file"; git -C "$s/$r" add file
	git -C "$s/$r" -c user.name=test -c user.email=test@test -c commit.gpgsign=false commit -q -m test
done
sed -e "s|^zlib .*|shapes one file://$s/one $(git -C "$s/one" rev-parse HEAD)|" -e "s|^slz .*|shapes two file://$s/two $(git -C "$s/two" rev-parse HEAD)|" \
	-e 's/sleep 5/sleep 0/' bench/setup.sh >"$s/bench/setup.sh"
mv "$s/two" "$s/away"
if CI= "$s/bench/setup.sh" "$s/data" shapes nothing >"$to/out" 2>&1 || ! grep -q "could be downloaded and built: two, .*$tag/nothing" "$to/out" || [ -e "$s/data/libraries/src/two" ]; then
	echo "setup.sh should say what is missing:"; cat "$to/out"; exit 1
fi
mv "$s/away" "$s/two"; CI= "$s/bench/setup.sh" "$s/data" shapes; cat "$s"/data/libraries/src/{one,two}/file; ls "$s/data/libraries/out/$tag/shapes.$X"

# All scripts together, as bench/README.md explains it: a baseline, a run beside the libraries from it, and the page. The
# system's zlib is the only other library, and the files are small. The names of the folders have the library's name in them,
# and no script may take that for the library. Whoever runs this has the machine's lock already, if there is one.
export CARGO_HOME=${CARGO_HOME:-$HOME/.cargo} RUSTUP_HOME=${RUSTUP_HOME:-$HOME/.rustup} CPU=${CPU:-1}
rm -rf "$to/zmash"; export HOME=$to/zmash/home BENCH_DATA=$to/zmash/data BENCH_LOCK= BENCH_JOB=; out=$BENCH_DATA/libraries/out
mkdir -p "$HOME" "$out"/{gcc,clang} "$BENCH_DATA"/{libraries/src,corpus/{s1,n1,silesia}}
cc -O2 -fPIC -shared -DRNAME='"zlib"' bench/adapters/ad_zlib.c -lz -o "$out/gcc/zlib.$X"; cp "$lib" "$out/gcc/"; cp "$out"/gcc/* "$out/clang/"; cp "$to/bench" "$out/"
lib=$out/gcc/zlib.$X modes=cs try cs -k 100,0 # messages with a flush behind each, or the judge complains
for d in s1/mozilla s1/text n1/text silesia/text; do cat "$to"/data/{text,binary,text} >"$BENCH_DATA/corpus/$d"; done
bench/run_baseline.sh "$out" "$BENCH_DATA/corpus" "$BENCH_DATA/results/here" | tee "$to/out"
if grep -qv " exit 0 " "$to/out"; then echo "Not all could be timed:"; cat "$BENCH_DATA"/results/here/*.err | sort | uniq -c | sort -rn | head -30; exit 1; fi
if CI=1 bench/compare.sh . >"$to/out" 2>&1 || ! grep -q "/libslz.*No such file\|/libslz.*no such file" "$to/out"; then echo "compare.sh should stop, and say what is missing:"; cat "$to/out"; exit 1; fi
run() { bench/run.py -q -o "$to/zmash/results" here '[!s]*'; } # all but the sizes, which need everybody's source code
run | grep -v skipped; run | grep "^Everything .*is there"
cut -f 1 "$to/zmash/results/here/libraries.tsv" >"$to/out"; [ "$(sort -u "$to/out" | xargs)" = "zlib zmash" ]; [ "$(grep -c zmash "$to/out")" = 1 ]
cp target/run/sources.txt "$to/sources.txt"; echo 1 2 >target/run/sources.txt # a build of other sources doesn't get this version's name
if bench/run.py -k -o "$to/zmash/results" here sizes >"$to/out" 2>&1 || ! grep -q "no build of these sources" "$to/out"; then echo "run.py should refuse this build:"; cat "$to/out"; exit 1; fi
cp "$to/sources.txt" target/run/
bench/run.py -k -o "$to/zmash/results" here sizes | grep -v ^FAIL # only of this library: with -O2, -O3, -Os, its own settings, and in Rust
sizes=$to/zmash/results/here/sizes.1.tsv; [ ! -e "$sizes" ] || [ "$(awk '$2 == "zmash" && $5 > 1000' "$sizes" | wc -l)" -eq 5 ]
page=$to/zmash/RESULTS.md; python3 bench/results.py -o "$page" "$to/zmash/results"; [ "$(grep -c "(zlib)" "$page")" -gt 50 ]; grep -q "</svg>" "$to/zmash/docs/decompression.svg"
sed -n 's/^\*\*Not measured:\*\* //p' "$page" | tr ';' '\n' >"$to/out"; no -vE "x86 CPUs without AVX2|Binary size|Memory" "$to/out" # not all machines can do these

# This version beside the last one that it has in common with the main branch, whose interface can be older
old=$(git merge-base HEAD origin/main 2>/dev/null) || old=.
CI= bench/compare.sh "$old" 0 >"$to/out" || { cat "$to/out"; exit 1; }
sed -n '/^== All tests/,$p' "$to/out" | tee "$to/all"; [ "$(sed -n '/ new .* old /,$p' "$to/all" | wc -l)" -ge 10 ]
echo "All scripts work together."
