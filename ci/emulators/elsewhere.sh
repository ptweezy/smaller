#!/usr/bin/env bash
# elsewhere.sh PLACE PROGRAM [ARG...] - runs a program of this computer in another place, with the environment variables of the tests
#   gvisor    Google's sandbox, which has its own kernel (https://gvisor.dev). It needs sudo.
#   nothing   a system without folders like /lib and /usr, as NixOS and Guix are. The C library lies beside the program.
#   IMAGE     a container of Docker, such as docker.io/library/debian:8
set -euo pipefail
[ $# -ge 2 ] || { sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2; }
place=$1; shift
vars=()
for v in SHARE ZLIB JOBS RUST_TEST_THREADS LIBRARY LD_LIBRARY_PATH; do [ -z "${!v+x}" ] || vars+=("$v=${!v}"); done

case $place in
gvisor)
	# It makes itself the owner of the file that the output goes to, so this isn't the log.
	sudo "$(command -v runsc)" --network=none --ignore-cgroups "do" env "${vars[@]}" "$@" 2>&1 | cat;;
nothing)
	program=$(realpath "$1"); shift
	store=$(mktemp -d); trap 'rm -rf "$store"' EXIT
	# The C library is in a folder with a name that nobody expects. Everything else is where it is here.
	mapfile -t files < <(ldd "$program" | grep -o '/[^ ]*')
	cp -L "${files[@]}" "$store"
	loader=$(cd "$store" && echo ld-*)
	bwrap --unshare-all --ro-bind "$store" /store --ro-bind "$PWD/target" "$PWD/target" --tmpfs /tmp --proc /proc --dev /dev \
		"/store/$loader" --library-path "/store${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$program" "$@";;
*)
	for wait in 10 60 0; do # The first program there gets the container.
		docker image inspect "$place" >/dev/null 2>&1 || timeout 100 docker pull -q "$place" >/dev/null || { sleep $wait; continue; }
		break
	done
	exec docker run --rm --network=none "${vars[@]/#/--env=}" -v "$PWD:$PWD" -w "$PWD" "$place" "$@";;
esac
