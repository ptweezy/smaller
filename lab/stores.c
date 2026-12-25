/* How fast are overlapping stores that move forward by a few bytes each time, as in a decoder's output?
 * Cycles per step of N bytes on average (random 1..2N-1, in a fixed pattern of 1024 steps). */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "cyc.h"
#if defined(__x86_64__)
#include <immintrin.h>
#define S16(p) _mm_storeu_si128((void *)(p), x)
#define S32(p) _mm256_storeu_si256((void *)(p), y)
#define DEFS __m128i x = _mm_set1_epi8(1); __m256i y = _mm256_set1_epi8(2);
#else
#include <arm_neon.h>
#define S16(p) vst1q_u8((uint8_t *)(p), x)
#define S32(p) vst1q_u8_x2((uint8_t *)(p), y)
#define DEFS uint8x16_t x = vdupq_n_u8(1); uint8x16x2_t y = { { x, x } };
#endif
#define ST2(p) do { uint16_t v = 5; __asm__("" : "+r"(v)); memcpy(p, &v, 2); } while (0)
#define L32(p) do { uint64_t *q_ = (uint64_t *)(p); LOADV(q_); } while (0)
static unsigned char step[1024]; static uint8_t *buf;
#define T(NAME, BODY) static __attribute__((noinline)) void NAME(uint8_t *o) { DEFS for (int r = 0; r < 100; r++) { uint8_t *out = o; for (int i = 0; i < 1024; i += 4) { \
	{ int j = i; BODY out += step[j]; } { int j = i + 1; BODY out += step[j]; } { int j = i + 2; BODY out += step[j]; } { int j = i + 3; BODY out += step[j]; } } } }
T(none, __asm__("" : : "r"(out));)
T(s2, ST2(out);)
T(s16, S16(out);)
T(s32, S32(out);)
T(s2s32, ST2(out); S32(out + 2);)
T(s16s16, S16(out); S16(out + 2);)
T(s16s32, S16(out); S32(out + 2);)
T(s32a, S32((uintptr_t)out & ~31ul);)
#if defined(__AVX512F__)
#define Z __m512i z = _mm512_set1_epi8(3);
T(s64, Z _mm512_storeu_si512(out, z);)
T(s64a, Z _mm512_store_si512((void *)((uintptr_t)out & ~63ul), z);)
T(s16s64, Z S16(out); _mm512_storeu_si512(out + 2, z);)
#endif
/* with a load of 32 bytes from 5000 bytes before */
#if defined(__x86_64__)
T(c32, _mm256_storeu_si256((void *)(out + 2), _mm256_loadu_si256((void *)(out - 5001 - 16 * (j & 63))));)
T(c2c32, ST2(out); _mm256_storeu_si256((void *)(out + 2), _mm256_loadu_si256((void *)(out - 5001 - 16 * (j & 63))));)
T(c16, _mm_storeu_si128((void *)(out + 2), _mm_loadu_si128((void *)(out - 5001 - 16 * (j & 63))));)
#else
T(c32, vst1q_u8_x2(out + 2, vld1q_u8_x2(out - 5001 - 16 * (j & 63)));)
T(c2c32, ST2(out); vst1q_u8_x2(out + 2, vld1q_u8_x2(out - 5001 - 16 * (j & 63)));)
T(c16, vst1q_u8(out + 2, vld1q_u8(out - 5001 - 16 * (j & 63)));)
#endif
int main(void) {
	double ghz = core_ghz(); buf = aligned_alloc(4096, 1 << 20); memset(buf, 1, 1 << 20);
	static const struct { const char *n; void (*f)(uint8_t *); } t[] = { { "nothing", none }, { "2", s2 }, { "16", s16 }, { "32", s32 }, { "2+32", s2s32 }, { "16+16", s16s16 }, { "16+32", s16s32 }, { "32 aligned", s32a },
#if defined(__AVX512F__)
		{ "64", s64 }, { "64 aligned", s64a }, { "16+64", s16s64 },
#endif
		{ "copy 32", c32 }, { "2, copy 32", c2c32 }, { "copy 16", c16 } };
	printf("%-12s", "bytes/step"); for (int n = 3; n <= 24; n *= 2) printf("%8d", n); printf("\n");
	for (unsigned k = 0; k < sizeof t / sizeof *t; k++) { printf("%-12s", t[k].n);
		for (int n = 3; n <= 24; n *= 2) { srand(1); for (int i = 0; i < 1024; i++) step[i] = 1 + rand() % (2 * n - 1); double b = 1e30; for (int r = 0; r < 60; r++) { double a = ns_now(); t[k].f(buf + 65536); a = ns_now() - a; if (a < b) b = a; } printf("%8.2f", b * ghz / 102400); }
		printf("\n"); }
}
