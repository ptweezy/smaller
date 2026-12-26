#!/usr/bin/env bash
# i686.sh [ARGUMENT of cargo test...] - runs the tests as a 32-bit program on x86-64 Linux. That takes Rust's target
# i686-unknown-linux-gnu, a C compiler that knows -m32, and glibc's 32-bit libraries, but not what is usually needed to
# link with them (gcc-multilib): the start of the program is in here. There is no zlib, so tests/util/reference.rs is
# the only judge.
set -eu
cd "$(dirname "$0")/.."
lib=$PWD/target/i686-lib
mkdir -p "$lib"
for l in c gcc_s m dl rt pthread util; do
	found=$(ls /usr/lib32/lib$l.so.[0-9]* /usr/lib/lib$l.so.[0-9]* 2>/dev/null | head -1)
	[ -z "$found" ] || ln -sf "$found" "$lib/lib$l.so"
done
cc -m32 -c -x assembler - -o "$lib/start.o" <<'END'
	.globl _start
_start:	xorl	%ebp, %ebp
	popl	%esi		/* argc */
	movl	%esp, %ecx	/* argv */
	andl	$-16, %esp
	pushl	%eax
	pushl	%esp		/* the end of the stack */
	pushl	%edx		/* what the dynamic linker wants to do at the end */
	pushl	$0
	pushl	$0
	pushl	%ecx
	pushl	%esi
	pushl	$main
	call	__libc_start_main
	hlt
	.section .note.GNU-stack, "", @progbits
END
export CARGO_TARGET_I686_UNKNOWN_LINUX_GNU_LINKER=cc
flags="'-Crelocation-model=static','-Clink-args=-no-pie','-Clink-args=-nostartfiles','-Clink-arg=$lib/start.o','-Lnative=$lib'"
t() { ZLIB=none cargo test --release --target i686-unknown-linux-gnu --config "build.rustflags=[$flags]" "$@"; }
# Some of the code is only for 32 bits, so the unit tests also look for overflows there.
t --config profile.release.overflow-checks=true --config profile.release.debug-assertions=true --lib "$@"
t --test all "$@"
