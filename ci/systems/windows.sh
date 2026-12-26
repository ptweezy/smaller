#!/usr/bin/env bash
# windows.sh TARGET - runs all tests in Rust on a computer with Windows, in Git's bash, as a program for one of its platforms, and
#   once more with the DLL from its package. The programs are made with Microsoft's tools (*-msvc), MinGW's (*-gnu), LLVM's
#   (*-gnullvm) or Cygwin's. On ARM64, x86 programs are emulated by Windows.
# These compilers, and zlib to compare with, come from MSYS2 or Cygwin. On GitHub's machines, this installs what is missing.
set -euo pipefail
[ $# = 1 ] || { sed -n '2,5s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
target=$1 msys=/c/msys64 how=native

log=$(mktemp); trap 'rm -f "$log"' EXIT
again() { # COMMAND...: a few times, because servers aren't always there
	local try
	for try in 1 2 3 4 5; do ! "$@" >"$log" 2>&1 || return 0; tail -3 "$log"; sleep $((10 * try)); done
	cat "$log"; ci/tested.sh "$target" untested "all tests" "the compiler or zlib could not be downloaded"; exit 75
}
install() { # PACKAGE... from MSYS2
	[ -z "${CI:-}" ] || again "$msys/usr/bin/pacman" -Sy --noconfirm --needed --noprogressbar "$@"
}
cygwin() { # Its installer checks the signatures of the packages.
	local setup=target/cygwin/setup.exe
	[ -n "${CI:-}" ] && [ ! -e /c/cygwin64 ] || return 0
	mkdir -p target/cygwin
	again curl -fsSL -o $setup https://cygwin.com/setup/setup-2.941.x86_64.exe
	sha256sum -c --quiet <<<"9d31ffc08b14eaaf5ddf15799a934f6bc1be3d87ed986736cb1980c508ed9502  $setup"
	MSYS2_ARG_CONV_EXCL='*' again $setup --quiet-mode --no-admin --no-shortcuts --no-startmenu --no-desktop --root 'C:\cygwin64' \
		--local-package-dir "$(cygpath -aw target/cygwin)" --site https://mirrors.kernel.org/sourceware/cygwin/ --packages gcc-core,zlib0
}

# Where MSYS2 has the libraries for a CPU, and what its packages for it are called
case $target in
i?86-*) place=mingw32 name=mingw-w64-i686;;
aarch64-*) place=clangarm64 name=mingw-w64-clang-aarch64;;
*) place=mingw64 name=mingw-w64-x86_64;;
esac
if [ "$target" = x86_64-pc-cygwin ]; then
	cygwin
	PATH=$PATH:/c/cygwin64/bin ZLIB=C:/cygwin64/bin/cygz.dll; export CARGO_TARGET_X86_64_PC_CYGWIN_LINKER=C:/cygwin64/bin/x86_64-pc-cygwin-gcc.exe
else
	install $name-zlib
	PATH=$PATH:$msys/$place/bin ZLIB=$(cygpath -m $msys/$place/bin/zlib1.dll) # It can need other DLLs from there.
fi
export ZLIB
case $target in
*-gnu) install $name-gcc; PATH=$msys/$place/bin:$PATH;;
x86_64-*-gnullvm) install mingw-w64-clang-x86_64-clang; PATH=$msys/clang64/bin:$PATH;;
aarch64-*-gnullvm) install $name-clang; PATH=$msys/clangarm64/bin:$PATH;;
esac

# The library's code is the same here as in other programs for this CPU. Only the system's functions around it are others.
case $target in *-win7-* | *-cygwin) export SHARE=${SHARE:-$((RANDOM % 10))/10};; esac
# Each test starts a process for each CPU. In Cygwin, that can fail now and then (its FAQ says why), so there, all run in one process.
case $target in *-cygwin) export JOBS=0 RUST_TEST_THREADS=1;; esac

# Rustup has the standard library for the most common platforms. For the others, it is built from its source (component rust-src).
std=(-Z build-std=std,test)
if rustup target list | cut -d' ' -f1 | grep -x "$target" >/dev/null; then std=(); rustup target add "$target"; fi
# Tests need panics that unwind. Cargo knows that, but not for a standard library that it has to build.
# Unit tests depend on the CPU, not on the system, and always do all of their work. So they only run where the others do that, too.
cargo_test() { # [OPTION...]
	local which=(--test all); [ "${SHARE:-0/1}" != 0/1 ] || which+=(--lib)
	CARGO_PROFILE_RELEASE_PANIC=unwind RUSTC_BOOTSTRAP=1 \
		cargo test -q --release --target "$target" ${std[@]+"${std[@]}"} "${which[@]}" -- "$@"
}
where=$(powershell -NoProfile -Command '
	$s = Get-CimInstance Win32_OperatingSystem; $c = @(Get-CimInstance Win32_Processor)[0]
	$s.Caption.Replace("Microsoft ", "") + " (" + $s.BuildNumber + "), " + $c.Name.Trim()' | tr -d '\r')
case $(uname -s)-$target in *ARM64*-x86_64* | *ARM64*-i?86*) how=emulated;; esac
tests() { # WHAT [PACKAGE]. "Most tests" are those below 4 GB. The others need a file in memory many times, which Cygwin can't do.
	local what=$1; [ -z "${SHARE:-}" ] || what="$what (1/${SHARE#*/} of the cases)"
	echo "== $target, $where: $what${SHARE:+ ($SHARE)}"
	case $what in most*) cargo_test --skip big::;; *) cargo_test;; esac
	ci/tested.sh "$target" $how "$what" "$where" ${2:+"$2"}
}
case $target in *-cygwin) tests "most tests";; *) tests "all tests";; esac

package=$(REUSE=1 ci/package.sh "$target") work=target/systems/$target
rm -rf "$work"; mkdir -p "$work"
case $package in *.zip) 7z x -o"$work" "$package" >/dev/null;; *) tar -C "$work" -xzf "$package";; esac
library=$(find "$work" -name '*.dll')
[ -z "$library" ] || (
	# It is the same code, so a tenth of the work is enough.
	LIBRARY=$(cygpath -am "$library") SHARE=${SHARE:-$((RANDOM % 10))/10}; export LIBRARY SHARE
	tests "most tests with the shared library" "$package"
)
