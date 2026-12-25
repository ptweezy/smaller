/* What the pieces of building a sorted bucket index cost, in cycles per position */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <immintrin.h>
#include "cyc.h"
typedef uint32_t u32; typedef uint64_t u64; typedef uint8_t u8; typedef uint16_t u16;
static inline u32 l4(const void *p) { u32 v; memcpy(&v, p, 4); return v; }
static inline u64 l8(const void *p) { u64 v; memcpy(&v, p, 8); return v; }
#define NMAX (1 << 18)
static _Alignas(64) u32 mul[NMAX + 64], st[(1 << 17) + 64], pos[NMAX + 64], tag[NMAX + 64], slot[NMAX + 64]; static _Alignas(64) u64 ent[NMAX + 64]; static _Alignas(64) u16 st16[(1 << 17) + 64], h16[NMAX + 64], p16[NMAX + 64], s16[NMAX + 64];
static double ghz; static double t0; static double lap(size_t n) { double t = ns_now(), r = (t - t0) * ghz / n; t0 = ns_now(); return r; }
int main(int c, char **v) {
	ghz = core_ghz(); int HB = atoi(v[1]); size_t CH = atoi(v[2]) << 10, W = 32768, N = CH + W; double T[8] = {0}; int cnt = 0;
	for (int f = 3; f < c; f++) {
		FILE *fp = fopen(v[f], "rb"); static u8 b[(1 << 20) + 64]; size_t n = fread(b, 1, 1 << 20, fp); fclose(fp); double B[8]; for (int i = 0; i < 8; i++) B[i] = 1e9;
		for (int r = 0; r < 5; r++) { double A[8] = {0}; int k = 0; for (size_t o = 0; o + N + 16 < n; o += CH, k++) { const u8 *p = b + o; t0 = ns_now();
			for (size_t i = 0; i < N; i++) mul[i] = l4(p + i) * 0x9E3779B1u; A[0] += lap(CH);
			memset(st, 0, 4 << HB); for (size_t i = 0; i < N; i++) st[mul[i] >> (32 - HB)]++; A[1] += lap(CH);
			u32 a = 0; for (int i = 0; i < 1 << HB; i++) { u32 x = st[i]; st[i] = a; a += x; } A[2] += lap(CH);
			for (size_t i = 0; i < N; i++) { u32 m = mul[i], s = st[m >> (32 - HB)]++; ent[s] = (u64)l4(p + i + 4) << 32 | (u32)(i + (m << HB >> 18 << 18)); slot[i] = s; } A[3] += lap(CH);
			a = 0; for (int i = (1 << HB) - 1; i > 0; i--) st[i] = st[i - 1]; st[0] = 0; A[4] += lap(CH);
			for (size_t i = 0; i < N; i++) { u32 m = mul[i], s = st[m >> (32 - HB)]++; pos[s] = i + (m << HB >> 18 << 18); tag[s] = l4(p + i + 4); slot[i] = s; } A[5] += lap(CH); }
			for (int i = 0; i < 8; i++) if (A[i] / k < B[i]) B[i] = A[i] / k; }
		for (int i = 0; i < 8; i++) T[i] += B[i]; cnt++;
	}
	printf("%2d hash bits, %3zu+32 KB, cycles per new byte: hash %.2f, count %.2f, prefix sum %.2f, scatter 8-byte entries %.2f, scatter two arrays %.2f; total %.1f\n", HB, CH >> 10, T[0]/cnt, T[1]/cnt, T[2]/cnt, T[3]/cnt, T[5]/cnt, (T[0]+T[1]+T[2]+T[3])/cnt);
}
