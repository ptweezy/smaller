#!/usr/bin/env bash
# machine.sh - says what this machine is: CPU, features that matter here, compilers.
case $(uname -s) in
Linux)
	lscpu | grep -E '^(Architecture|Vendor ID|Model name|CPU\(s\)|Thread|L[123][a-z]* cache|BIOS|Hypervisor)' | sed 's/  */ /g'
	f=" $(grep -m1 -E '^(flags|Features)' /proc/cpuinfo) "
	echo "Features:$(for x in pclmulqdq vpclmulqdq avx2 bmi2 avx512f avx512bw avx512vbmi avx512_vbmi2 avx512_vnni avx_vnni gfni cpuid_fault pmull crc32 sha3 asimddp sve sve2; do [[ $f == *" $x "* ]] && printf ' %s' "$x"; done)"
	[[ $f == *" CPU part"* ]] || grep -m2 -E '^CPU (implementer|part)' /proc/cpuinfo
	[ -f "$(gcc -print-file-name=libc.a 2>/dev/null)" ] || echo "No static C library";;
Darwin)
	sysctl -n machdep.cpu.brand_string; echo "$(uname -m), $(sysctl -n hw.ncpu) CPUs"
	sysctl hw.optional.arm 2>/dev/null | grep -E 'FEAT_(PMULL|CRC32|SHA3|DotProd|SME):' || sysctl -n machdep.cpu.leaf7_features;;
*)
	powershell -NoProfile -Command '$c = Get-CimInstance Win32_Processor; "$($c.Name), $($c.NumberOfLogicalProcessors) CPUs, $env:PROCESSOR_ARCHITECTURE"';;
esac
for c in gcc clang rustc; do command -v $c >/dev/null && $c --version | head -1; done
true
