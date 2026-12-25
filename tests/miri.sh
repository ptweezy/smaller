#!/usr/bin/env bash
# miri.sh [TARGET...] - runs the small tests in Miri, which finds undefined behaviour and can stand in for other computers:
# this one, a big-endian one and a 32-bit one by default. It needs nightly Rust with the components miri and rust-src.
# Another way to choose tests: ONLY=plain::copies miri.sh s390x-unknown-linux-gnu
# FEATURES=+avx2,+bmi1,+bmi2,+lzcnt,+popcnt runs the code for these CPU features, as far as Miri knows their instructions.
set -u
cd "$(dirname "$0")/.."
[ $# -gt 0 ] || set -- "$(uname -m)-unknown-linux-gnu" s390x-unknown-linux-gnu i686-unknown-linux-gnu
failed=0
for target in "$@"; do
	echo "== $target ${FEATURES:-}"
	RUSTFLAGS="${FEATURES:+-Ctarget-feature=$FEATURES}" CARGO_TARGET_DIR=target/miri${FEATURES:+-features} \
		cargo +nightly miri test -q --test all --target "$target" -- --nocapture ${ONLY:+"$ONLY"} || failed=1
done
exit $failed
