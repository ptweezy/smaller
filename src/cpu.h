/* CPU features, found at run time. */
#ifndef CPU_H
#define CPU_H
#include "common.h"

#define CPU_READY	(1u << 0)	/* detection has run */
#if ARCH_X86
#  define CPU_BMI2	(1u << 1)	/* BMI1, BMI2, LZCNT */
#  define CPU_AVX2	(1u << 2)	/* AVX2, and BMI2 */
#  define CPU_PCLMUL	(1u << 3)	/* PCLMULQDQ, SSE4.1 */
#  define CPU_VPCLMUL	(1u << 4)	/* 256-bit VPCLMULQDQ, and AVX2 */
#  define CPU_AVX512	(1u << 5)	/* F, BW, DQ, VL, VBMI, VBMI2, VNNI, VPCLMULQDQ */
#  define CPU_ZMM_CRC	(1u << 6)	/* 512-bit carry-less multiplies are fast */
#  define TARGET_AVX2 __attribute__((target("avx2,bmi,bmi2,lzcnt")))
#  define TARGET_AVX512 __attribute__((target("avx2,bmi,bmi2,lzcnt,avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni")))
#elif ARCH_ARM64
#  define CPU_CRC32	(1u << 1)
#  define CPU_PMULL	(1u << 2)
#  define CPU_SHA3	(1u << 3)	/* EOR3 */
#  define CPU_DOTPROD	(1u << 4)
#endif

extern u32 zmash_cpu_features;	/* 0 until detected; use cpu() */
u32 zmash_detect_cpu(void);

INLINE u32 cpu(void)
{
	u32 f = __atomic_load_n(&zmash_cpu_features, __ATOMIC_RELAXED);
	return likely(f) ? f : zmash_detect_cpu();
}
#endif
