#!/usr/bin/env bash
# size.sh - builds the C library, and fails if it has grown past its limit, so that growth is always a decision.
# Raise a limit only for something that is worth its size, and say in the commit what it gains.
set -euo pipefail
cd "$(dirname "$0")/.."
case $(uname -sm) in
"Linux x86_64") limit=52000;;
"Linux aarch64") limit=38000;;
*) echo "no limit for this system"; exit;;
esac
cargo build -q --release -p zmash-capi
size=$(size -A -d target/release/libzmash.so | awk '$1 == ".text" || $1 == ".rodata" || $1 == ".data.rel.ro" { s += $2 } END { print s }')
echo "$size bytes of code and read-only data, limit $limit"
[ "$size" -le "$limit" ]
