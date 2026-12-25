#!/usr/bin/env bash
# prof.sh [-s] LEVEL FILES... - profiles the library's decoder on this machine (CC, CFLAGS, ZLIB_CFLAGS, ZLIB_LIBS).
# -s samples instead (Linux on x86 only) and lists the functions and source lines that take the most time.
H=$(cd "$(dirname "$0")" && pwd); b=$(mktemp); PIN=; command -v taskset >/dev/null && PIN="taskset -c 2"
S=; [ "$1" = -s ] && { S=$(mktemp); shift; }
${CC:-clang} -std=gnu11 -O3 ${CFLAGS--march=native} -w $( [ -n "$S" ] && echo "-g -no-pie" || echo -DZMASH_PROFILE) $ZLIB_CFLAGS $H/../src/*.c $H/prof_decode.c ${ZLIB_LIBS:--lz} -o $b || exit 1
export ROUNDS=${ROUNDS:-$([ -n "$S" ] && echo 1 || echo 25)}
SAMPLE=$S; [ -n "$S" ] && export SAMPLE
~/bin/bench-lock run "$HOSTNAME/zmash: decoder profile, <1 min" $PIN $b "$@"; r=$?
if [ -n "$S" ]; then
	n=$(wc -l <$S); echo "$n samples"; sort $S | uniq -c | awk '{print $2, $1}' >$S.u; cut -d' ' -f1 $S.u | addr2line -f -i -e $b | awk 'NR % 2 { f = $0; next } { print f "\t" $0 }' >/dev/null
	cut -d' ' -f1 $S.u | addr2line -f -e $b | paste - - | paste - <(cut -d' ' -f2 $S.u) | awk -F'\t' -v n=$n '{ sub(".*/", "", $2); sub(" .*", "", $2); f[$1] += $3; l[$1 " " $2] += $3 } END { for (i in f) printf "F %5.1f%% %s\n", 100 * f[i] / n, i; for (i in l) printf "L %5.1f%% %s\n", 100 * l[i] / n, i }' | sort -k1,1 -k2,2nr | awk '$1 == "F" && a++ < 25 || $1 == "L" && b++ < '${LINES_:-40}
	rm -f $S $S.u
fi
rm -f $b; exit $r
