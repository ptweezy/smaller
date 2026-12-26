#!/usr/bin/env bash
# functions.sh HEADER - prints the names of all functions in zmash.h, each as F(name), for tests/header.c
set -euo pipefail
[ $# = 1 ] || { sed -n '2s/^# \{0,1\}//p' "$0"; exit 2; }
grep -oE '\bzmash_[a-z0-9_]+\(' "$1" | sort -u | sed 's/\(.*\)(/F(\1)/'
