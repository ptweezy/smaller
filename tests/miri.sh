#!/usr/bin/env bash
# miri.sh [TARGET...] - runs the small tests in Miri, which finds undefined behaviour and can stand in for other computers:
# this one, a big-endian one and a 32-bit one by default. It needs nightly Rust with the components miri and rust-src.
# Another way to choose tests: ONLY=plain::copies miri.sh s390x-unknown-linux-gnu
# FEATURES=+avx2,+bmi1,+bmi2,+lzcnt,+popcnt runs the code for these CPU features, as far as Miri knows their instructions.
set -u
cd "$(dirname "$0")/.."
here=$(uname -m)-unknown-linux-gnu
[ $# -gt 0 ] || set -- "$here" s390x-unknown-linux-gnu i686-unknown-linux-gnu
failed=0
for target in "$@"; do
	echo "== $target ${FEATURES:-}"
	# The other computers are there to compare results. What the code may do with memory is the same everywhere, and
	# without checking that, Miri is faster.
	fast=
	[ "$target" = "$here" ] || fast="-Zmiri-disable-stacked-borrows -Zmiri-disable-validation"
	MIRIFLAGS="${MIRIFLAGS:-} $fast" \
		RUSTFLAGS="${FEATURES:+-Ctarget-feature=$FEATURES}" CARGO_TARGET_DIR=target/miri${FEATURES:+-features} \
		cargo +nightly miri test -q --lib --test all --target "$target" -- --nocapture ${ONLY:+"$ONLY"} || failed=1
done
exit $failed
