#!/usr/bin/env bash
# wasm.sh - builds the module of two versions, tests the new one, and times both
set -uo pipefail
rustup -q component add rust-src
(cd lab/old && ci/bundle-wasm.sh) 2>&1 | tail -n 3; echo "== old: exit code ${PIPESTATUS[0]}"
ci/bundle-wasm.sh 2>&1 | tail -n 3; echo "== new: exit code ${PIPESTATUS[0]}"
folder() { echo "$1"/target/package/zmash-*-js; }
ls -l "$(folder lab/old)/zmash.wasm" "$(folder .)/zmash.wasm"
for i in 1 2; do node lab/two.mjs "$(folder lab/old)" "$(folder .)" ~/bench-data/corpus/s1/*; done
wasm/test/test.sh 2>&1 | tail -n 40; echo "== tests: exit code ${PIPESTATUS[0]}"
