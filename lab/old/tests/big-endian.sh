#!/usr/bin/env bash
# big-endian.sh [ARGUMENT of cargo test...] - runs the tests as a program for a big-endian CPU with 32 bits, in QEMU. That takes Rust's
# target powerpc-unknown-linux-gnu, and from Ubuntu the packages qemu-user, gcc-powerpc-linux-gnu and libc6-dev-powerpc-cross. There
# is no zlib, so tests/util/reference.rs is the only judge.
#
# An emulator is slow, so the integration tests only get one of 79 cases, and SHARE=3/19 is another part, with one of 19. The unit
# tests get SEEDS random cases, and those that take longest are left out: tests/all has similar ones.
set -eu
cd "$(dirname "$0")/.."
export CARGO_TARGET_POWERPC_UNKNOWN_LINUX_GNU_LINKER=powerpc-linux-gnu-gcc
export CARGO_TARGET_POWERPC_UNKNOWN_LINUX_GNU_RUNNER="qemu-ppc -L /usr/powerpc-linux-gnu"
# In the emulator, a test can't start itself again in more processes, which JOBS=0 prevents, and it has less than 4 GB.
export JOBS=0 ZLIB=none SHARE=${SHARE:-$((RANDOM % 79))/79} SEEDS=${SEEDS:-30}
echo "SHARE=$SHARE SEEDS=$SEEDS"
t() { cargo test --release --target powerpc-unknown-linux-gnu "$@"; }
t --lib --test all --no-run "$@"
# Without more processes, the second program runs one test after the other. So there is room for the first one beside it.
t --lib "$@" -- --skip all_small_sizes --skip small_distances_and_lengths --skip never_larger_than_stored --skip borders &
code=0
t --test all "$@" -- --skip big:: --skip itself::accidents_are_reported || code=$?
wait $! || code=$?
exit $code
