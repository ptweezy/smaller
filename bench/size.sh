#!/usr/bin/env bash
# size.sh - builds the C library, and fails if it has grown past its limit, so that growth is always a decision.
# Raise a limit only for something that is worth its size, and say in the commit what it gains.
set -euo pipefail
cd "$(dirname "$0")/.."
# The goal is 72000 on x86-64 and 60000 on 64-bit ARM: see docs/design.md. All parts are being made smaller now, and these limits go
# down with every step.
# For a short time, they have room for the first version of the best level, which has to lose 4 KB on x86-64 and 1.5 KB on ARM, and
# for decompression in pieces, which took 3.7 and 3.4 KB.
case $(uname -sm) in
"Linux x86_64") limit=88900;;
"Linux aarch64") limit=67500;;
*) echo "no limit for this system"; exit;;
esac
cargo build -q --release -p zmash-capi
size=$(size -A -d "${CARGO_TARGET_DIR:-target}/release/libzmash.so" | awk '$1 == ".text" || $1 == ".rodata" || $1 == ".data.rel.ro" { s += $2 } END { print s }')
echo "$size bytes of code and read-only data, limit $limit"
[ "$size" -le "$limit" ]
