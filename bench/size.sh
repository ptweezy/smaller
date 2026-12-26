#!/usr/bin/env bash
# size.sh - builds the C library, and fails if it has grown past its limit, so that growth is always a decision.
# Raise a limit only for something that is worth its size, and say in the commit what it gains.
set -euo pipefail
cd "$(dirname "$0")/.."
# The goal is 78000 on x86-64 and 61000 on 64-bit ARM, with everything in it (see docs/design.md). All parts are being made
# smaller, and these limits go down with every step.
case $(uname -sm) in
"Linux x86_64") limit=76000;;
"Linux aarch64") limit=59800;;
"Darwin arm64") limit=60900;;
*) echo "no limit for this system"; exit;;
esac
cargo build -q --release -p zmash-capi
library=${CARGO_TARGET_DIR:-target}/release/libzmash
size=$(if [ -f "$library.dylib" ]; then size -m "$library.dylib"; else size -A -d "$library.so"; fi |
	awk '/^\.(text|rodata|data\.rel\.ro) / { s += $2 }  /Section __(text|const):/ { s += $3 }  END { print s }')
echo "$size bytes of code and read-only data, limit $limit"
[ "$size" -le "$limit" ]
