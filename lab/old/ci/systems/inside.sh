#!/bin/sh
# inside.sh native|emulated TARGET... - tests what is there for these platforms on the computer where they run, with its own C
#   compiler: the packages in target/packages, and the tests in Rust that build-tests.sh has left in target/tests.
#   native means that this computer has a real CPU, also if it is a virtual machine.
#   CC, CFLAGS  the compiler, and flags for all C programs and for linking
#   ROUNDS      how much portable.c does (the usual number is in test-package.sh)
#   SHARE       how much of their work the tests in Rust do. 3/41: part 3 of 41, which has one of 41 cases of each test.
#   SEEDS       how many random cases the unit tests have
#   ZLIB        a zlib for them to compare with. Without it, the system's is used.
#   CPU         what to write down as the name of the CPU, for systems that don't know it, such as many containers on ARM
set -eu
[ $# -ge 2 ] || { sed -n '2,11s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
how=$1; shift
through= all="all tests"
# Unit tests depend on the CPU, not on the system. So they only run where the others do all of their work, and, with fewer cases, on
# one system for each kind of CPU that is emulated, if nobody has a real one. (On Haiku, they would take 7 minutes.)
units() { # TARGET: whether they run
	case $how-$(uname -s)-$1 in
	native-Haiku-* | emulated-*-aarch64-*) false;;
	native-*) [ "${SHARE:-0/1}" = 0/1 ];;
	*) [ "$(uname -s)" = FreeBSD ];;
	esac
}
case $(uname -s) in
GNU) # The tests with more than 4 GB are too much for Hurd. It only uses one CPU, so the others also do less there.
	all="most tests" SHARE=${SHARE:-$(($(date +%s) % 11))/11}; export SHARE;;
Haiku | OpenBSD) all="most tests";; # They need up to half an hour for those with more than 4 GB, nearly all of it in the system.
esac
if [ "$how" = emulated ]; then
	through="-e env" # so that test-package.sh writes this down
	# It is much slower. So the tests only do a part of their work, each time another one.
	: "${ROUNDS:=50}" "${SHARE:=$(($(date +%s) % 41))/41}" "${SEEDS:=21}" "${PATIENCE:=1000}"; export SHARE SEEDS PATIENCE
	[ "$(uname -s)" != NetBSD ] || all="most tests" # It needs a lot longer than others for those with more than 4 GB.
fi
tests() { # PROGRAM TARGET WHAT [PACKAGE]: runs the tests in Rust, and makes a note of it. "Most tests" are those below 4 GB.
	what=$3; [ -z "${SHARE:-}" ] || what="$what (1/${SHARE#*/} of the cases)"
	echo "$2: $what${SHARE:+ ($SHARE)}"
	case $what in most*) "$1" --skip big::;; *) "$1";; esac
	ci/tested.sh "$2" "$how" "$what" "$where" ${4:+"$4"}
}

# This system, and its CPU
first() { "$@" 2>/dev/null | sed -n '/./{p;q;}'; }
case $(uname -s) in
Linux | GNU)
	if [ -f /etc/os-release ]; then system=$(. /etc/os-release && echo "$PRETTY_NAME"); else system=$(first cat /etc/*-release); fi
	: "${system:=$(uname -sr)}";;
SunOS) system=$(first sed 's/^ *//' /etc/release);;
Haiku) system="Haiku $(uname -v | cut -d' ' -f1)";;
Darwin) system="macOS $(sw_vers -productVersion)";;
*) system=$(uname -sr);;
esac
cpu=${CPU:-$(first sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo)}
[ -n "$cpu" ] || cpu=$(lscpu 2>/dev/null | sed -n 's/^Model name: *\([^- ].*\)/\1/p' | sed 1q)
[ -n "$cpu" ] || cpu=$(first sysctl -n machdep.cpu.brand_string)
[ -n "$cpu" ] || cpu=$(first sysctl -n hw.model)
[ -n "$cpu" ] || cpu=$(psrinfo -pv 2>/dev/null | sed -n '3s/^[[:space:]]*//p')
[ -n "$cpu" ] || cpu=$(sysinfo -cpu 2>/dev/null | sed -n 's/^CPU #0: "\(.*\)".*/\1/p')
[ -n "$cpu" ] || cpu=$(uname -m)
where="$system, $cpu"
echo "This is $where."
for d in /opt/gcc-*/bin; do [ ! -d "$d" ] || PATH=$PATH:$d; done # That is where illumos has its compilers.
cc=${CC:-cc}; command -v ${cc%% *} >/dev/null || cc=gcc; export CC="$cc"
echo "$cc: $(first $cc --version)"

flags=${CFLAGS:-} zlib=${ZLIB:-}
for target; do
	folders="/lib /usr/lib" CFLAGS=$flags
	case $target in
	x86_64*) CFLAGS="$flags -m64";;
	i?86*) CFLAGS="$flags -m32" folders="/usr/lib32 /usr/lib/i386 /lib /usr/lib";;
	esac
	export CFLAGS
	for package in target/packages/zmash-*[0-9]-"$target".tar.gz; do
		[ -f "$package" ] || continue
		TESTED=target/tested ci/test-package.sh ${ROUNDS:+-n "$ROUNDS"} $through -w "$where" "$package"
	done

	[ -d "target/tests/$target" ] || continue
	# The tests find libz.so.1 themselves. Some BSDs have other numbers.
	ZLIB=$zlib
	for d in $folders; do
		for z in "$d"/libz.so.[2-9]*; do [ -n "$ZLIB" ] || [ ! -f "$z" ] || ZLIB=$z; done
	done
	if [ -n "$ZLIB" ]; then export ZLIB; echo "zlib: $ZLIB"; else unset ZLIB; fi
	for test in target/tests/"$target"/*/; do (
		cd "$test"
		case $system in Chimera*) sed 's/^-lgcc_s$/-lunwind/' args >a && mv a args;; esac # It has LLVM's library for panics.
		$cc $CFLAGS @args -o test
	); done
	if units "$target"; then for test in target/tests/"$target"/*/test; do case $test in */all/test) ;; *) "$test";; esac; done; fi
	tests "target/tests/$target/all/test" "$target" "$all"

	# The same tests again, with the library from the package instead of the one that was compiled into them. It is the same code, so
	# one of 11 cases is enough.
	library=$(ls target/test-package/*/zmash-*[0-9]-"$target"/lib/libzmash.so 2>/dev/null) || library=
	[ -z "$library" ] || (
		LIBRARY=$PWD/$library SHARE=${SHARE:-$(($(date +%s) % 11))/11}; export LIBRARY SHARE
		tests "target/tests/$target/all/test" "$target" "most tests with the shared library" "$(ls target/packages/zmash-*[0-9]-"$target".tar.gz)"
	)
done
