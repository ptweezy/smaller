#!/usr/bin/env bash
# big-endian.sh [ARGUMENT of cargo test...] - runs the tests as a program for a big-endian CPU with 32 bits, in QEMU. That takes Rust's
# target powerpc-unknown-linux-gnu, and from Ubuntu the packages qemu-user, gcc-powerpc-linux-gnu and libc6-dev-powerpc-cross. There
# is no zlib, so tests/util/reference.rs is the only judge. An emulator is slow, so each test only gets every 20th of its cases:
# SHARE=0/1 is all of them, which takes an hour.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_POWERPC_UNKNOWN_LINUX_GNU_LINKER=powerpc-linux-gnu-gcc
export CARGO_TARGET_POWERPC_UNKNOWN_LINUX_GNU_RUNNER="qemu-ppc -L /usr/powerpc-linux-gnu"
# In the emulator, a test can't start itself again in more processes, which JOBS=0 prevents, and it has less than 4 GB.
export JOBS=0 ZLIB=none SHARE=${SHARE:-$((RANDOM % 20))/20}
echo "SHARE=$SHARE"
cargo test --release --lib --test all --target powerpc-unknown-linux-gnu "$@" -- \
	--skip big:: --skip itself::accidents_are_reported
