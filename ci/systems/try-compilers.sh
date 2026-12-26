#!/usr/bin/env bash
# try-compilers.sh ARCHIVE [COMPILER...] - builds programs with the header and the static library of a package, with many compilers
#   and in every version of C and C++ that they know, and runs them. Without names, it takes those that are installed here.
# tests/header.c has to build without a single warning in all of them, and to work however it is linked. capi.c and portable.c, from
# C99 on, run with all levels of optimization: compilers make mistakes, too, and those that affect the library should be known.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,3s/^# \{0,1\}//p' "$0"; exit 2; }
cd "$(dirname "$0")/../.."
work=target/compilers; rm -rf $work; mkdir -p $work
tar -C $work -xzf "$1"; shift; package=$(echo $work/zmash-*)
ci/systems/functions.sh "$package/include/zmash.h" >$work/functions.h
library=("-I$package/include" "-I$work" "$package/lib/libzmash.a")

if [ $# = 0 ]; then
	# shellcheck disable=SC2046 # one word for each
	set -- $(IFS=:; for d in $PATH; do for c in "$d"/{gcc,g++,clang,clang++}-[0-9]* "$d"/{tcc,musl-gcc}; do [ ! -x "$c" ] || basename "$c"; done; done | sort -uV)
fi

quiet() { # COMMAND...: shows what it says only if it fails
	if "$@" >$work/log 2>&1; then return; fi
	echo "FAILED: $*"; tail -30 $work/log; return 1
}
other_names() { # what compilers called a version of the language before it was finished
	case $1 in
	c11) echo c1x;; c23) echo c2x;;
	c++11) echo c++0x;; c++14) echo c++1y;; c++17) echo c++1z;; c++20) echo c++2a;; c++23) echo c++2b;; c++26) echo c++2c;;
	esac
}
failed=()
for cc; do
	version=$({ $cc --version 2>/dev/null || $cc -v 2>&1; } | sed 1q) || { echo "$cc: FAILED, it isn't there"; failed+=("$cc"); continue; }
	case $cc in *++*) language=c++ all="c++98 c++11 c++14 c++17 c++20 c++23 c++26";; *) language=c all="c89 gnu89 c99 gnu99 c11 gnu11 c17 c23";; esac
	echo 'int main(void) { return 0; }' >$work/try.$language
	# Whether it knows these options: then it says nothing. Some compilers accept whatever they get.
	knows() { $cc "$@" $work/try.$language -o $work/try >$work/log 2>&1 && [ ! -s $work/log ]; }
	ok=() bad=()
	! knows -std=nonsense || all=default
	for std in $all; do
		for name in $std $(other_names $std); do
			flag=-std=$name; [ $std != default ] || flag=
			knows $flag || continue
			if quiet $cc $flag -Wall -Wextra -Werror -pedantic -DALL_FUNCTIONS -x $language tests/header.c -x none "${library[@]}" -o $work/header &&
				quiet $work/header; then ok+=("$std"); else bad+=("$std"); fi
			break
		done
	done
	if [ $language = c ]; then
		for o in -O0 -O1 -O2 -O3 -Os; do
			knows $o || continue
			good=1
			for test in capi portable; do
				quiet $cc -std=c99 $o tests/$test.c "${library[@]}" -o $work/$test && quiet $work/$test || good=
			done
			if [ -n "$good" ]; then ok+=("$o"); else bad+=("$o"); fi
		done
	fi
	# A shared library only gets linked: the static one has to be made for that.
	for way in -no-pie "-pie -fPIE" -static "-static-pie -fPIE" "-shared -fPIC" -flto -fuse-ld={bfd,gold,lld,mold}; do
		case $way in -flto) nonsense=-fnonsense;; -fuse-ld=*) nonsense=-fuse-ld=nonsense;; *) nonsense=-nonsense;; esac
		# shellcheck disable=SC2086 # several options
		{ knows $way && ! knows $nonsense; } || continue
		# shellcheck disable=SC2086
		if quiet $cc $way -x $language tests/header.c -x none "${library[@]}" -o $work/header &&
			{ [ "$way" != "${way#-shared}" ] || quiet $work/header; }; then ok+=("${way%% *}"); else bad+=("${way%% *}"); fi
	done
	[ ${#ok[@]} -gt 0 ] || bad+=(everything)
	echo "$cc: ok with ${ok[*]:-nothing}${bad[*]:+, FAILED with ${bad[*]}}   ($version)"
	[ ${#bad[@]} = 0 ] || failed+=("$cc")
done
[ ${#failed[@]} = 0 ] || { echo "These compilers have failed: ${failed[*]}"; exit 1; }
