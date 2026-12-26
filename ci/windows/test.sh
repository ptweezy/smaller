#!/usr/bin/env bash
# test.sh [NAME...] - tests packages for Windows with test-package.sh, on a computer with Windows and Visual Studio, in Git's bash.
#   Those for Microsoft's tools are tested with cl and its C library as a DLL (-MD) and without (-MT), and with Clang and LLVM's
#   linker. Those for MinGW are tested with GCC, and on ARM64 with Clang. The one for Cygwin is tested in a Cygwin that this
#   installs into target/, so that is for GitHub's machines.
# With no names, it takes all in target/packages. A package for another CPU is left out: ARM64 could only emulate x86.
set -euo pipefail
cd "$(dirname "$0")/../.."
. ci/bundles/functions.sh
path=$PATH now=
where=$(powershell -NoProfile -Command '$s = Get-CimInstance Win32_OperatingSystem; $s.Caption.Replace("Microsoft ", "") + " (" + $s.BuildNumber + "), " + @(Get-CimInstance Win32_Processor)[0].Name.Trim()' | tr -d '\r')
case $(uname -s) in *ARM64*) host=arm64;; *) host=x64;; esac

# Visual Studio has a script that says where its compiler and libraries for a CPU are.
studio() { # x64|x86|arm64
	local vs to=$1 name value
	[ "$now" != "$1" ] || return 0
	[ "$to" = $host ] || to=${host}_$to
	vs=$("/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe" -latest -products '*' -property installationPath | tr -d '\r')
	printf '@call "%s\\VC\\Auxiliary\\Build\\vcvarsall.bat" %s >nul\r\n@set\r\n' "$vs" "$to" >target/vs.bat
	PATH=$path now=$1
	while IFS='=' read -r name value; do
		case $name in INCLUDE | LIB) export "$name=$value";; Path | PATH) PATH=$(cygpath -u -p "$value"):$PATH;; esac
	done < <(cmd //c target\\vs.bat | tr -d '\r')
}
with() { CC=$2 CFLAGS=${3:-} try "$1 with $2${3:+ $3}" ci/test-package.sh -w "$where" "$(archive "$1")"; } # NAME COMPILER [FLAGS]
microsoft() { # NAME [FLAGS]
	with "$1" "cl${2:+ $2}" -MD
	with "$1" "cl${2:+ $2}" -MT
	with "$1" "clang-cl --target=${1/-*-windows*/-pc-windows-msvc} -fuse-ld=lld" -MD
	case $1 in *-uwp-*) try "$1 in programs from Microsoft's store" store "$1";; esac
}
mingw() { # NAME FOLDER
	local PATH=/c/$2/bin:$path
	with "$1" gcc
}
# Programs from Microsoft's store may only use some of Windows' functions. The SDK has the list.
store() { # NAME
	local list="/c/Program Files (x86)/Windows Kits/10/App Certification Kit/SupportedAPIs-x64.xml" dll function
	dumpbin -nologo -headers -imports target/test-package/*-"$1"/*/bin/zmash.dll | tr -d '\r' >target/dll
	grep "App Container" target/dll || { cat target/dll; return 1; }
	# Below the name of each DLL, there is a line for each function, with a number in front of its name.
	awk '/SECTION HEADER|Summary/ { dll = "" } NF == 1 && /\.dll$/ { dll = $1 } dll && NF == 2 && $1 ~ /^[0-9A-F]+$/ { print dll, $2 }' \
		target/dll >target/functions
	[ -s target/functions ]
	while read -r dll function; do
		grep -i "<API Name=\"$function\" ModuleName=\"$dll\"" "$list" || { echo "$function in $dll isn't on the list"; return 1; }
	done <target/functions
}
# The Explorer shows the version, too, if Windows understands how the DLL says it.
version() { # NAME
	local right; right=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
	powershell -NoProfile -Command "(Get-Item $(echo target/test-package/*-"$1"/*/bin/zmash.dll)).VersionInfo | Format-List ProductName, ProductVersion, FileVersion, FileDescription, LegalCopyright" | tr -d '\r' | tee target/version
	grep "^ProductVersion *: $right\$" target/version
}
# Its installer checks the signatures of everything that it downloads. Git for Windows writes text files with line ends that
# Cygwin's shell can't read, so this makes a copy of what it needs.
cygwin() { # NAME
	local work=$PWD/target/cygwin tries=0; local copy=$work/copy
	rm -rf "$work"; mkdir -p "$copy"
	download https://cygwin.com/setup/setup-2.941.x86_64.exe \
		9d31ffc08b14eaaf5ddf15799a934f6bc1be3d87ed986736cb1980c508ed9502 "$work/setup.exe"
	until MSYS2_ARG_CONV_EXCL='*' "$work/setup.exe" --quiet-mode --no-admin --no-shortcuts --no-startmenu --no-desktop \
		--site https://mirrors.kernel.org/sourceware/cygwin/ --root "$(cygpath -w "$work/root")" \
		--local-package-dir "$(cygpath -w "$work/packages")" --packages gcc-core,cmake,ninja,pkg-config >"$work/log" 2>&1; do
		tail -50 "$work/log"
		tries=$((tries + 1)); [ $tries -lt 3 ] || return 1
		sleep 30 # A download can fail.
	done
	git -c core.autocrlf=false archive HEAD ci tests | tar -x -C "$copy"
	cp "$(archive "$1")" "$copy/"
	TESTED=$(cygpath -am target/tested) CC=gcc PATH=$work/root/bin:$PATH "$work/root/bin/bash" -c \
		'cd "$1" && ci/test-package.sh -w "$(uname -sr), $2" ./*.tar.gz' - "$(cygpath -am "$copy")" "$where"
}
for name in $(names "$@"); do
	case $host-$name in
	x64-x86_64-*-cygwin) try "$name with gcc, in Cygwin" cygwin "$name";;
	x64-x86_64-*-msvc) studio x64; microsoft "$name";;
	x64-i686-*-msvc) studio x86; microsoft "$name";;
	x64-x86_64-*-windows-*) mingw "$name" mingw64;;
	x64-i686-*-windows-*) mingw "$name" mingw32;;
	arm64-aarch64-*-msvc) studio arm64; microsoft "$name";;
	arm64-aarch64-*-gnullvm) studio arm64; with "$name" "clang-cl --target=aarch64-pc-windows-msvc -fuse-ld=lld" -MD;;
	arm64-arm64ec-*) studio arm64; microsoft "$name" -arm64EC;;
	*-windows-*) skip "$name" "it is for another CPU";;
	*) [ $# = 0 ] || try "$name, which isn't for Windows" false;;
	esac
	if compgen -G "target/test-package/*-$name/*/bin/zmash.dll" >/dev/null; then try "$name: the version that Windows shows" version "$name"; fi
done
finish "$where"
