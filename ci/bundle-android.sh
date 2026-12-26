#!/usr/bin/env bash
# bundle-android.sh [OUTDIR] - makes a package for Android's build tools: an AAR with Prefab, which Gradle gives to CMake and
#   ndk-build. It has the header, and the static and the shared library for all CPUs that Android runs on.
#   It makes zmash-VERSION-android.aar in OUTDIR (target/packages), out of the libraries that package.sh builds.
# https://google.github.io/prefab describes the format.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-target/packages}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
work=$PWD/target/package/android dir=$PWD/target/package/android/aar
rm -rf "$work"; mkdir -p "$dir/META-INF"

module() { # NAME LIBRARY: a library, and the name of its file without .a or .so
	mkdir -p "$dir/prefab/modules/$1/include"
	cp capi/include/zmash.h "$dir/prefab/modules/$1/include/"
	printf '{"export_libraries": [], "library_name": "%s", "android": {}}\n' "$2" >"$dir/prefab/modules/$1/module.json"
}
add() { # NAME FILE ABI API: the file for a CPU, and the oldest version of Android that has it
	local libs=$dir/prefab/modules/$1/libs/android.$3 static=false
	mkdir -p "$libs"; cp "$2" "$libs/"
	case $2 in *.a) static=true;; esac
	# No NDK was needed to build it, and it works with all of them.
	printf '{"abi": "%s", "api": %s, "ndk": 21, "stl": "none", "static": %s}\n' "$3" "$4" $static >"$libs/abi.json"
}
module zmash libzmash
module zmash_static libzmash
while read -r abi api target; do
	archive=$(ci/package.sh "$target" "$work" | tail -1)
	tar -C "$work" -xzf "$archive"
	add zmash "$work/zmash-$version-$target/lib/libzmash.so" "$abi" "$api"
	add zmash_static "$work/zmash-$version-$target/lib/libzmash.a" "$abi" "$api"
done <<END
arm64-v8a 21 aarch64-linux-android
armeabi-v7a 21 armv7-linux-androideabi
riscv64 35 riscv64-linux-android
x86 21 i686-linux-android
x86_64 21 x86_64-linux-android
END

# Prefab's versions only have numbers.
printf '{"name": "zmash", "schema_version": 2, "dependencies": [], "version": "%s"}\n' "${version%%-*}" >"$dir/prefab/prefab.json"
cat >"$dir/AndroidManifest.xml" <<END
<?xml version="1.0" encoding="utf-8"?>
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="io.github.ptweezy.zmash">
	<uses-sdk android:minSdkVersion="21" />
</manifest>
END
cp LICENSE-MIT LICENSE-APACHE "$dir/META-INF/"
ci/bundle.py android "$dir" "$out/zmash-$version-android.aar"
