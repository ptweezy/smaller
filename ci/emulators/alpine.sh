#!/usr/bin/env bash
# alpine.sh start CPU... - gets the C library of Alpine Linux, which is musl, for these CPUs (with Docker's names for them, such as
#   s390x), so that programs can load it, and our shared library, with "qemu-s390x -L target/emulators/alpine/s390x"
set -euo pipefail
[ $# -ge 2 ] && [ "$1" = start ] || { sed -n '2,3s/^# \{0,1\}//p' "$0"; exit 2; }
image=docker.io/library/alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2
for cpu in "${@:2}"; do
	to=$(cd "$(dirname "$0")/../.." && pwd)/target/emulators/alpine/$cpu
	mkdir -p "$to"
	container=$(docker create --platform "linux/$cpu" "$image")
	docker cp "$container:/lib" "$to/"
	docker rm "$container" >/dev/null
	ls "$to"/lib/ld-musl-*
done
