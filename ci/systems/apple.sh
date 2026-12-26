#!/usr/bin/env bash
# apple.sh TARGET - runs the tests in Rust on a Mac, as programs for one of Apple's platforms, and once more with the shared library
#   from its package. Those for macOS and Catalyst just run, x86-64 on ARM64 with Rosetta. Those for a simulator (*-sim,
#   x86_64-apple-ios and x86_64-apple-tvos) run in the oldest and in the newest one that is installed.
# With Rosetta, in simulators, with the shared library, and with Catalyst on Intel's CPUs, it is the same code and the same CPU as
# somewhere else. So there, each test does a tenth of its work, each time another one, and those with more than 4 GB are left out:
# they take minutes on GitHub's Macs. That is what "most tests" means.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,7s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
target=$1 mac="macOS $(sw_vers -productVersion)" cpu=$(sysctl -n machdep.cpu.brand_string) how=native
[ "$target" = "${target#x86_64}" ] || [ "$(uname -m)" = x86_64 ] || how=emulated

simulators() { # SYSTEM: the IDs and versions of the oldest and the newest one
	xcrun simctl list devices available -j | python3 -c '
import json, re, sys
found = []
for runtime, devices in json.load(sys.stdin)["devices"].items():
    m = re.search(r"\.([A-Za-z]+)-([\d-]+)$", runtime)
    if m and m[1] == sys.argv[1] and devices:
        found.append(([int(n) for n in m[2].split("-")], devices[0]["udid"], m[2].replace("-", ".")))
found.sort()
for _, id, version in found[:1] + found[1:][-1:]:
    print(id, version)' "$1"
}

# Rustup has the standard library for the most common platforms. For the others, it is built from its source (component rust-src).
std=(-Z build-std=std,test)
if rustup target list | cut -d' ' -f1 | grep -x "$target" >/dev/null; then std=(); rustup target add "$target"; fi
runner=CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$target")_RUNNER
# Tests need panics that unwind. Cargo knows that, but not for a standard library that it has to build.
# Unit tests depend on the CPU, not on the system, so they don't run in simulators, with Catalyst or for the shared library.
cargo_test() { # [OPTION...]
	local which=(--test all); [ -n "${LIBRARY:-}" ] || case $target in *-apple-darwin) which+=(--lib);; esac
	CARGO_PROFILE_RELEASE_PANIC=unwind RUSTC_BOOTSTRAP=1 \
		cargo test -q --release --target "$target" ${std[@]+"${std[@]}"} "${which[@]}" -- "$@"
}

package=$(REUSE=1 ci/package.sh "$target") work=$PWD/target/systems/$target
rm -rf "$work"; mkdir -p "$work"; tar -C "$work" -xzf "$package"
library=$(echo "$work"/*/lib/libzmash.dylib); [ -f "$library" ] || library=

tests() { # WHERE WHAT [PACKAGE]
	local what=$2
	if [ -n "${SHARE:-}" ]; then what="$what (1/${SHARE#*/} of the cases)"; export SIMCTL_CHILD_SHARE=$SHARE; fi
	echo "== $target, $1: $what${SHARE:+ ($SHARE)}"
	case $what in most*) cargo_test --skip big::;; *) cargo_test;; esac
	ci/tested.sh "$target" $how "$what" "$1, $cpu" ${3:+"$3"}
}
share=${SHARE:-} number=$RANDOM
part() { export SHARE=${share:-$((number++ % 10))/10}; }
shared() { # WHERE
	[ -z "$library" ] || (
		part; export LIBRARY=$library SIMCTL_CHILD_LIBRARY=$library
		tests "$1" "most tests with the shared library" "$package"
	)
}
case $target in
*-ios-sim | x86_64-apple-ios) system=iOS;;
*-tvos-sim | x86_64-apple-tvos) system=tvOS;;
*-watchos-sim) system=watchOS;;
*-visionos-sim) system=xrOS;;
*)
	case $how-$target in
	emulated-* | *-x86_64-apple-ios-macabi) part; tests "$mac" "most tests";;
	*) tests "$mac" "all tests";;
	esac
	if [ $how = emulated ]; then
		# Rosetta only tells programs that it can do AVX2 if they are started like this, as some games are.
		export ROSETTA_ADVERTISE_AVX=1
		echo 'int main(void) { return !__builtin_cpu_supports("avx2"); }' | cc -arch x86_64 -xc - -o "$work/avx2"
		if "$work/avx2"; then part; tests "$mac" "most tests with AVX2"
		else ci/tested.sh "$target" untested "AVX2 with Rosetta" "this version doesn't have it"; fi
		unset ROSETTA_ADVERTISE_AVX
	fi
	shared "$mac"; exit;;
esac
found=$(simulators $system); [ -n "$found" ] || { echo "This Mac has no simulator for $system."; exit 1; }
while read -r id version; do
	export "$runner=xcrun simctl spawn --standalone $id"
	where="simulator of ${system/xrOS/visionOS} $version, $mac"
	part; tests "$where" "most tests" </dev/null
done <<<"$found"
shared "$where" # the newest one
