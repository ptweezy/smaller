#!/usr/bin/env bash
# build.sh OUT VARIANT... - builds the checksums alone, for the machine it runs on, as OUT/VARIANT.so (.dylib on a Mac), and OUT/scan
# A VARIANT is a folder in check/v with files that replace those of src/checksum (cpu.rs: that of src), or "now" for the checkout as it is.
# NAME@FLAGS: with these flags for rustc, separated by commas, such as now@-Ctarget-feature=+sha3
set -euo pipefail
R=$(cd "$(dirname "$0")/.." && pwd); mkdir -p "$1"; O=$(cd "$1" && pwd); shift
export PATH=$HOME/.cargo/bin:$PATH
if [ "$(uname)" = Darwin ]; then X=dylib LINK="-dynamiclib -Wl,-exported_symbol,_library_get -Wl,-exported_symbol,_library_limit -Wl,-dead_strip"
else X=so LINK="-shared -Wl,-Bsymbolic -Wl,--exclude-libs,ALL -Wl,--gc-sections -lpthread -ldl -lm"; fi
one() {
	local v=$1 name=${1%%@*} flags=; [ "$name" = "$v" ] || { flags=${v#*@}; flags=${flags//,/ }; }
	local d=$O/tree-$name; rm -rf "$d"; mkdir -p "$d/lab"; cp -R "$R/src" "$d/src"; cp "$R/check/lab.rs" "$d/lab/lib.rs"
	if [ "$name" != now ]; then
		[ -d "$R/check/v/$name" ] || { echo "no variant $name"; return 1; }
		for f in "$R/check/v/$name"/*.rs; do case $f in */cpu.rs | */mem.rs | */common.rs) cp "$f" "$d/src/" ;; *) cp "$f" "$d/src/checksum/" ;; esac; done
	fi
	rustc --edition 2024 --crate-name zmash --crate-type staticlib -Copt-level=3 -Clto=fat -Ccodegen-units=1 -Cpanic=abort \
		-Cllvm-args="-unroll-runtime=false -unroll-threshold=100 -inline-threshold=75 -force-vector-interleave=1" \
		-Cllvm-args="-enable-epilogue-vectorization=false -rotation-max-header-size=4 -unswitch-threshold=10" \
		-Cllvm-args="-tail-dup-placement=false -max-bytes-for-alignment=1" --cap-lints allow --cfg 'feature="std"' $flags "$d/lab/lib.rs" -o "$d/lib.a"
	cat >"$d/ad.c" <<C
#include "$R/bench/library.h"
uint32_t zmash_crc32(uint32_t, const void *, size_t); uint32_t zmash_adler32(uint32_t, const void *, size_t); void zmash_limit(uint32_t);
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return zmash_crc32(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return zmash_adler32(c, p, n); }
static const library R = { .name = "$name", .version = "lab", .crc32 = crc, .adler32 = adl };
const library *library_get(void) { return &R; }
void library_limit(uint32_t m) { zmash_limit(m); }
C
	cc -O2 -fPIC "$d/ad.c" "$d/lib.a" $LINK -o "$O/$name.$X"
	echo "built $name"
}
for v; do one "$v" & done; wait
cc -std=gnu11 -O2 -I"$R/bench" "$R/check/scan.c" -o "$O/scan" -ldl
