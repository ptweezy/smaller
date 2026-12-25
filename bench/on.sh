#!/usr/bin/env bash
# on.sh HOST[,HOST...] [-s] COMMAND - runs a shell command in a copy of this checkout on other machines, waits, and shows the output.
# -s shares the machine with other such work (builds, tests). Without it, the machine is ours alone (for everything that measures time).
# Example: on.sh HOST1,HOST2 -s 'cargo test --release'
set -u
R=$(cd "$(dirname "$0")/.." && pwd); hosts=$1; shift; s=; [ "$1" = -s ] && { s=-s; shift; }
# If a job has failed right away, start only names it in its messages.
ids=
for h in ${hosts//,/ }; do
	m=$(~/bin/bench-job start "$h" $s --copy "$R" "$(basename "$R")${s:+-build}: ${WHAT:-build, test or timing}, ~2 min" -- "export PATH=\$HOME/.cargo/bin:\$PATH; $*" 2>&1)
	id=$(grep -oE "$h/[A-Za-z0-9._-]+\.[0-9]{4}-[0-9]{6}" <<<"$m" | head -1); [ -n "$id" ] && ids="$ids $id" || echo "$m"
done
[ -n "$ids" ] && ~/bin/bench-job wait $ids -n "${LINES_:-60}"
