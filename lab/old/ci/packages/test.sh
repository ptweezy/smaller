#!/usr/bin/env bash
# test.sh [REGEX] - tests those packages in target/packages that an x86-64 Linux computer can run, with test-package.sh. Then it
#   links the library into one program with another one that is made with Rust, tests check.py, and compares the size.
#   It needs what packages.yml installs: C compilers for 32 bits, x32 and musl, and clang. And it needs Docker.
set -euo pipefail
cd "$(dirname "$0")/../.."
only=${1:-} work=$PWD/target/packages-test; rm -rf "$work"; mkdir -p "$work"
value() { sed -n "s/^$1 = \"\(.*\)\"/\1/p" Cargo.toml | head -1; }
lib=$(value name) version=$(value version)
alpine=docker.io/library/alpine:3.23@sha256:469c9ea410b9215eaee7976ba6c0639039b444be8e5d638f7abbada189971eb2
tested=() failed=() skipped=()

has() { [[ $1 =~ $only ]] && [ -f "target/packages/$lib-$version-$1.tar.gz" ]; }
package() { # TARGET CC [OPTION]
	has "$1" || return 0
	echo "== $1 with $2"
	if CC=$2 ci/test-package.sh ${3:-} "target/packages/$lib-$version-$1.tar.gz"; then tested+=("$1"); else failed+=("$1"); fi
}
package x86_64-unknown-linux-gnu gcc
package x86_64-unknown-linux-musl musl-gcc
# 64-bit programs with 32-bit pointers. Most kernels are built without them, or don't allow them.
echo 'int main(void) { return 0; }' >"$work/try.c"
if gcc -mx32 "$work/try.c" -o "$work/try" && "$work/try" 2>/dev/null; then package x86_64-unknown-linux-gnux32 "gcc -mx32"
elif has x86_64-unknown-linux-gnux32; then skipped+=("x86_64-unknown-linux-gnux32 (this kernel can't run such programs)"); fi
package x86_64-unknown-linux-gnuasan "clang -fsanitize=address"
package x86_64-unknown-linux-gnumsan "clang -fsanitize=memory"
package x86_64-unknown-linux-gnutsan "clang -fsanitize=thread"
package i586-unknown-linux-gnu "gcc -m32 -march=pentium"
package i686-unknown-linux-gnu "gcc -m32"
# Ubuntu has musl only for 64 bits. Alpine Linux has nothing else, also for 32 bits, and this CPU can run that as it is.
for target in i586-unknown-linux-musl i686-unknown-linux-musl; do
	has $target || continue
	echo "== $target in Alpine Linux"
	if docker run --rm --platform linux/386 -v "$PWD:$PWD" -w "$PWD" "$alpine" sh -c '
		for i in 1 2 3 4 5; do apk add -q gcc musl-dev make cmake pkgconf && break; sleep $((i * 5)); done
		ci/test-package.sh "$0"; failed=$?; chown -R '"$(id -u)"' target/test-package target/tested; exit $failed
	' "target/packages/$lib-$version-$target.tar.gz"; then tested+=($target); else failed+=($target); fi
done

# The shared libraries for other systems with this CPU, such as FreeBSD, Haiku and Fuchsia, in programs for Linux
for package in "target/packages/$lib-$version-"{x86_64,i586,i686}-*.json; do
	target=${package#"target/packages/$lib-$version-"} target=${target%.json} cc="gcc -m32"
	if [[ $target =~ -unknown-linux-(gnu|musl) ]] || ! grep -qs '"shared": "' "$package"; then continue; fi
	case $target in x86_64-*) cc=gcc;; esac
	package "$target" "$cc" -f
done

