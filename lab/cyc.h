/* Cycle counting for lab/: TSC on x86 (scaled to core clock by a calibrated
 * dependency chain), and nanoseconds times the measured clock elsewhere. */
#ifndef CYC_H
#define CYC_H
#include <stdint.h>
#include <time.h>
static inline double ns_now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return (double)t.tv_sec * 1e9 + (double)t.tv_nsec; }
/* core cycles per nanosecond, from a chain of 1-cycle adds */
static double core_ghz(void) {
	double best = 0;
	for (int r = 0; r < 9; r++) {
		uint64_t x = 1, n = 4000000; double t = ns_now();
#if defined(__x86_64__)
		/* multiplies only: recent Intel cores fold chains of constant adds away */
		__asm__ volatile("1: imul $3,%0,%0\n imul $3,%0,%0\n imul $3,%0,%0\n imul $3,%0,%0\n imul $3,%0,%0\n imul $3,%0,%0\n dec %1\n jnz 1b" : "+r"(x), "+r"(n));
		double g = 4000000.0 * 18 / (ns_now() - t);
#else
		__asm__ volatile("1: eor %0,%0,#1\n eor %0,%0,#2\n eor %0,%0,#1\n eor %0,%0,#2\n eor %0,%0,#1\n eor %0,%0,#2\n eor %0,%0,#1\n eor %0,%0,#2\n subs %1,%1,#1\n b.ne 1b" : "+r"(x), "+r"(n) : : "cc");
		double g = 4000000.0 * 8 / (ns_now() - t);
#endif
		if (g > best) best = g;
	}
	return best;
}
#endif
