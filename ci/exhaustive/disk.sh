#!/usr/bin/env bash
# disk.sh [FOLDER...] - tests the library with the files in these folders (default: /usr /opt), in random order, until MINUTES are over
#   (default: 5). tests/all/disk.rs says what it does with them. SEED decides about the order and everything else.
#   A file that something goes wrong with is copied to the folder KEEP. Together with the SEED, it is enough to repeat that.
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -gt 0 ] || set -- /usr /opt
mkdir -p "${CARGO_TARGET_DIR:-target}/tmp"; tmp=$(cd "${CARGO_TARGET_DIR:-target}/tmp" && pwd) # where the tests write, too
rm -f "$tmp"/disk.*.count
list=$tmp/disk.list
find "$@" -xdev -type f -readable -size +0 2>/dev/null | LC_ALL=C sort |
	python3 -c 'import random, sys; x = list(sys.stdin.buffer); random.Random(int(sys.argv[1])).shuffle(x); sys.stdout.buffer.writelines(x)' "${SEED:-1}" |
	iconv -c -t UTF-8 >"$list" || true # find complains about folders that it may not read
echo "$(wc -l <"$list") files"

code=0; FILES=$list MINUTES=${MINUTES:-5} cargo test --release --test all disk::disk -- --exact --ignored --nocapture 2>&1 |
	tee "$tmp/disk.log" | sed -u 's/ Again: SEED=.*//' || code=$? # That command would need the whole list.
{ cat "$tmp"/disk.*.count 2>/dev/null || true; } | awk -v all="$(wc -l <"$list")" '{ for (i = 1; i <= 6; i++) n[i] += $i } END {
	if (!n[1]) print "None of the files has been tested."
	else printf "Did: %d of %d files, %.1f GB; in them %d compressed streams that are fine, %d larger ones, %d places that only look like one, and %d damaged streams\n",
		n[1], all, n[2] / 1e9, n[3], n[4], n[5], n[6] }'
[ $code = 0 ] || sed -n 's/.*in disk::disk, case \([0-9]*\)\..*/\1/p' "$tmp/disk.log" | sort -un | while read -r case; do
	file=$(sed -n "$((case + 1))p" "$list")
	[ -z "${KEEP:-}" ] || cp "$file" "$KEEP/"
	echo "Again: SEED=${SEED:-1} ci/exhaustive/disk.sh '$file'"
done
exit $code
