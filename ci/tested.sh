#!/usr/bin/env bash
# tested.sh TARGET native|emulated WHAT [WHERE] - remembers that something was tested and passed, for the list of platforms
#   native    on a real CPU of this kind, also in a virtual machine
#   WHAT      package: the packed library, with programs in C. all tests: the tests in Rust. Or a few words of your own.
#   WHERE     the system and the CPU, such as "FreeBSD 15.0, AMD EPYC 7763"
# It adds a line to a file in $TESTED (target/tested), which the workflows save as an artifact with a name like tested-*.
set -euo pipefail
[ $# -ge 3 ] || { sed -n '2,6s/^# \{0,1\}//p' "$0"; exit 2; }
case $2 in native | emulated) ;; *) echo "tested.sh: native or emulated?" >&2; exit 2;; esac
cd "$(dirname "$0")/.."
to=${TESTED:-target/tested}; mkdir -p "$to"
text() { local t=${1//\\/\\\\}; printf '"%s"' "${t//\"/\\\"}"; }
printf '{"target": %s, "how": %s, "what": %s, "where": %s}\n' "$(text "$1")" "$(text "$2")" "$(text "$3")" "$(text "${4:-}")" >>"$to/$1.jsonl"
