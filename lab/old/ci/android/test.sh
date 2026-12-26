#!/usr/bin/env bash
# test.sh [NAME...] - tests the package for Android in target/packages in the way that Gradle uses it: Google's tool Prefab makes
#   files for CMake and ndk-build out of it. With both of them, this builds tests/capi.c and tests/portable.c for all CPUs, with the
#   shared and with the static library. Linux can also run the static programs for x86, because Android's C library is in them.
# It is for GitHub's machines, which have the NDK, and downloads Prefab.
set -euo pipefail
cd "$(dirname "$0")/../.."
. ci/bundles/functions.sh
[ -z "${*#android}" ] || { echo "This only tests android, not $*"; exit 1; }
work=$PWD/target/test-android ndk=${ANDROID_NDK_LATEST_HOME:?} cpu=$(sed -n 's/^model name[^:]*: *//p' /proc/cpuinfo | head -1)
revision=$(sed -n 's/^Pkg.Revision *= *//p' "$ndk/source.properties")
readelf=$(echo "$ndk"/toolchains/llvm/prebuilt/*/bin/llvm-readelf)
rm -rf "$work"; mkdir -p "$work/aar"
archive=$(archive android)
(cd "$work/aar" && unzip -q "$archive")

prefab() { # ABI API cmake|ndk-build
	java -jar "$work/prefab.jar" --platform android --abi "$1" --os-version "$2" --stl none --ndk-version "${revision%%.*}" \
		--build-system "$3" --output "$work/$1-$3" "$work/aar/prefab"
}
with_cmake() { # ABI API
	prefab "$1" "$2" cmake
	cmake -S ci/android -B "$work/$1" -DCMAKE_TOOLCHAIN_FILE="$ndk/build/cmake/android.toolchain.cmake" -DANDROID_ABI="$1" \
		-DANDROID_PLATFORM="$2" -DANDROID_STL=none -DCMAKE_FIND_ROOT_PATH="$work/$1-cmake" -DCMAKE_BUILD_TYPE=Release
	cmake --build "$work/$1"
	check "$1" "$work/$1"
}
with_ndk_build() { # ABI API
	prefab "$1" "$2" ndk-build
	NDK_MODULE_PATH=$work/$1-ndk-build "$ndk/ndk-build" -C ci/android ABI="$1" API="$2" NDK_OUT="$work/$1-obj" NDK_LIBS_OUT="$work/$1-libs"
	check "$1" "$work/$1-libs/$1"
}
check() { # ABI FOLDER: whether the programs are what they should be, and work
	"$readelf" -d "$2/capi-zmash" | grep '(NEEDED).*\[libzmash\.so\]'
	if "$readelf" -d "$2/capi-zmash_static" | grep '(NEEDED)'; then return 1; fi
	case $1 in x86*) "$2/capi-zmash_static"; "$2/portable-zmash_static" 500;; esac
}
pages() { # Newer phones have pages with 16 KB of memory. For 32-bit CPUs, there are only 4 KB.
	local library aligned
	for library in "$work"/aar/prefab/modules/zmash/libs/android.*64*/libzmash.so; do
		aligned=$("$readelf" -lW "$library" | awk '$1 == "LOAD" { print $NF }' | sort -u)
		echo "$library: $aligned"
		[ "$aligned" = 0x4000 ]
	done
}
try "Prefab can be downloaded" download https://dl.google.com/android/maven2/com/google/prefab/cli/2.1.0/cli-2.1.0-all.jar \
	e219c8cd6bfd9ff71503a57c6af34b9ba060f03525cc3e58330dee53245a5ed6 "$work/prefab.jar"
try "pages of 16 KB" pages
for abi in arm64-v8a armeabi-v7a riscv64 x86 x86_64; do
	api=21; [ $abi != riscv64 ] || api=35
	try "$abi with CMake" with_cmake $abi $api
	try "$abi with ndk-build" with_ndk_build $abi $api
done
finish "The package for Android with NDK $revision" # and exit if something has failed
ci/tested.sh android native "static library in programs for x86-64 and x86" "Linux, $cpu" "$archive"
