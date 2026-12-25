/* Experiment: tiny.c for machines without AVX-512. Only the masks "which positions equal the byte d before them" are made with
 * SIMD (AVX2 or NEON); everything after them is plain 64-bit integer code. */
#include "library.h"
#include <string.h>
#include <stdlib.h>
#ifdef __AVX2__
#include <immintrin.h>
#else
#include <arm_neon.h>
#endif
typedef uint8_t u8; typedef uint16_t u16; typedef uint32_t u32; typedef uint64_t u64;
#define FI static inline __attribute__((always_inline))
static u32 LT[72], OT[72]; static u16 LC[256]; static u8 LN[256];
static u32 rev(u32 c, int n) { u32 r = 0; while (n--) r = r << 1 | (c & 1), c >>= 1; return r; }
__attribute__((constructor)) static void init(void) {
	static const u8 le[29] = {0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0}; int L = 3;
	for (int s = 0; s < 28 && L < 72; s++) for (int e = 0; e < 1 << le[s] && L < 72; e++, L++) LT[L] = (rev(s + 1, 7) | e << 7) | (7 + le[s]) << 24;
	int d = 1; for (int s = 0; s < 30 && d < 72; s++) { int x = s < 4 ? 0 : s / 2 - 1; for (int e = 0; e < 1 << x && d < 72; e++, d++) OT[d] = (rev(s, 5) | e << 5) | (5 + x) << 24; }
	for (int i = 0; i < 256; i++) LC[i] = i < 144 ? rev(i + 0x30, 8) : rev(i + 256, 9), LN[i] = i < 144 ? 8 : 9;
}
FI void st(u8 *p, u64 v) { memcpy(p, &v, 8); }
static size_t tiny(const u8 *in, size_t n, u8 *out) {
	_Alignas(64) u8 B[192]; _Alignas(64) u64 eq[72], m3[72]; const u64 nm = n == 64 ? ~0ull : (1ull << n) - 1; int dn = n > 3 ? (int)n - 3 : 0; u64 any = 0;
#ifdef __AVX2__
	const __m256i Z = _mm256_setzero_si256(); __m256i x0, x1; _mm256_store_si256((void *)(B + 64), Z); _mm256_store_si256((void *)(B + 96), Z); memcpy(B + 64, in, n); x0 = _mm256_load_si256((void *)(B + 64)); x1 = _mm256_load_si256((void *)(B + 96));
	for (int d = 1; d <= dn; d++) { u64 a = (u32)_mm256_movemask_epi8(_mm256_cmpeq_epi8(x0, _mm256_loadu_si256((void *)(B + 64 - d)))), b = (u32)_mm256_movemask_epi8(_mm256_cmpeq_epi8(x1, _mm256_loadu_si256((void *)(B + 96 - d)))); eq[d] = (a | b << 32) & nm & ~0ull << d; }
#else
	static const u8 wb[16] = {1,2,4,8,16,32,64,128,1,2,4,8,16,32,64,128}; const uint8x16_t W = vld1q_u8(wb); memset(B + 64, 0, 64); memcpy(B + 64, in, n); uint8x16x4_t x = vld1q_u8_x4(B + 64);
	for (int d = 1; d <= dn; d++) { uint8x16x4_t y = vld1q_u8_x4(B + 64 - d); uint8x16_t a = vandq_u8(vceqq_u8(x.val[0], y.val[0]), W), b = vandq_u8(vceqq_u8(x.val[1], y.val[1]), W), c = vandq_u8(vceqq_u8(x.val[2], y.val[2]), W), e = vandq_u8(vceqq_u8(x.val[3], y.val[3]), W); a = vpaddq_u8(vpaddq_u8(a, b), vpaddq_u8(c, e)); eq[d] = vgetq_lane_u64(vreinterpretq_u64_u8(vpaddq_u8(a, a)), 0) & nm & ~0ull << d; }
#endif
	for (int d = 1; d <= dn; d++) { u64 e = eq[d], m = e & e >> 1 & e >> 2; m3[d] = m; any |= m; }
	u64 bb = 3, bn = 3; u8 *o = out; u32 p = 0;
#define FL() do { st(o, bb); o += bn >> 3; bb >>= bn & 56; bn &= 7; } while (0)
#define LIT(q) do { u32 e_ = (q); while (p + 5 <= e_) { for (int i = 0; i < 5; i++) { u8 c = in[p++]; bb |= (u64)LC[c] << bn; bn += LN[c]; } FL(); } while (p < e_) { u8 c = in[p++]; bb |= (u64)LC[c] << bn; bn += LN[c]; } FL(); } while (0)
	while (any) {
		u32 q = __builtin_ctzll(any), k = 0; int top = q < (u32)dn ? q : dn; for (int d = 1; d <= top; d++) { u32 L = __builtin_ctzll(~(eq[d] >> q) | 1ull << 63), v = L << 6 | (63 - d); k = v > k ? v : k; }
		u32 L = k >> 6, d = 63 - (k & 63); if (q + L > n) L = n - q; LIT(q); u32 t = LT[L], u = OT[d], nl = t >> 24; bb |= ((t & 0xFFFFFF) | (u64)(u & 0xFFFFFF) << nl) << bn; bn += nl + (u >> 24); FL(); p = q + L; any = p < 64 ? any >> p << p : 0;
	}
	LIT(n); bn += 7; st(o, bb); o += (bn + 7) >> 3; size_t z = o - out;
	if (z >= n + 5) { out[0] = 1; out[1] = n; out[2] = 0; out[3] = ~n; out[4] = 0xFF; memcpy(out + 5, in, n); z = n + 5; } return z;
}
static void *cn(int l, int f, size_t h) { return malloc(1); } static void cf(void *p) { free(p); }
static size_t cr(void *p, const u8 *in, size_t n, u8 *out, size_t cap) { return n <= 64 ? tiny(in, n, out) : R_FAIL; }
static const int lv[] = { 1 }; static const library R = { "tiny2", "0", lv, 1, 1 << R_RAW, cn, cr, cf }; const library *library_get(void) { return &R; }
