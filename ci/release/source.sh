#!/usr/bin/env bash
# source.sh OUTDIR - packs up the source of this commit in an archive, with a .json file like those of the packages.
#   GitHub makes such archives, too, but their bytes can change when GitHub changes something. This one stays as it is.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,3s/^# \{0,1\}//p' "$0"; exit 2; }
mkdir -p "$1"; out=$(cd "$1" && pwd)
cd "$(dirname "$0")/../.."
version=$(ci/release/version.py) name=$(ci/release/version.py --name)-$(ci/release/version.py)
git archive --format=tar --prefix="$name/" HEAD | gzip -9n >"$out/$name.tar.gz"
printf '{"target": "source", "version": "%s", "archive": "%s.tar.gz", "commit": "%s"}\n' "$version" "$name" "$(git rev-parse HEAD)" >"$out/$name.json"
echo "$out/$name.tar.gz"
