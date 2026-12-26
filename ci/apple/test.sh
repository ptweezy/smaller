#!/usr/bin/env bash
# test.sh [NAME...] - tests packages for Apple's systems on a Mac with Xcode. With no names, it takes all in target/packages.
#   macOS, Mac Catalyst and simulators   with test-package.sh, those for the other CPU with Rosetta if it is there
#   devices                              programs can be linked with them. Nothing here could run those.
#   xcframework                          in a Swift package, for all systems, and in a simulator
#   wasm                                 in Safari
set -euo pipefail
cd "$(dirname "$0")/../.."
. ci/bundles/functions.sh
cpu=$(sysctl -n machdep.cpu.brand_string) mac="macOS $(sw_vers -productVersion)" work=$PWD/target/test-apple
rm -rf "$work"; mkdir -p "$work"

simulator() { # SYSTEM: the ID and the version of the newest one that is installed
	xcrun simctl list devices available -j | python3 -c '
import json, re, sys
found = []
for runtime, devices in json.load(sys.stdin)["devices"].items():
    m = re.search(r"\.([A-Za-z]+)-([\d-]+)$", runtime)
    if m and m[1] == sys.argv[1] and devices:
        found.append(([int(n) for n in m[2].split("-")], devices[0]["udid"], m[2].replace("-", ".")))
print(*max(found)[1:])' "$1"
}
link() { # FOLDER: whether programs can be linked with the static and the shared library
	local library
	for library in "$1/lib/libzmash.a" "$1/lib/libzmash.dylib"; do
		[ ! -e "$library" ] || $CC -std=c99 -Wl,-fatal_warnings -I"$1/include" tests/capi.c "$library" -o "$work/linked"
	done
}
package() { # PLATFORM
	local archive folder sdk simulated='' how=native oldest triple id version where="$mac, $cpu"
	archive=$(archive "$1")
	tar -C "$work" -xzf "$archive"
	folder=$work/$(basename "$archive" .tar.gz)
	case $1 in
	*-ios-sim | x86_64-apple-ios) sdk=iphonesimulator simulated=iOS;;
	*-ios) sdk=iphoneos;;
	*-tvos-sim | x86_64-apple-tvos) sdk=appletvsimulator simulated=tvOS;;
	*-tvos) sdk=appletvos;;
	*-watchos-sim) sdk=watchsimulator simulated=watchOS;;
	*-watchos) sdk=watchos;;
	*-visionos-sim) sdk=xrsimulator simulated=xrOS;;
	*-visionos) sdk=xros;;
	*) sdk=macosx;;
	esac
	# Programs are made for the oldest system that the library says it is for. The linker warns if the library needs a newer one.
	oldest=$(otool -l "$folder/lib/libzmash.a" | awk '$1 == "minos" || $1 == "version" { print $2; exit }')
	triple=${1/aarch64/arm64}; triple=${triple/darwin/macosx}; triple=${triple/visionos/xros}
	case $triple in
	*-macabi) triple=${triple%-macabi}$oldest-macabi;;
	*) triple=${triple%-sim}$oldest${simulated:+-simulator};;
	esac
	export CC="xcrun --sdk $sdk clang -target $triple"
	export CMAKE_OSX_ARCHITECTURES=${triple%%-*} # which CMake would take from this Mac
	[ ! -e "$folder/lib/libzmash.dylib" ] || codesign --verify --strict "$folder/lib/libzmash.dylib"
	link "$folder"
	case $sdk in macosx | *simulator) ;; *) return;; esac
	[ "${1%%-*}" != arm64e ] || return 0 # macOS only runs its own programs for this.

	[ "$(uname -m)" = x86_64 ] || case $1 in x86_64*) how=emulated;; esac
	if [ -z "$simulated" ]; then
		HOW=$how ci/test-package.sh -w "$where" "$archive"
	else
		read -r id version <<<"$(simulator $simulated)"
		HOW=$how ci/test-package.sh -e "xcrun simctl spawn --standalone $id" -w "simulator of ${simulated/xrOS/visionOS} $version, $where" "$archive"
	fi
}

