#!/usr/bin/env bash
# container.sh IMAGE - tests the package and runs all tests in Rust in a Docker container with another Linux distribution, with
#   its own compiler, C library and zlib. For example: container.sh docker.io/library/debian:13
# The container only gets copies of the files that it needs, and has no other rights.
# The library and the tests are the same in all of them. So only two do everything, one for each C library, and the others a tenth
# of the cases of each test, always the same ones. SHARE=0/1 does everything in any of them.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,3s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
image=$1
case $image in *alpine* | *musl* | *chimera*) libc=musl;; *) libc=gnu;; esac
case $image in *centos:6 | *alpine:3.6) tests=;; *) tests=1;; esac # Rust's standard library needs glibc 2.17 or musl 1.1.24.
target=$(uname -m)-unknown-linux-$libc
mkdir -p target; exec 9>target/lock; flock 9 # Several containers can run at once, but only the first one builds.
REUSE=1 ci/package.sh "$target" >/dev/null
[ -z "$tests" ] || [ -d "target/tests/$target" ] || ci/systems/build-tests.sh "$target"
exec 9>&-
case $image in *debian:13 | *alpine:latest) part=;; *) part=$(($(cksum <<<"$image" | cut -d' ' -f1) % 10))/10;; esac
part=${SHARE:-$part} cpu=$(lscpu | sed -n 's/^Model name: *//p' | sed 1q)
ci/systems/in-container.sh "$image" "ci/systems/distribution.sh && ${part:+SHARE=$part} CPU='$cpu' ci/systems/inside.sh native $target" \
	${tests:+"target/tests/$target"} || {
	code=$?
	[ $code != 75 ] || ci/tested.sh "$target" untested "$image" "the image or its packages could not be downloaded"
	exit $code
}
