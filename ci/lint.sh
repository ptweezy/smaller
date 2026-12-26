#!/usr/bin/env bash
# lint.sh - looks for mistakes in the workflows and shell scripts of this repository, without running them: with actionlint, with
#   zizmor, which knows how workflows get attacked, and with shellcheck. GitHub's machines have shellcheck, and there this
#   installs the other two. On your own computer, all three have to be there already.
set -euo pipefail
cd "$(dirname "$0")/.."
get() { # NAME URL SHA256
	! command -v "$1" >/dev/null || return 0
	[ -n "${GITHUB_ACTIONS:-}" ] || { echo "lint.sh needs $1: ${2%%/releases/*}" >&2; exit 1; }
	local to=$RUNNER_TEMP/lint
	mkdir -p "$to"
	curl -sSfL --retry 5 --retry-all-errors -o "$to/$1.tar.gz" "$2"
	sha256sum -c --quiet <<<"$3  $to/$1.tar.gz"
	tar -C "$to" -xzf "$to/$1.tar.gz"
	export PATH=$to:$PATH
}
get actionlint https://github.com/rhysd/actionlint/releases/download/v1.7.12/actionlint_1.7.12_linux_amd64.tar.gz \
	8aca8db96f1b94770f1b0d72b6dddcb1ebb8123cb3712530b08cc387b349a3d8
get zizmor https://github.com/zizmorcore/zizmor/releases/download/v1.33.1/zizmor-x86_64-unknown-linux-gnu.tar.gz \
	3e6a301c7a820a2501915f5a9de8c0486da82bdec7965f068477538a98743d43
get shellcheck https://github.com/koalaman/shellcheck/releases ''

code=0
# Our scripts do some things on purpose that are mistakes in others: "x= y=1" if x is empty (SC1007), lists that get split into
# words (SC2046, SC2048, SC2054, SC2191, SC2206), variables that nobody needs, or that come from or go to another file (SC2034,
# SC2154), and ls for files whose names we have chosen (SC2010, SC2011). actionlint also uses shellcheck, for what is in workflows.
export SHELLCHECK_OPTS="-e SC1007,SC2010,SC2011,SC2034,SC2046,SC2048,SC2054,SC2154,SC2191,SC2206"
# This actionlint doesn't know two things yet that GitHub added in 2026: the key "cache-mode", and $/ for a workflow of the same
# commit. With ./ instead, it also compares the inputs of a workflow with those that it gets. So it looks at a copy.
copy=$(mktemp -d); trap 'rm -rf "$copy"' EXIT
mkdir "$copy/.git" "$copy/.github"; cp -R .github/workflows "$copy/.github/"
for f in "$copy"/.github/workflows/*.yml; do sed 's,uses: \$/,uses: ./,' "$f" >"$copy/x"; mv "$copy/x" "$f"; done
(cd "$copy" && actionlint -ignore 'unexpected key "cache-mode"') || code=1

zizmor --offline --no-progress --quiet .github/workflows || code=1

# A job that is started again uploads its artifact again. Without "overwrite", there are two with the same name then, and the jobs
# that need it can get the old one.
awk '
	function step_ends() {
		if (name != "" && !overwrite) { print file ": the artifact " name " needs \"overwrite: true\""; bad = 1 }
		upload = overwrite = 0; name = ""
	}
	/^ *- / { step_ends() }
	/uses: actions\/upload-artifact@/ { upload = 1; file = FILENAME }
	upload && match($0, /name: (packages|bundles|tested|performance|release)[^ ,}]*/) { name = substr($0, RSTART + 6, RLENGTH - 6) }
	upload && /overwrite: true/ { overwrite = 1 }
	END { step_ends(); exit bad }
' .github/workflows/*.yml || code=1

scripts=(); while read -r f; do [ ! -f "$f" ] || ! head -1 "$f" | grep -qE '^#!.*\b(ba)?sh\b' || scripts+=("$f"); done < <(git ls-files --cached --others --exclude-standard)
shellcheck -S warning "${scripts[@]}" || code=1

[ $code != 0 ] || echo "No mistakes in the workflows and ${#scripts[@]} shell scripts"
exit $code
