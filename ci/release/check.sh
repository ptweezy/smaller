#!/usr/bin/env bash
# check.sh [TAG] - whether this commit can be released with this tag: all versions agree, CHANGELOG.md has something about this
#   one, and the commit is on the main branch. Without a tag, for a rehearsal, it only says what would be in the way.
set -euo pipefail
cd "$(dirname "$0")/../.."
tag=${1:-} main=origin/main
version=$(ci/release/version.py --check)
wrong=$(ci/release/version.py --check "${tag:-v$version}" 2>&1 >/dev/null) || true
git merge-base --is-ancestor HEAD "$main" || wrong+=${wrong:+$'\n'}"This commit isn't on the main branch."
if [ -z "$wrong" ]; then
	echo "This commit can be released as version $version."
elif [ -z "$tag" ]; then
	echo "This is a rehearsal for version $version. Before it can be released:"; echo; echo "- ${wrong//$'\n'/$'\n'- }"
else
	echo "$tag can't be released: $wrong" >&2; exit 1
fi
