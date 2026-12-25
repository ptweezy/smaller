#!/usr/bin/env bash
# test-package.sh [-e EMULATOR] [-n ROUNDS] [-w WHERE] ARCHIVE|FOLDER
#   Tests a package like somebody who uses it: builds tests/capi.c and tests/portable.c with it, and runs them, once with the
#   static library and once with the shared one, if there is one. Then it tells tested.sh.
#   EMULATOR  is put in front of the programs, such as "qemu-riscv64 -L /usr/riscv64-linux-gnu"
#   WHERE     for tested.sh. Without it, this computer's system and CPU are used.
#   CC, CFLAGS, LDLIBS: the C compiler for the platform, and what it needs
set -euo pipefail
emulator= rounds=500 where=
while getopts e:n:w: o; do case $o in e) emulator=$OPTARG;; n) rounds=$OPTARG;; w) where=$OPTARG;; *) exit 2;; esac; done; shift $((OPTIND - 1))
[ $# = 1 ] || { sed -n '2,7s/^# \{0,1\}//p' "$0"; exit 2; }
package=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cd "$(dirname "$0")/.."
work=$PWD/target/test-package; rm -rf "$work"; mkdir -p "$work"
case $package in
*.tar.gz) tar -C "$work" -xzf "$package"; package=$(ls -d "$work"/zmash-*);;
*.zip) (cd "$work" && unzip -q "$package"); package=$(ls -d "$work"/zmash-*);;
esac
target=$(basename "$package" | sed -E 's/^zmash-[0-9]+\.[0-9]+\.[0-9]+(-(alpha|beta|rc)[.0-9]*)?-//')
cc=${CC:-cc}

try() { # KIND LIBRARY...
	local kind=$1; shift
	for test in capi portable; do
		$cc -std=c99 -O2 ${CFLAGS:-} -I"$package/include" tests/$test.c "$@" ${LDLIBS:-} -o "$work/$test-$kind"
		echo "$target, $kind library, $test.c:"
		if [ $test = portable ]; then $emulator "$work/$test-$kind" "$rounds"; else $emulator "$work/$test-$kind"; fi
	done
}
try static "$package/lib/libzmash.a"
if [ -f "$package/lib/libzmash.so" ]; then
	LD_LIBRARY_PATH="$package/lib" QEMU_SET_ENV="LD_LIBRARY_PATH=$package/lib" try shared -L"$package/lib" -lzmash
fi
if [ -z "$where" ]; then
	cpu=$(sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo 2>/dev/null | head -1)
	where="$(uname -s), ${cpu:-$(uname -m)}"
fi
ci/tested.sh "$target" "$([ -n "$emulator" ] && echo emulated || echo native)" package "$where"
