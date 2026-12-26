#!/usr/bin/env bash
# msvc.sh x64|x86|arm64|arm64ec - tries the header and the static library with Microsoft's compiler, and with Clang when it does the
#   same (clang-cl), in all versions of C and C++ that they know, and with all of Microsoft's C libraries (-MD, -MT and so on).
#   For Git's bash on Windows, with Visual Studio
set -euo pipefail
[ $# = 1 ] || { sed -n '2,4s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
case $1 in
x64) target=x86_64-pc-windows-msvc machine=();;
x86) target=i686-pc-windows-msvc machine=();;
arm64) target=aarch64-pc-windows-msvc machine=();;
arm64ec) target=arm64ec-pc-windows-msvc machine=(-arm64EC);;
*) echo "msvc.sh doesn't know $1."; exit 2;;
esac
archive=$(REUSE=1 ci/package.sh "$target")
work=target/compilers/$1; rm -rf "$work"; mkdir -p "$work"
case $archive in *.zip) 7z x -o"$work" "$archive" >/dev/null;; *) tar -C "$work" -xzf "$archive";; esac
package=$(echo "$work"/zmash-*)
library=$(find "$package/lib" -name zmash.lib -o -name libzmash.a | sort -r | sed 1q)
ci/systems/functions.sh "$package/include/zmash.h" >"$work/functions.h"

# Visual Studio has a script that says where its compiler and libraries are.
studio=$("$(cygpath "$PROGRAMFILES") (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' \
	-property installationPath | tr -d '\r')
case $(uname -s) in *ARM64*) host=arm64;; *) host=x64;; esac
to=${1%ec}; [ "$to" = $host ] || to=${host}_$to
printf '@call "%s\\VC\\Auxiliary\\Build\\vcvarsall.bat" %s >nul\r\n@set\r\n' "$studio" "$to" >"$work/set.bat"
while IFS='=' read -r name value; do
	case $name in INCLUDE | LIB) export "$name=$value";; Path | PATH) PATH=$(cygpath -p "$value"):$PATH;; esac
done < <(cmd //c "$(cygpath -w "$work/set.bat")" | tr -d '\r')

failed=()
try() { # COMPILER OPTION...
	local cc=$1 language=-Tc ok=() bad=() all std source flags works; shift
	for source in c c++; do
		all="default -Za -std:c11 -std:c17 -std:clatest"
		[ $source = c ] || language=-Tp all="default -std:c++14 -std:c++17 -std:c++20 -std:c++latest"
		for std in $all; do
			flags=("$std"); [ "$std" != default ] || flags=()
			works=
			if "$cc" -nologo "$@" "${flags[@]}" -W4 -WX -DALL_FUNCTIONS "-I$package/include" "-I$work" ${language}tests/header.c "$library" \
				"-Fo$work/" "-Fe$work/header.exe" >"$work/log" 2>&1 && "$work/header.exe" >>"$work/log" 2>&1; then works=1; fi
			if grep -q 'D9002\|unknown argument\|argument unused' "$work/log"; then continue; fi # It doesn't know this version.
			if [ -n "$works" ]; then ok+=("$source:$std"); else bad+=("$source:$std"); cat "$work/log"; fi
		done
	done
	for flags in -MD -MT -MDd -MTd -Od -O1 -O2; do
		if "$cc" -nologo "$@" $flags -std:c11 -W3 -D_CRT_SECURE_NO_WARNINGS "-I$package/include" tests/portable.c "$library" \
			"-Fo$work/" "-Fe$work/portable.exe" >"$work/log" 2>&1 && "$work/portable.exe" >>"$work/log" 2>&1; then ok+=("$flags")
		else bad+=("$flags"); cat "$work/log"
		fi
	done
	echo "$cc $*: ok with ${ok[*]:-nothing}${bad[*]:+, FAILED with ${bad[*]}}"
	[ ${#bad[@]} = 0 ] || failed+=("$cc")
}
version=$(cl 2>&1 | sed 1q | tr -d '\r'); echo "$version"
try cl ${machine[@]+"${machine[@]}"}
clang_cl=$(command -v clang-cl || echo "$PROGRAMFILES/LLVM/bin/clang-cl.exe")
"$clang_cl" --version | sed 1q
try "$clang_cl" "--target=$target"
[ ${#failed[@]} = 0 ] || { echo "These compilers have failed: ${failed[*]}"; exit 1; }
ci/tested.sh "$target" native "the header with cl and clang-cl" "${version##*Compiler }"