# Static libraries that are made with Rust have parts of its own libraries in them. If two of them show the same names, the
# linker gives up, or it silently takes one function for both. --whole-archive makes it look at everything in them.
cat >"$work/other.rs" <<END
use std::collections::HashMap;
#[unsafe(no_mangle)]
pub extern "C" fn other(n: u64) -> u64 {
	let caught = std::panic::catch_unwind(|| if n > 0 { panic!("this is only a test") }).is_err();
	let squares: HashMap<u64, u64> = (0..n).map(|i| (i, i * i)).collect();
	let sum = std::thread::spawn(move || squares.values().sum::<u64>() / 7).join().unwrap();
	sum + caught as u64
}
END
cat >"$work/both.c" <<END
#include "zmash.h"
#include <stdio.h>
#include <string.h>
uint64_t other(uint64_t n);
int main(void)
{
	char text[1000] = "text", packed[1100], out[1000];
	zmash_compressor *c = zmash_compressor_new(ZMASH_MAX_LEVEL);
	zmash_decompressor *d = zmash_decompressor_new();
	size_t size = zmash_compress(c, ZMASH_GZIP, text, sizeof(text), packed, sizeof(packed)), got = 0;
	int fine = size && zmash_decompress(d, ZMASH_GZIP, packed, size, out, sizeof(out), NULL, &got) == ZMASH_OK;
	fine = fine && got == sizeof(text) && !memcmp(text, out, sizeof(text));
	fine = fine && other(1000) == 332833500 / 7 + 1;
	puts(fine ? "Both libraries work in one program." : "WRONG: the two libraries don't work in one program.");
	return !fine;
}
END
both() { # TARGET CC
	has "$1" || return 0
	echo "== $1 in one program with another library made with Rust"
	local folder=$work/$lib-$version-$1 ours theirs=$work/libother.a libraries
	ours=$folder/lib/lib$lib.a
	tar -C "$work" -xzf "target/packages/$lib-$version-$1.tar.gz"
	rustup target add "$1"
	rustc --edition 2024 -O --crate-type staticlib --target "$1" "$work/other.rs" -o "$theirs"
	for libraries in "$ours $theirs" "$theirs $ours" "-Wl,--whole-archive $ours $theirs -Wl,--no-whole-archive"; do
		if ! { $2 -I"$folder/include" "$work/both.c" $libraries -lpthread -ldl -lm -o "$work/both" && "$work/both"; }; then
			failed+=("$1 with another Rust library"); return
		fi
	done
	tested+=("$1 with another Rust library")
}
both x86_64-unknown-linux-gnu gcc
both i686-unknown-linux-gnu "gcc -m32"

if has x86_64-unknown-linux-gnu; then
	package=target/packages/$lib-$version-x86_64-unknown-linux-gnu
	echo "== check.py with damaged packages"
	if ci/packages/test_check.py "$package.tar.gz"; then tested+=(check.py); else failed+=(check.py); fi

	# bench/size.sh watches over the size of the library that Cargo makes. What gets packed up must not be larger. A few percent
	# are normal in both directions, because the compiler sees the source of core here, and then it decides some things in
	# another way.
	echo "== size"
	cargo=$(bench/size.sh | sed -n 's/ bytes.*//p' || true) ours=$(sed -n 's/^ "code": \([0-9]*\),/\1/p' "$package.json")
	echo "The package has $ours bytes of code and constants, and the library that Cargo makes has $cargo."
	if [ "$ours" -le $((cargo * 103 / 100)) ]; then tested+=(size); else failed+=(size); fi
fi

list() { printf '%s, ' "$@" | sed 's/, $//'; }
{
	echo "${#tested[@]} tests of packages passed on this computer: $(list "${tested[@]:-none}")."
	[ ${#skipped[@]} = 0 ] || printf '\n%s not tested: %s.\n' ${#skipped[@]} "$(list "${skipped[@]}")"
	[ ${#failed[@]} = 0 ] || {
		printf '\n**%s failed: %s.** The log says why, below "== " and the name. ' ${#failed[@]} "$(list "${failed[@]}")"
		echo 'To repeat it: `ci/packages/run.py REGEX && ci/packages/test.sh REGEX`, with the platform as the regular expression.'
	}
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
[ ${#failed[@]} = 0 ]
