/* Experiment: CRC-32 with two methods in one loop. Of every 5 blocks, 3 from the first part of the buffer are folded with XORs (limited by
 * loads, see crcx.c) and 2 from the second part with carry-less multiplications (limited by the multiplier). usage: crcf A.so (AVX-512) */
#include "../bench/library.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <immintrin.h>
#include "cyc.h"
typedef __m512i V; typedef uint64_t u64; typedef uint32_t u32;
#define LD(p) _mm512_loadu_si512(p)
#define ST(p, v) _mm512_storeu_si512(p, v)
#define X3(a, b, c) _mm512_ternarylogic_epi64(a, b, c, 0x96)
#ifndef PF
#define PF 0
#endif
#ifndef NX
#define NX 3
#endif
static const library *R; enum { A = 145, B = 183, C = 211, RB = 32768 }; static _Alignas(4096) uint8_t F[RB + 4096], G[300 * 64];
static size_t mn(size_t a, size_t b) { return a < b ? a : b; }
static u32 mulx(u32 c) { return c >> 1 ^ (c & 1 ? 0xEDB88320u : 0); }
static u32 mulmod(u32 a, u32 b) { u32 r = 0; for (int i = 31; i >= 0; i--) { if (b >> i & 1) r ^= a; a = mulx(a); } return r; } /* reflected: bit 31 is x^0 */
static u32 xpow(u64 n) { u32 r = 0x80000000u, b = 0x40000000u; for (; n; n >>= 1, b = mulmod(b, b)) if (n & 1) r = mulmod(r, b); return r; }
static u64 K(int bits) { u64 v = xpow(bits - 32); return v << 1; } /* folding constant for a distance in bits, reflected */
static u64 k512[2], kfar[2]; static size_t lastn; static u32 comb;
static u32 crcf(const uint8_t *p, size_t n) { /* n a multiple of 64; first 4 bytes already inverted */
	/* part 1: n1 bytes with XORs, of which the last 300 blocks remain; part 2: n2 bytes with multiplications */
	size_t it = (n - 300 * 64) / ((NX + 2) * 4 * 64), m = it * NX * 4 * 64, n1 = m + 300 * 64, n2 = n - n1; const uint8_t *q2 = p + n1; memset(F, 0, RB);
	V a[8]; for (int k = 0; k < 8; k++) a[k] = LD(q2 + k * 64); q2 += 512; const V kf = _mm512_set4_epi64(kfar[1], kfar[0], kfar[1], kfar[0]); size_t left2 = (n2 - 512) / 512, i = 0;
#define FC(k) a[k] = X3(_mm512_clmulepi64_epi128(a[k], kf, 0x00), _mm512_clmulepi64_epi128(a[k], kf, 0x11), LD(q2 + (k) * 64))
#define FX(j) ST(f0 + (j) * 64, X3(X3(LD(q + (j) * 64), LD(f1 + (j) * 64), LD(f2 + (j) * 64)), LD(f3 + (j) * 64), LD(f4 + (j) * 64)))
	V a0 = a[0], a1 = a[1], a2 = a[2], a3 = a[3], a4 = a[4], a5 = a[5], a6 = a[6], a7 = a[7];
#define GC(r, k) r = X3(_mm512_clmulepi64_epi128(r, kf, 0x00), _mm512_clmulepi64_epi128(r, kf, 0x11), LD(q2 + (k) * 64))
	while (i < m) {
		size_t o0 = i % RB, o1 = (i - A * 64) % RB, o2 = (i - B * 64) % RB, o3 = (i - C * 64) % RB, o4 = (i - 300 * 64) % RB, r = mn(m - i, mn(mn(mn(RB - o0, RB - o1), mn(RB - o2, RB - o3)), RB - o4));
		const uint8_t *q = p + i, *f1 = F + o1, *f2 = F + o2, *f3 = F + o3, *f4 = F + o4; uint8_t *f0 = F + o0; size_t e = r / (NX * 4 * 64);
		for (size_t z = 0; z < e && left2; z++, left2--) {
#if PF
			for (int y = 0; y < NX * 4; y++) _mm_prefetch((const char *)q + PF + y * 64, _MM_HINT_T0); for (int y = 0; y < 8; y++) _mm_prefetch((const char *)q2 + PF + y * 64, _MM_HINT_T0);
#endif
#if NX == 3
			FX(0); GC(a0, 0); FX(1); GC(a1, 1); FX(2); FX(3); GC(a2, 2); FX(4); GC(a3, 3); FX(5); FX(6); GC(a4, 4); FX(7); GC(a5, 5); FX(8); FX(9); GC(a6, 6); FX(10); GC(a7, 7); FX(11);
#elif NX == 2
			FX(0); GC(a0, 0); FX(1); GC(a1, 1); FX(2); GC(a2, 2); FX(3); GC(a3, 3); FX(4); GC(a4, 4); FX(5); GC(a5, 5); FX(6); GC(a6, 6); FX(7); GC(a7, 7);
#endif
			q += NX * 4 * 64; f0 += NX * 4 * 64; f1 += NX * 4 * 64; f2 += NX * 4 * 64; f3 += NX * 4 * 64; f4 += NX * 4 * 64; q2 += 512; }
		for (size_t j = q - (p + i); j < r; j += 64) { ST(f0, X3(X3(LD(q), LD(f1), LD(f2)), LD(f3), LD(f4))); q += 64; f0 += 64; f1 += 64; f2 += 64; f3 += 64; f4 += 64; }
		i += r;
	}
	for (; left2; left2--, q2 += 512) { GC(a0, 0); GC(a1, 1); GC(a2, 2); GC(a3, 3); GC(a4, 4); GC(a5, 5); GC(a6, 6); GC(a7, 7); }
	for (size_t j = 0; j < 300 * 64; j += 64) { V v = LD(p + m + j); if (j < A * 64) v = _mm512_xor_si512(v, LD(F + (m + j - A * 64) % RB)); if (j < B * 64) v = _mm512_xor_si512(v, LD(F + (m + j - B * 64) % RB)); if (j < C * 64) v = _mm512_xor_si512(v, LD(F + (m + j - C * 64) % RB)); ST(G + j, _mm512_xor_si512(v, LD(F + (m + j - 300 * 64) % RB))); }
	u32 c1 = ~R->crc32(0xFFFFFFFFu, G, 300 * 64); /* state without the final inversion */
	_Alignas(64) uint8_t T[512 + 512]; V t[8] = { a0, a1, a2, a3, a4, a5, a6, a7 }; for (int k = 0; k < 8; k++) _mm512_store_si512(T + k * 64, t[k]); size_t rest = p + n - q2; memcpy(T + 512, q2, rest);
	u32 c2 = ~R->crc32(0xFFFFFFFFu, T, 512 + rest); if (n != lastn) comb = xpow(n2 * 8), lastn = n; return ~(mulmod(c1, comb) ^ c2);
}
int main(int c, char **v) {
	void *h = dlopen(v[1], RTLD_NOW); if (!h) { puts(dlerror()); return 1; } R = ((const library *(*)(void))dlsym(h, "library_get"))(); size_t N = 1 << 22; uint8_t *p = aligned_alloc(4096, N + 4096); for (size_t i = 0; i < N; i++) p[i] = (uint8_t)(rand() >> 7);
	kfar[0] = K(512 * 8 + 64); kfar[1] = K(512 * 8); double g = core_ghz(); printf("%.2f GHz, %s\n", g, R->name);
	for (size_t n = 65536; n <= N; n *= 2) { double b1 = 1e18, b2 = 1e18; volatile u32 s; u32 y = R->crc32(0, p, n); for (int z = 0; z < 4; z++) p[z] ^= 255; int ok = crcf(p, n) == y; for (int z = 0; z < 4; z++) p[z] ^= 255; int q = n > 1 << 19 ? 1 : 8; for (int r = 0; r < 150; r++) { double t = ns_now(); for (int k = 0; k < q; k++) s = crcf(p, n); t = (ns_now() - t) / q; if (t < b1) b1 = t; t = ns_now(); for (int k = 0; k < q; k++) s = R->crc32(0, p, n); t = (ns_now() - t) / q; if (t < b2) b2 = t; } printf("%7zu B: both %6.1f GB/s, %s %6.1f GB/s %s\n", n, n / b1, R->name, n / b2, ok ? "" : "WRONG"); }
	return 0;
}
