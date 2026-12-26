# shellcheck shell=bash
# For the scripts that test packages and bundles. They take the names of what to test: platforms, xcframework, android or wasm.
# Without any, they test everything in target/packages that they can.

names() { # [NAME...]
	if [ $# -gt 0 ]; then printf '%s\n' "$@"; else sed -n 's/^ "target": "\(.*\)",$/\1/p' target/packages/*.json; fi
}
archive() { # NAME: the file with it
	local about; about=$(grep -lF "\"target\": \"$1\"," target/packages/*.json) || { echo "target/packages has nothing for $1" >&2; return 1; }
	echo "$PWD/target/packages/$(sed -n 's/^ "archive": "\(.*\)",$/\1/p' "$about")"
}
# Downloads a file and makes sure that it is the right one.
download() { # ADDRESS SHA-256 FILE
	curl -fsSL --retry 5 --retry-all-errors -o "$3" "$1"
	sha256sum -c --quiet <<<"$2  $3"
}

# With these, a script goes on when something fails. At the end, it shows a table, also on the run's page on GitHub.
rows=() passed=0 failed=()
try() { # WHAT COMMAND...
	local code
	echo "== $1"
	set +e; (set -e; "${@:2}"); code=$?; set -e
	if [ $code = 0 ]; then rows+=("| $1 | ok |"); passed=$((passed + 1)); else rows+=("| $1 | **failed** |") failed+=("$1"); fi
}
skip() { rows+=("| $1 | not tested: $2 |"); } # WHAT WHY
finish() { # WHERE
	printf '%s\n' "" "**$1**: $passed tests passed, ${#failed[@]} failed." "" "| Test | |" "|---|---|" ${rows[@]+"${rows[@]}"} "" | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
	[ ${#failed[@]} = 0 ] || { printf 'FAILED: %s\n' "${failed[@]}"; echo "To repeat it: $0 NAME"; exit 1; }
	[ $passed -gt 0 ] || { echo "FAILED: nothing was tested"; exit 1; }
}