# The Swift package in swift/ uses the XCFramework like an app does.
checksum() {
	local swift; swift=$(swift package compute-checksum xcframework.zip)
	grep "\"checksum\": \"$swift\"" "$1"
}
cpus() { # whether Apple's own tool finds the CPUs in each library that its folder's name has, such as ios-arm64_x86_64-simulator
	local library folder found
	unzip -q xcframework.zip -d ../unpacked
	for library in ../unpacked/zmash.xcframework/*/libzmash.a; do
		folder=$(basename "$(dirname "$library")") found=$(xcrun lipo -archs "$library" | sed 's/ *$//' | tr ' ' _)
		case $folder- in *-"$found"-*) ;; *) echo "$folder has a library for $found"; return 1;; esac
	done
}
build() { # DESTINATION
	local settings=(CODE_SIGNING_ALLOWED=NO OTHER_LDFLAGS=-Wl,-fatal_warnings)
	# Rust has no platform for this simulator on Macs with an Intel CPU.
	[ "$1" != "visionOS Simulator" ] || settings+=(ARCHS=arm64)
	xcodebuild -quiet -scheme Test-Package -destination "generic/platform=$1" -derivedDataPath "$PWD/$1" "${settings[@]}" build
}
xcframework() {
	local archive system id version before=${#failed[@]}
	archive=$(archive xcframework)
	cp -R ci/apple/swift "$work/swift"; cp "$archive" "$work/swift/xcframework.zip"
	cd "$work/swift"
	try "xcframework: checksum for Package.swift" checksum "${archive%.zip}.json"
	try "xcframework: the CPUs of its libraries" cpus
	try "xcframework: Swift on macOS" swift run -q program
	for system in macOS "macOS,variant=Mac Catalyst" iOS "iOS Simulator" tvOS "tvOS Simulator" watchOS "watchOS Simulator" visionOS "visionOS Simulator"; do
		case $(uname -m)-$system in
		x86_64-visionOS*) skip "xcframework: Xcode for $system" "Xcode only has it on Macs with an ARM CPU";;
		*) try "xcframework: Xcode for $system" build "$system";;
		esac
	done
	for system in iOS tvOS watchOS xrOS; do
		if [ $system-"$(uname -m)" = xrOS-x86_64 ]; then skip "xcframework: Swift in the simulator of visionOS" "this Mac can't run it"; continue; fi
		read -r id version <<<"$(simulator $system)"
		system=${system/xrOS/visionOS}
		try "xcframework: Swift in the simulator of $system $version" \
			xcrun simctl spawn --standalone "$id" "$(find "$PWD/$system Simulator/Build/Products" -name program -type f | head -1)"
	done
	cd "$OLDPWD"
	[ ${#failed[@]} -gt "$before" ] || ci/tested.sh xcframework native "Swift package" "$mac, $cpu" "$archive"
}
for name in $(names "$@"); do
	case $name in
	armv7s-apple-* | i[36]86-apple-*) skip "$name" "Xcode doesn't make programs for this CPU any more";;
	x86_64-apple-*) try "$name" package "$name";;
	arm64e-apple-* | *-apple-ios | *-apple-tvos | *-apple-watchos | *-apple-visionos) try "$name, only linked" package "$name";;
	aarch64-apple-* | x86_64h-apple-*)
		case $(uname -m)-$name in
		arm64-aarch64-* | x86_64-x86_64h-*) try "$name" package "$name";;
		*) skip "$name" "this Mac can't run its programs";; # not even with Rosetta
		esac;;
	xcframework) xcframework;;
	wasm) try "JavaScript in Safari" wasm/test/test.sh;;
	*) [ $# = 0 ] || try "$name, which isn't for a Mac" false;;
	esac
done
finish "$mac, $cpu"
