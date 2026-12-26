#!/usr/bin/env bash
# x32.sh start              gets the kernel of Debian, on one of GitHub's machines
# x32.sh PROGRAM [ARG...]   runs a program with 32-bit addresses and 64-bit registers (x32), with the environment variables of the
#                           tests
#
# Nearly all kernels refuse such programs. The one of Debian runs them if it is started with syscall.x32=y. So each program gets
# a small virtual machine of its own.
set -euo pipefail
[ $# -ge 1 ] || { sed -n '2,4s/^# \{0,1\}//p' "$0"; exit 2; }
here=$(cd "$(dirname "$0")/../.." && pwd)/target/emulators/x32

if [ "$1" = start ]; then
	[ -n "${GITHUB_ACTIONS:-}" ] || { echo "x32.sh changes who can use virtual machines, so start only works on a machine of GitHub" >&2; exit 1; }
	mkdir -p "$here"
	docker run --rm -v "$here:/here" docker.io/library/debian:13@sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c sh -ec '
		apt-get -qq update; cd /tmp
		apt-get -qq download "$(apt-cache depends linux-image-amd64 | sed -n "s/.*Depends: //p")"
		dpkg-deb --fsys-tarfile linux-image-*.deb | tar -xf - ./boot
		grep "^CONFIG_X86_X32" boot/config-* # Without this, it is of no use.
		cp boot/vmlinuz-* /here/vmlinuz'
	# The first process there. It waits until everything has been printed before it turns the machine off.
	x86_64-linux-gnux32-gcc -static -O2 -xc - -o "$here/init" <<-'C'
		#include <stdio.h>
		#include <sys/reboot.h>
		#include <sys/wait.h>
		#include <termios.h>
		#include <unistd.h>
		int main(int argc, char **argv)
		{
			int status = 0;
			(void)argc;
			if (fork() == 0) {
				execv("/program", argv);
				_exit(127);
			}
			wait(&status);
			printf("\nexit code %d\n", WIFEXITED(status) ? WEXITSTATUS(status) : 128 + WTERMSIG(status));
			fflush(stdout);
			tcdrain(1);
			return reboot(RB_POWER_OFF);
		}
	C
	sudo chmod a+rw /dev/kvm # This machine only lives for this job.
	exit
fi

work=$(mktemp -d); trap 'rm -rf "$work"' EXIT
root=$work/root lib=$work/root/libx32
mkdir -p "$lib" "$root/tmp" # Some tests need a temporary file.
cp "$here/init" "$root"
cp "$1" "$root/program"
cp -L /usr/x86_64-linux-gnux32/lib/{ld-linux-x32,libc,libgcc_s,libm}.so.* "$lib"
variables="LD_LIBRARY_PATH=/libx32"
for v in SHARE ZLIB JOBS RUST_TEST_THREADS; do [ -z "${!v+x}" ] || variables+=" $v=${!v}"; done
if [ -n "${LIBRARY:-}" ]; then cp -L "$LIBRARY" "$lib"; variables+=" LIBRARY=/libx32/$(basename "$LIBRARY")"; fi
if [ -n "${LD_LIBRARY_PATH:-}" ]; then cp -a "$LD_LIBRARY_PATH"/libzmash.so* "$lib"; fi
(cd "$root" && find . | cpio --quiet -o -H newc) >"$work/files"
# The kernel gives the first process all variables that it doesn't know itself, and what is behind the two dashes.
qemu-system-x86_64 -accel kvm -cpu host -smp 2 -m 2048 -nodefaults -display none -serial stdio -no-reboot \
	-kernel "$here/vmlinuz" -initrd "$work/files" \
	-append "console=ttyS0 loglevel=1 panic=-1 syscall.x32=y $variables -- ${*:2}" </dev/null | tr -d '\r' >"$work/output"
code=$(sed -n 's/^exit code \([0-9]*\)$/\1/p' "$work/output" | tail -n 1)
cat "$work/output"
[ -n "$code" ] || { echo "x32.sh: the virtual machine has stopped too early" >&2; exit 1; }
exit "$code"
