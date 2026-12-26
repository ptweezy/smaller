#!/bin/sh
# tested.sh TARGET native|emulated WHAT [WHERE [ARCHIVE]] - remembers that something was tested and passed, for the list of platforms
# tested.sh TARGET untested WHAT WHY - remembers that a release has to say that something wasn't tested this time
#   native    on a real CPU of this kind, also in a virtual machine
#   WHAT      package: the packed library, with programs in C. all tests: the tests in Rust. Or a few words of your own.
#   WHERE     the system and the CPU, such as "FreeBSD 15.0, AMD EPYC 7763"
#   ARCHIVE   the package that was tested. Its checksum is written down, so that a release can tell whether it has the same one.
# It adds a line to a file in $TESTED (target/tested), which the workflows save as an artifact with a name like tested-*.
# Only call it after something has passed. It is for sh and not for bash, because some systems have nothing else.
set -eu
[ $# -ge 3 ] || { sed -n '2,8s/^# \{0,1\}//p' "$0"; exit 2; }
case $2 in native | emulated | untested) ;; *) echo "tested.sh: native, emulated or untested?" >&2; exit 2;; esac
sum=
if [ -n "${5:-}" ]; then
	[ -f "$5" ] || { echo "tested.sh: there is no $5" >&2; exit 2; }
	for tool in sha256sum "shasum -a 256" "sha256 -q" "digest -a sha256" "openssl dgst -sha256 -r"; do
		sum=$($tool "$5" 2>/dev/null | sed -n 's/^\([0-9a-f]\{64\}\)\( .*\)\{0,1\}$/\1/p') || sum=
		[ -z "$sum" ] || break
	done
	[ -n "$sum" ] || echo "tested.sh: nothing here can compute a SHA-256 checksum, so the notes of a release can't say that this was its file" >&2
fi
case ${TESTED:-} in '') cd "$(dirname "$0")/.."; TESTED=target/tested;; esac
mkdir -p "$TESTED"
text() { printf '"%s"' "$(printf %s "$1" | tr -d '[:cntrl:]' | sed 's/[\\"]/\\&/g')"; }
printf '{"target": %s, "how": "%s", "what": %s, "where": %s%s}\n' \
	"$(text "$1")" "$2" "$(text "$3")" "$(text "${4:-}")" "${sum:+, \"sha256\": \"$sum\"}" >>"$TESTED/$1.jsonl"
