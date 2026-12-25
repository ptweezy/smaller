/* Experiment: CRC-32 of long inputs by XORs alone, at vector distances. x^2400 + x^1240 + x^936 + x^712 + 1 is a multiple of the CRC-32
 * polynomial, and so is its 64th power, x^(2400*64) + ... + 1. Its distances are whole 64-byte blocks (300, 145/155, 183/117, 211/89), so
 * folding needs neither multiplications nor byte shifts: F[i] = M[i] ^ F[i-a] ^ F[i-b] ^ F[i-c] ^ F[i-300].
 * Folding with such multiples comes from Sam Russell's Chorba (https://arxiv.org/abs/2412.16398).
 * The last 300 blocks then hold the whole message and go through a normal CRC-32. usage: crcx A.so */
#include "../bench/library.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "cyc.h"
#if defined(__AVX512F__)
#include <immintrin.h>
typedef __m512i V;
#define LD(p) _mm512_loadu_si512(p)
#define ST(p, v) _mm512_storeu_si512(p, v)
#define X3(a, b, c) _mm512_ternarylogic_epi64(a, b, c, 0x96)
#define VB 64
#define veor(a, b) _mm512_xor_si512(a, b)
#elif defined(__AVX2__)
#include <immintrin.h>
typedef __m256i V;
#define LD(p) _mm256_loadu_si256((const void *)(p))
#define ST(p, v) _mm256_storeu_si256((void *)(p), v)
#define X3(a, b, c) _mm256_xor_si256(_mm256_xor_si256(a, b), c)
#define VB 32
#define veor(a, b) _mm256_xor_si256(a, b)
#else
#include <arm_neon.h>
typedef uint8x16_t V;
#define LD(p) vld1q_u8((const uint8_t *)(p))
#define ST(p, v) vst1q_u8((uint8_t *)(p), v)
#define X3(a, b, c) veor3q_u8(a, b, c)
#define VB 16
#define veor(a, b) veorq_u8(a, b)
#endif
static const library *R; static size_t A = 145, B = 183, C = 211;
#define RB 32768	/* ring buffer: fits in L1, more than 300 blocks */
static _Alignas(4096) uint8_t F[RB], G[300 * 64];
static size_t mn(size_t a, size_t b) { return a < b ? a : b; }
/* n a multiple of 64, at least 300 * 64; the first 4 bytes of the message must already be inverted */
static uint32_t crcx(const uint8_t *p, size_t n) {
	const size_t m = n - 300 * 64; size_t i = 0; memset(F, 0, RB);
	while (i < m) {	/* runs in which none of the five places in the ring wraps around */
		size_t o0 = i % RB, o1 = (i - A * 64) % RB, o2 = (i - B * 64) % RB, o3 = (i - C * 64) % RB, o4 = (i - 300 * 64) % RB, r = mn(m - i, mn(mn(mn(RB - o0, RB - o1), mn(RB - o2, RB - o3)), RB - o4));
		const uint8_t *q = p + i, *f1 = F + o1, *f2 = F + o2, *f3 = F + o3, *f4 = F + o4; uint8_t *f0 = F + o0;
		for (size_t j = 0; j < r; j += VB) ST(f0 + j, X3(X3(LD(q + j), LD(f1 + j), LD(f2 + j)), LD(f3 + j), LD(f4 + j)));
		i += r;
	}
	/* the last 300 blocks only take what comes from blocks before them */
	for (size_t j = 0; j < 300 * 64; j += VB) { V v = LD(p + m + j); if (j < A * 64) v = veor(v, LD(F + (m + j - A * 64) % RB)); if (j < B * 64) v = veor(v, LD(F + (m + j - B * 64) % RB)); if (j < C * 64) v = veor(v, LD(F + (m + j - C * 64) % RB)); ST(G + j, veor(v, LD(F + (m + j - 300 * 64) % RB))); }
	return R->crc32(0xFFFFFFFFu, G, 300 * 64);
}
int main(int c, char **v) {
	void *h = dlopen(v[1], RTLD_NOW); if (!h) { puts(dlerror()); return 1; } R = ((const library *(*)(void))dlsym(h, "library_get"))(); size_t N = 1 << 20; uint8_t *p = aligned_alloc(4096, N + 4096); for (size_t i = 0; i < N; i++) p[i] = (uint8_t)(rand() >> 7);
	double g = core_ghz(); printf("%.2f GHz, %s\n", g, R->name);
	for (int k = 0; k < 2; k++) { if (k) A = 155, B = 117, C = 89; uint32_t y = R->crc32(0, p, 65536), x; for (int z = 0; z < 4; z++) p[z] ^= 255; x = crcx(p, 65536); for (int z = 0; z < 4; z++) p[z] ^= 255; printf("distances %zu %zu %zu: %08x, expected %08x %s\n", A, B, C, x, y, x == y ? "OK" : ""); if (x == y) break; }
	for (size_t n = 32768; n <= N; n *= 2) { double b1 = 1e18, b2 = 1e18; volatile uint32_t s; uint32_t y = R->crc32(0, p, n); for (int z = 0; z < 4; z++) p[z] ^= 255; int ok = crcx(p, n) == y; for (int z = 0; z < 4; z++) p[z] ^= 255; for (int r = 0; r < 200; r++) { double t = ns_now(); for (int q = 0; q < 8; q++) s = crcx(p, n); t = (ns_now() - t) / 8; if (t < b1) b1 = t; t = ns_now(); for (int q = 0; q < 8; q++) s = R->crc32(0, p, n); t = (ns_now() - t) / 8; if (t < b2) b2 = t; } printf("%7zu B: XOR folding %6.1f GB/s, %s %6.1f GB/s %s\n", n, n / b1, R->name, n / b2, ok ? "" : "WRONG"); }
	return 0;
}
