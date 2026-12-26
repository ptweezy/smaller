#!/usr/bin/env bash
# run.sh OUT ROUNDS "VARIANT..." "LIBRARY.so..." JOB... - builds the variants if they aren't there, and times them beside other libraries.
# The results go to OUT/r.tsv. JOB as in scan.c, or one of these: short (all lengths up to 300), ways (chained calls, too), mixed, long, all
set -eu
R=$(cd "$(dirname "$0")" && pwd); O=$1 N=$2 V=$3 L=$4; shift 4
X=so; [ "$(uname)" != Darwin ] || X=dylib
"$R/build.sh" "$O" $V >"$O.log" 2>&1 || { tail -30 "$O.log"; exit 1; }
l=; for v in $V; do l=$l,$O/${v%%@*}.$X; done; for f in $L; do l=$l,$f; done
j=; for a; do case $a in
	short) j="$j crc:same:0:300:1" ;;
	chain) j="$j crc:chain:0:300:1" ;;
	mixed) j="$j crc:mixed:1:15:1 crc:mixed:16:64:1 crc:mixed:1:64:1 crc:mixed:64:256:1 crc:mixed:256:1000:1 crc:mixed:1:1000:1 crc:mixed:1:4000:1 crc:mixch:1:64:1 crc:mixch:1:1000:1" ;;
	mid) j="$j crc:same:300:1100:7 crc:chain:300:1100:7" ;;
	long) j="$j crc:same:1124:4096:97 crc:same:4096:33554432:-2" ;;
	ashort) j="$j adler:same:0:300:1" ;;
	achain) j="$j adler:chain:0:300:1" ;;
	amixed) j="$j adler:mixed:1:15:1 adler:mixed:16:64:1 adler:mixed:1:64:1 adler:mixed:64:256:1 adler:mixed:256:1000:1 adler:mixed:1:1000:1 adler:mixed:1:4000:1 adler:mixch:1:64:1 adler:mixch:1:1000:1" ;;
	amid) j="$j adler:same:300:1100:7 adler:chain:300:1100:7" ;;
	along) j="$j adler:same:1124:4096:97 adler:same:4096:33554432:-2" ;;
	*) j="$j $a" ;;
esac; done
pin=; [ "$(uname)" = Darwin ] || pin="taskset -c ${CPU:-2}"
date -u +%H:%M:%S; $pin "$O/scan" "$O/r.tsv" "$N" "${l#,}" $j; date -u +%H:%M:%S
