#!/usr/bin/env bash
# capi.sh - tests the C interface with two C programs (capi.c, portable.c), linked with both kinds of libraries
set -eu
cd "$(dirname "$0")/.."
cc=${CC:-cc} out=target/capi-test
cargo build -q --release -p zmash-capi
warnings="-Wall -Wextra -Werror -pedantic -Icapi/include"
echo '#include "zmash.h"' | $cc -std=c99 $warnings -fsyntax-only -x c -
! command -v "${CXX:-c++}" >/dev/null || echo '#include "zmash.h"' | "${CXX:-c++}" $warnings -fsyntax-only -x c++ -
for test in capi portable; do
	$cc -std=c99 -O2 $warnings tests/$test.c -Ltarget/release -lzmash -Wl,-rpath,"$PWD/target/release" -o $out
	$out
done
wrap=
[ "$(uname)" != Linux ] || wrap="-DLIMIT_MEMORY -Wl,--wrap=malloc,--wrap=free"
$cc -std=c99 $warnings tests/capi.c target/release/libzmash.a $wrap -o $out
$out
$cc -std=c99 -O2 $warnings tests/portable.c target/release/libzmash.a -o $out
$out
