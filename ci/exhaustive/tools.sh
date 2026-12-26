#!/usr/bin/env bash
# tools.sh [TOOL...] - installs on one of GitHub's machines what jobs of run.py need. Elsewhere, it does nothing: then you need
# Rust 1.100 and, depending on the job,
#   src       rustup's component rust-src, to build Rust's own libraries with other settings
#   miri      nightly Rust with the components miri and rust-src
#   fuzzer    libFuzzer from clang
#   valgrind
#   zlib      its header, or on Windows, the library itself: Git has one. ZLIB has its path.
#   coverage  rustup's component llvm-tools, with its programs on the PATH
#   bits32    Rust's target i686-unknown-linux-gnu, and the 32-bit libraries for tests/i686.sh
#   big-endian  what tests/big-endian.sh needs
#   judges    other libraries that decode what this one makes and make what it decodes: bench/setup.sh. JUDGES has their paths.
set -euo pipefail
[ -n "${GITHUB_ACTIONS:-}" ] || exit 0
case " $* " in *" miri "*" fuzzer "* | *" fuzzer "*" miri "*) echo "tools.sh: miri and fuzzer need different versions of Rust in NIGHTLY" >&2; exit 2;; esac

# Sanitizers and fuzzers use the compiler that builds a release, which RUSTC_BOOTSTRAP=1 allows to do what is only meant for
# nightly versions otherwise. Miri only exists for those. With a fixed date, a failure is always about a change of ours.
rust=1.100 nightly=nightly-2026-12-20

again() { for _ in 1 2 3; do "$@" && return; echo "This failed: $*. The next try is in 15 seconds."; sleep 15; done; "$@"; }
packages() { "$(dirname "$0")/../apt.sh" "$@"; }
set_for_later() { echo "$1=$2" >>"$GITHUB_ENV"; } # for the next steps of the job

again rustup toolchain install $rust --profile minimal
rustup default $rust
for tool in "$@"; do
	case $tool in
	src) again rustup component add rust-src;;
	miri) again rustup toolchain install $nightly --profile minimal -c miri -c rust-src; set_for_later NIGHTLY $nightly;;
	fuzzer) packages libclang-rt-18-dev; set_for_later NIGHTLY $rust; set_for_later RUSTC_BOOTSTRAP 1;;
	valgrind) packages valgrind;;
	zlib) if [ "$RUNNER_OS" = Windows ]; then set_for_later ZLIB "$(cygpath -m "$(ls /*/bin/zlib1.dll | head -1)")"; else packages zlib1g-dev; fi;;
	coverage) again rustup component add llvm-tools; dirname "$(rustc --print target-libdir)" | sed 's,$,/bin,' >>"$GITHUB_PATH";;
	bits32) again rustup target add i686-unknown-linux-gnu; packages libc6-i386 lib32gcc-s1;; # gcc-multilib and those below exclude each other.
	big-endian) again rustup target add powerpc-unknown-linux-gnu; packages qemu-user gcc-powerpc-linux-gnu libc6-dev-powerpc-cross;;
	judges)
		# In C and assembly, one in Rust, and one in Go. They can be there already, from the cache.
		out=$HOME/bench-data/libraries/out/gcc judges=
		for name in libdeflate isal zlib-ng miniz_oxide klauspost; do judges+="${judges:+ }$out/$name.so"; done
		if ! ls $judges >/dev/null 2>&1; then
			[ "$(uname -m)" != x86_64 ] || packages nasm
			build() { bench/setup.sh "$HOME/bench-data" libdeflate isal zlibng rust go && ls $judges >/dev/null; }
			again build
		fi
		set_for_later JUDGES "$judges";;
	*) echo "tools.sh: what is $tool?" >&2; exit 2;;
	esac
done
