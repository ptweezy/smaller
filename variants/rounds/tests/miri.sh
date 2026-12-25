#!/usr/bin/env bash
# miri.sh [TARGET...] - runs the small tests in Miri, which finds undefined behaviour and can stand in for other computers:
# x86-64, a big-endian one and a 32-bit one by default. It needs nightly Rust with the components miri and rust-src.
# Miri doesn't know enough of NEON for 64-bit ARM.
# Miri only uses one core, so each test gets a process of its own, and JOBS=4 of them run at a time (default: one per core).
# One that takes more than MINUTES=10 has failed. It should do less work in Miri: see small() in tests/util/harness.rs.
# Another way to choose tests: ONLY=plain::copies miri.sh s390x-unknown-linux-gnu
# In Miri, a program can't ask what the CPU can do. So for x86-64, there is a round for each kind of code that has loads and
# stores of its own. FEATURES=+avx2,+bmi1,+bmi2,+lzcnt,+popcnt is a single round with these CPU features.
set -u
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- x86_64-unknown-linux-gnu s390x-unknown-linux-gnu i686-unknown-linux-gnu
avx2=+avx2,+bmi1,+bmi2,+lzcnt,+popcnt,+pclmulqdq,+sse4.1,+vpclmulqdq
avx512=$avx2,+avx512f,+avx512bw,+avx512dq,+avx512vl,+avx512vbmi,+avx512vbmi2,+avx512vnni
flags=${MIRIFLAGS:-} count=0 failed=0
export CARGO_PROFILE_TEST_OPT_LEVEL=0 # Miri has no optimizations, and complains if it should.
export target MIRIFLAGS MINUTES=${MINUTES:-10} RUSTFLAGS CARGO_TARGET_DIR
command -v timeout >/dev/null || { timeout() { shift; "$@"; }; export -f timeout; } # Macs don't have it.

one() { # the name of a test, and the program that it is in
	local out more r=0 start=$SECONDS name=$1; shift
	out=$(timeout "${MINUTES}m" cargo +nightly miri test -q --target "$target" "$@" -- --exact "$name" --nocapture 2>&1) || r=$?
	case $r:$out in
	0:*"test result: ok. 1 passed"*)
		more=$(grep "^fingerprints" <<<"$out")
		printf '%s\n' "ok $((SECONDS - start)) s  $name${more:+, $more}"
		return
		;;
	0:*"test result: ok. 0 passed; 0 failed; 1 ignored"*)
		printf '%s\n' "ignored  $name"
		return
		;;
	esac
	[ $r != 124 ] || out+=$'\n'"It takes more than $MINUTES minutes."
	printf '%s\n' "FAILED $name" "$out"
	return 1
}
export -f one

round() { # the CPU features, and what the names of the tests contain
	local program list tests=
	RUSTFLAGS=${1:+-Ctarget-feature=$1} CARGO_TARGET_DIR=target/miri${1:+-features}
	echo "== $target ${1//+/}"
	for program in --lib "--test all"; do
		list=$(cargo +nightly miri test -q --target "$target" $program -- --list ${ONLY:+"$ONLY"}) || { failed=1; return; }
		tests+=$(sed -n "/${2:-.}/s/: test\$/ $program/p" <<<"$list")$'\n'
	done
	tests=$(grep . <<<"$tests") || return
	count=$((count + $(wc -l <<<"$tests")))
	xargs -P "${JOBS:-$(getconf _NPROCESSORS_ONLN)}" -L 1 bash -c 'one "$@"' one <<<"$tests" || failed=1
}

for target in "$@"; do
	case $target in
	x86_64-* | aarch64-*) MIRIFLAGS=$flags ;;
	# These are there to compare results. They have no unsafe code of their own, and Miri is faster without checking what
	# the code may do with memory.
	*) MIRIFLAGS="$flags -Zmiri-disable-stacked-borrows -Zmiri-disable-validation" ;;
	esac
	case ${FEATURES-all}:$target in
	all:x86_64-*)
		round ""
		round "$avx2"
		round +pclmulqdq,+sse4.1 checksum
		round "$avx2,+avxvnni,+avx512f,+avx512vl,+avx512vnni" checksum # Miri wants the last ones for AVX-VNNI, too.
		round "$avx512" 'mem::ends\|adler_alone' # It doesn't know all instructions of CRC-32 with AVX-512.
		;;
	all:*) round "" ;;
	*) round "$FEATURES" ;;
	esac
done
echo "$count tests"
[ $count != 0 ] && [ $failed = 0 ]
