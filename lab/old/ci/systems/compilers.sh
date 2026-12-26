#!/usr/bin/env bash
# compilers.sh COMPILER - tries the header and the static library with a C compiler, and with the C++ compiler that belongs to it:
#   gcc-4.8, clang-18, tcc or pcc, in a container with a release of Ubuntu that has it, or zig. try-compilers.sh says what it does.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,3s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
case $1 in
gcc-4.[4678] | clang-3.[568]) ubuntu=14.04;;
gcc-4.9 | clang-3.7) ubuntu=16.04;;
gcc-[5-8] | clang-3.9 | clang-[4-9]* | clang-10) ubuntu=18.04;;
gcc-9 | gcc-1[0-2] | clang-1[1-5] | pcc) ubuntu=22.04;;
clang-16) ubuntu=24.04;;
gcc-1[3-6] | clang-1[7-9] | clang-2[0-2] | tcc) ubuntu=26.04;;
gcc-* | clang-*) ubuntu=devel;; # what will be in the next release
zig) ubuntu=;;
*) echo "compilers.sh doesn't know where to find $1."; exit 2;;
esac
case $1 in
gcc-*) packages="$1 g++-${1#gcc-}" compilers=$packages;;
clang-*) packages=$1 compilers="$1 clang++-${1#clang-}";;
*) packages=$1 compilers=$1;;
esac
case $1 in
gcc-15 | clang-22) packages="$packages lld mold";; # with other linkers, too
pcc) packages="$packages gcc";; # It takes the assembler, the linker and a few files from there.
esac
mkdir -p target; exec 9>target/lock; flock 9 # Several of these can run at once, but only the first one builds.
package=$(REUSE=1 ci/package.sh "$(uname -m)-unknown-linux-gnu")
exec 9>&-
if [ -n "$ubuntu" ]; then
	ci/systems/in-container.sh "docker.io/library/ubuntu:$ubuntu" \
		"ci/systems/distribution.sh $packages libc6-dev && ci/systems/try-compilers.sh $package $compilers" || {
		code=$?
		[ $code != 75 ] || ci/tested.sh "$(uname -m)-unknown-linux-gnu" untested "$1" "the compiler could not be downloaded"
		exit $code
	}
	exit
fi
# Zig has Clang, its own linker, and the C libraries. Python's package index has a package with it.
python3 -m venv target/zig
target/zig/bin/pip install -q --only-binary :all: ziglang==0.17.1
zig="target/zig/bin/python -m ziglang" libc=$(uname -m)-linux
ci/systems/try-compilers.sh "$package" "$zig cc" "$zig c++" "$zig cc -target $libc-gnu.2.17" "$zig cc -target $libc-musl"
