#!/usr/bin/env bash
# package-windows.sh TARGET FOLDER - builds the C library for Windows or Cygwin. package.sh calls this.
#   FOLDER gets lib/zmash.lib for Microsoft's tools or lib/libzmash.a for GCC, and bin/zmash.dll with its import library.
#   It doesn't need Windows or anything from Microsoft: besides the tools of package.sh, only LLVM's llvm-rc.
set -euo pipefail
[ $# = 2 ] || { sed -n '2,4s/^# \{0,1\}//p' "$0"; exit 2; }
target=$1 dir=$2 work=$CARGO_TARGET_DIR/parts
cd "$(dirname "$0")/.."
rm -rf "$work"; mkdir -p "$work" "$dir/lib"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
link() { rust-lld -flavor link "$@"; } # in the way of Microsoft's linker

case $target in
x86_64-*) machine=x64;;
i?86-*) machine=x86;;
aarch64-*) machine=arm64;;
arm64ec-*) machine=arm64ec;;
thumbv7a-*) machine=arm;;
*) echo "package-windows.sh doesn't know the CPU of $target" >&2; exit 1;;
esac

# Compiles the library for a platform. FOLDER gets zmash.o, which is the whole library, and all.lib, which also has functions
# that a compiler can need, such as one that makes sure that there is enough room on the stack. Each of those is an object of its
# own, so that a linker can take just the ones that are needed.
build() { # PLATFORM FOLDER
	RUSTC_WRAPPER=$PWD/ci/packages/rustc.sh \
		cargo rustc -q --release -p zmash-capi --target "$1" --crate-type staticlib -Z build-std=core,alloc \
		${features:+-Z "build-std-features=$features"} --config profile.release.package.compiler_builtins.codegen-units=10000
	local library=$CARGO_TARGET_DIR/$1/release/libzmash.a; [ -f "$library" ] || library=${library%/*}/zmash.lib
	mkdir -p "$2/objects"; cp "$library" "$2/all.lib"
	(cd "$2/objects" && llvm-ar x ../all.lib && mv "$(grep -l zmash_crc32 ./*)" ../zmash.o)
}
features=; case $target in *-uwp-*) features=compiler-builtins-mem;; esac # memcpy() and so on, see below
build "$target" "$work/static"
case $target in
*-msvc) (cd "$work/static" && link -lib -machine:$machine -out:"$dir/lib/zmash.lib" zmash.o); import=zmash.dll.lib;;
*) llvm-ar rcsD --format=gnu "$dir/lib/libzmash.a" "$work/static/zmash.o"; import=libzmash.dll.a;;
esac

# A DLL is the same for programs from all compilers. The platforms for GCC have all functions that it needs in Rust's own
# library, so it is always made for one of those.
shared=; eval "$(ci/targets.py --about "$target")"
[ -n "$shared" ] || exit 0
name=zmash.dll
case $target in
aarch64-*-msvc) platform=aarch64-pc-windows-gnullvm;;
*-msvc) platform=${target%-msvc}-gnu;;
*) platform=$target;;
esac
from=$work/static; [ "$platform" = "$target" ] || { from=$work/shared; build "$platform" "$from"; }

# Import libraries for the functions of Windows that it can use. The C library of Windows 10 and newer has a file for each kind of
# them (Microsoft's and MinGW's programs use the same names). Older versions have only one, and Cygwin has its own. Programs from
# Microsoft's store may not use the file with memcpy() and the like, so for them, the DLL has those from Rust's own library.
import() { # DLL FUNCTION...
	printf '%s\n' "LIBRARY $1" EXPORTS "${@:2}" >"$work/$1.def"
	link -lib -machine:$machine -def:"$work/$1.def" -out:"$work/$1.lib"
}
case $target in
*-win7-*) import msvcrt.dll abort calloc free malloc memcmp memcpy memmove memset;;
*-cygwin) import cygwin1.dll abort calloc free malloc memcmp memcpy memmove memset; name=cygzmash.dll;;
*)
	import api-ms-win-crt-heap-l1-1-0.dll calloc free malloc
	[ -n "$features" ] || import api-ms-win-crt-private-l1-1-0.dll memcmp memcpy memmove
	import api-ms-win-crt-runtime-l1-1-0.dll abort
	import api-ms-win-crt-string-l1-1-0.dll memset;;
esac
import kernel32.dll IsProcessorFeaturePresent

# What Windows shows about the file
numbers=${version%%-*}
cat >"$work/version.rc" <<END
1 VERSIONINFO FILEVERSION ${numbers//./,},0 PRODUCTVERSION ${numbers//./,},0 FILEOS 0x40004 FILETYPE 2 {
	BLOCK "StringFileInfo" {
		BLOCK "040904B0" {
			VALUE "FileDescription", "DEFLATE, zlib and gzip"
			VALUE "FileVersion", "$version"
			VALUE "InternalName", "zmash"
			VALUE "LegalCopyright", "$(grep -m1 Copyright LICENSE-MIT), MIT OR Apache-2.0"
			VALUE "OriginalFilename", "$name"
			VALUE "ProductName", "zmash"
			VALUE "ProductVersion", "$version"
		}
	}
	BLOCK "VarFileInfo" { VALUE "Translation", 0x409, 1200 }
}
END
for rc in llvm-rc /usr/lib/llvm-*/bin/llvm-rc; do ! command -v "$rc" >/dev/null || break; done # Ubuntu's isn't in the PATH.
"$rc" -no-preprocess -fo "$work/version.res" "$work/version.rc"

mkdir -p "$dir/bin"
{ printf 'LIBRARY %s\nEXPORTS\n' "$name"; sed -nE 's/^ZMASH_API .*[ *](zmash_[a-z0-9_]+)\(.*/\1/p' capi/include/zmash.h; } >"$work/zmash.def"
# With -brepro, the same input always makes the same file. It needs no start function, because nothing has to be prepared.
# -lldmingw says that the objects are made for GCC's linker. Without it, the unwind tables would be left out for most CPUs.
flags=(-brepro -noentry -nodefaultlib -lldmingw -merge:.buildid=.rdata)
case $machine in
x86) flags+=(-noseh);; # There are no handlers for exceptions in it.
x64) flags+=(-cetcompat);; # It gets along with the CPU's protection of return addresses.
esac
case $target in *-uwp-*) flags+=(-appcontainer);; esac # Programs from Microsoft's store run in one, and it only takes such DLLs.
link -dll "${flags[@]}" -machine:$machine -def:"$work/zmash.def" -out:"$dir/bin/$name" -implib:"$dir/lib/$import" \
	"$from/zmash.o" "$work"/*.dll.lib "$from/all.lib" "$work/version.res"
