#!/usr/bin/env bash
# lk.sh LIBRARIES OUT "N:LB:V ..." FILES... - builds lk.c with every compiler here and times each variant (run it under bench-lock)
R=$1 O=$2 VARS=$3; shift 3; H=$(cd "$(dirname "$0")" && pwd); mkdir -p "$O"; Z=$(ls "$R"/out/obj-{gccn,clangn}/zlib/libz.a 2>/dev/null | head -1)
CCS="gcc clang"; F=-march=native; [ "$(uname -s)" = Darwin ] && CCS=cc F=-mcpu=native
for cc in $CCS; do for v in $VARS; do IFS=: read -r n lb va <<<"$v"; $cc -O3 $F -w -DN=$n -DLB=$lb -DV=$va -I"$R/src/zlib" -I"$(dirname "$Z")" "$H/lk.c" "$Z" -o "$O/lk-$cc-$n-$lb-$va" & done; done; wait
P=; command -v taskset >/dev/null && P="taskset -c 2"
for cc in $CCS; do for v in $VARS; do echo "$cc $($P "$O/lk-$cc-${v//:/-}" 6 "$@" | if [ -n "$FULL" ]; then cat; else tail -1; fi)"; done; done
