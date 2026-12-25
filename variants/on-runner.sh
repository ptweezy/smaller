#!/usr/bin/env bash
# on-runner.sh NAME=LEVELS... - what run.sh starts there
set -eu
v=~/versions; mkdir $v; mv variants/* $v/; data=~/bench-data; lscpu | grep -i "model name"; libs= levels=()
LINK="-shared -Wl,-Bsymbolic -Wl,--exclude-libs,ALL -Wl,--gc-sections"
for a in "$@"; do
	n=${a%%=*} l=${a#*=}
	(cd $v/$n && CARGO_TARGET_DIR=$v/target-$n cargo build -q --release -p zmash-capi)
	cp bench/library.h $v/$n/bench/ # its own adapter, which knows its interface, with this benchmark's header
	cc -O2 -fPIC -fvisibility=hidden $LINK -DRNAME="\"zmash+$n\"" -I$v/$n/capi/include $v/$n/bench/adapters/ad_zmash.c $v/target-$n/release/libzmash.a -o $v/$n.so
	echo "size $n $(size -A -d $v/target-$n/release/libzmash.so | awk '$1 == ".text" || $1 == ".rodata" || $1 == ".data.rel.ro" { s += $2 } END { print s }')"
	libs=$libs,$v/$n.so; levels+=(-L "zmash+$n=$l")
done
cc -std=gnu11 -O2 bench/bench.c -o $v/bench -ldl
add() { for d in clangn gccn clang gcc; do [ ! -e $data/libraries/out/$d/$1.so ] || { libs=$libs,$data/libraries/out/$d/$1.so; levels+=(-L "$2=$3"); return; }; done; echo "no $1"; }
[ "$OTHERS" = 0 ] || { add libdeflate501 libdeflate+501 1,2,3,4,5,6,7,8,9,10,11,12; add libdeflate libdeflate 1; add isal isa-l 0,1,2,3; add libslz libslz 1; add zlib-ng zlib-ng 1,2,3,6,9; add zlib zlib 6,9; }
cd $data/corpus/s1
for s in $SIZES; do
	o=(); [ $s = 0 ] || o=(-s $s -B 262144)
	taskset -c 2 $v/bench -m c -r 5 -T $T "${levels[@]}" "${o[@]}" -R "${libs#,}" -- * 2>$v/err | sed 's/^/front	/' >$v/log.$s || { cat $v/err; exit 1; }
	python3 $v/table.py $v/log.$s
done
