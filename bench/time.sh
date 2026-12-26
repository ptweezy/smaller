#!/usr/bin/env bash
# time.sh "VARIANT ..." "LIBRARY ..." BENCH_ARGS... - builds variants of this library and times them beside others on this machine.
#   VARIANT  NAME[@DIR][:RUSTC_FLAGS]    another checkout, flags joined by +, e.g. "now native:-Ctarget-cpu=native old@/tmp/old"
#            The flags come on top of those in .cargo/config.toml. If RUSTFLAGS is set, even to nothing, it replaces those.
#            NAME@DIR:c:COMPILER[:FLAGS] a checkout of the old C version
#   LIBRARY  TAG/NAME, a library that build_libraries.sh has built, e.g. clangn/libdeflate
# Example: time.sh now "clang/libdeflate clang/isal" -m d -r 25 -S gcc/zlib:6 -- ~/bench-data/corpus/s1/*
#   (-S and the libraries are relative to $OUT, by default ~/bench-data/libraries/out, which "setup.sh ~/bench-data" makes.)
# SHOW=file.tsv keeps the raw numbers. BUILD_ONLY=1 stops after building, and BUILT=1 uses what was built last time.
# BENCH_LOCK can be a command that waits for its turn on this machine, as for run.py.
set -u
R=$(cd "$(dirname "$0")/.." && pwd); OUT=${OUT:-~/bench-data/libraries/out}; D=$R/target/time; mkdir -p "$D"
if [ "$(uname)" = Darwin ]; then X=dylib LINK="-dynamiclib -Wl,-exported_symbol,_library_get,-exported_symbol,_library_size -Wl,-dead_strip" PIN=
else X=so LINK="-shared -Wl,-Bsymbolic -Wl,--exclude-libs,ALL -Wl,--gc-sections" PIN="taskset -c ${CPU:-2}"; fi
coresched new -- true 2>/dev/null && PIN="coresched new -- $PIN" # no other program can run on the core's other thread then
# Timings wait until the machine is ours alone, builds only until nobody else is timing.
H=$(hostname -s); locked() { local s= w=$1; [ "$1" = -s ] && { s=-s w=$2; shift; }; shift; if [ -n "${BENCH_LOCK:-}" ]; then $BENCH_LOCK $s "$H/$(basename "$R"): $w" "$@"; else "$@"; fi; }
PATH=$HOME/.cargo/bin:$PATH
[ $# -ge 2 ] || { sed -n '2,12s/^# \{0,1\}//p' "$0"; exit 2; }
vs=$1 rv=$2; shift 2; l=
for v in $vs; do
	n=${v%%:*} f=; [[ $v == *:* ]] && f=${v#*:}; d=$R; [[ $n == *@* ]] && { d=$(cd "${n#*@}" && pwd) || exit 1; n=${n%%@*}; }
	# Its own adapter knows what a version can do. It gets this benchmark's header, though.
	own=$D/$n.own/adapters; mkdir -p "$own"; cp "$R/bench/library.h" "$own/.."; cp "$d/bench/adapters/ad_zmash.c" "$own/" || exit 1
	if [ -n "${BUILT:-}" ]; then :
	elif [[ $f == c:* ]]; then
		IFS=: read -r _ cc cf <<<"$f"
		locked -s "build $n, ~1 min" $cc -std=gnu11 -O3 -fPIC ${cf//+/ } -fvisibility=hidden $LINK -DRNAME="\"$n\"" -I"$d/include" "$own/ad_zmash.c" "$d"/src/*.c -o "$D/$n.$X" || exit 1
	else
		( cd "$d" && # Cargo takes a project's settings from where it is started
			if [ -n "${RUSTFLAGS+set}" ]; then export RUSTFLAGS="$RUSTFLAGS ${f//+/ }" f=; fi; f=${f//+/"','"}
			CARGO_TARGET_DIR="$D/$n" locked -s "build $n, ~1 min" cargo build -q --release -p zmash-capi --config "build.rustflags=[${f:+'$f'}]" ) || exit 1
		cc -O2 -fPIC -fvisibility=hidden $LINK -DRNAME="\"$n\"" -I"$d/capi/include" "$own/ad_zmash.c" "$D/$n/release/libzmash.a" -o "$D/$n.$X" || exit 1
	fi
	l=$l,$D/$n.$X
done
cc -std=gnu11 -O2 "$R/bench/bench.c" -o "$D/bench" -ldl || exit 1
[ -n "${BUILD_ONLY:-}" ] && exit
for r in $rv; do l=$l,$OUT/$r.$X; done
a=(); while [ $# -gt 0 ]; do [ "$1" = -S ] && { s=; for x in ${2//,/ }; do s=$s,${x%:*}.$X:${x##*:}; done; a+=(-S "${s#,}"); shift 2; continue; }; a+=("$1"); shift; done
cd "$OUT" && locked "timing, ~1 min" $PIN "$D/bench" -R "${l#,}" "${a[@]}" >"$D/last.tsv" 2>"$D/last.err" || { cat "$D/last.err"; exit 1; }
sort -u "$D/last.err" | head -5; [ -n "${SHOW:-}" ] && cp "$D/last.tsv" "$SHOW"
python3 "$R/bench/quick.py" "$D/last.tsv"
