#include "cpu.h"

u32 zmash_cpu_features;

#if ARCH_X86
#include <cpuid.h>

static u64 xgetbv0(void)
{
	u32 lo, hi;
	__asm__(".byte 0x0f, 0x01, 0xd0" : "=a"(lo), "=d"(hi) : "c"(0));
	return (u64)hi << 32 | lo;
}

static u32 detect(void)
{
	u32 a, b, c, d, f = 0, b7 = 0, c7 = 0, lzcnt = 0;
	u64 xcr0 = 0;

	if (!__get_cpuid(1, &a, &b, &c, &d))
		return 0;
	if (c & (1u << 27))	/* OSXSAVE */
		xcr0 = xgetbv0();
	if (__get_cpuid_max(0, NULL) >= 7) {
		u32 a7, d7;
		__cpuid_count(7, 0, a7, b7, c7, d7);
	}
	if (__get_cpuid_max(0x80000000, NULL) >= 0x80000001) {
		u32 a8, b8, c8, d8;
		__cpuid(0x80000001, a8, b8, c8, d8);
		lzcnt = c8 >> 5 & 1;
	}
	bool ymm = (xcr0 & 6) == 6 && (c & (1u << 28));	/* AVX, and the OS saves YMM */
	bool zmm = ymm && (xcr0 & 0xe0) == 0xe0;

	if ((b7 & (1u << 3)) && (b7 & (1u << 8)) && lzcnt)
		f |= CPU_BMI2;
	if (ymm && (f & CPU_BMI2) && (b7 & (1u << 5)))
		f |= CPU_AVX2;
	if ((c & (1u << 1)) && (c & (1u << 19)))
		f |= CPU_PCLMUL;
	if ((f & CPU_AVX2) && (f & CPU_PCLMUL) && (c7 & (1u << 10)))
		f |= CPU_VPCLMUL;
	const u32 b512 = 1u << 16 | 1u << 17 | 1u << 30 | 1u << 31;	/* F, DQ, BW, VL */
	const u32 c512 = 1u << 1 | 1u << 6 | 1u << 11;			/* VBMI, VBMI2, VNNI */
	if (zmm && (f & CPU_VPCLMUL) && (b7 & b512) == b512 && (c7 & c512) == c512)
		f |= CPU_AVX512;
	return f;
}
#elif ARCH_ARM64 && defined(__APPLE__)
static u32 detect(void)
{
	return CPU_CRC32 | CPU_PMULL | CPU_SHA3 | CPU_DOTPROD;	/* every Apple silicon Mac */
}
#elif ARCH_ARM64 && defined(__linux__)
#include <sys/auxv.h>
static u32 detect(void)
{
	unsigned long h = getauxval(AT_HWCAP);
	u32 f = 0;
	if (h & (1ul << 7))
		f |= CPU_CRC32;
	if (h & (1ul << 4))
		f |= CPU_PMULL;
	if (h & (1ul << 17))
		f |= CPU_SHA3;
	if (h & (1ul << 20))
		f |= CPU_DOTPROD;
	return f;
}
#else
static u32 detect(void) { return 0; }
#endif

u32 zmash_detect_cpu(void)
{
	u32 f = detect() | CPU_READY;
	__atomic_store_n(&zmash_cpu_features, f, __ATOMIC_RELAXED);
	return f;
}
