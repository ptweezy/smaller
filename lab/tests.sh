#!/usr/bin/env bash
# tests.sh - times versions of the fast finder on this CPU, then the tests of what they have changed
set -uo pipefail; bad=0
t() { echo "== $*"; s=$SECONDS; "$@" 2>&1 | tail -n 12; c=${PIPESTATUS[0]}; [ $c = 0 ] || bad=1; echo "== exit code $c after $((SECONDS - s)) s"; }
t cargo test --lib
t cargo test --release --test all
EXACT=1 t cargo test --release --test all sizes_before
python3 lab/chain.py "j e8 one lists pub" 10 8 1,2,3 "256"
exit $bad
