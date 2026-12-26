#!/usr/bin/env bash
# termux.sh start            starts a container with Termux: Android's own C library and dynamic linker, on this computer's kernel
#                            and CPU (https://github.com/termux/termux-docker)
# termux.sh cc [ARG...]      its C compiler
# termux.sh run PROGRAM ...  runs a program there, with the environment variables of the tests
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2; }
what=$1; shift
bin=/data/data/com.termux/files/usr/bin

case $what in
start)
	case $(uname -m) in x86_64) tag=x86_64;; aarch64) tag=aarch64;; *) echo "termux.sh: no container for this CPU" >&2; exit 1;; esac
	docker rm -f termux >/dev/null 2>&1 || true
	# Everything that it gets to see is where it is here: this checkout, and what rustc gives to a linker.
	root=$(cd "$(dirname "$0")/../.." && pwd) rust=$(rustc --print sysroot)
	# The newest one, because Termux only offers the newest version of each package, and they have to fit together.
	docker run -d --name termux -v "$root:$root" -v "$rust:$rust:ro" -v /tmp:/tmp "docker.io/termux/termux-docker:$tag" sleep infinity
	docker exec --user system termux "$bin/bash" -lc 'pkg update -y && pkg install -y clang';;
cc)
	exec docker exec --user 0 -w "$PWD" termux "$bin/clang" "$@";;
run)
	vars=()
	for v in SHARE ZLIB JOBS RUST_TEST_THREADS LIBRARY LD_LIBRARY_PATH; do [ -z "${!v+x}" ] || vars+=("--env=$v=${!v}"); done
	exec docker exec "${vars[@]}" -w "$PWD" termux "$@";;
*) echo "termux.sh: what is $what?" >&2; exit 2;;
esac
