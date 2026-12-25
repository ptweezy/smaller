/* Experiment: raw DEFLATE for up to 64 bytes with everything in registers (AVX-512 VBMI, BITALG/VPOPCNTDQ), as a library for the benchmark.
 * No hash table: the input is compared with all of its shifted copies, one bit mask per distance. That finds every match there is.
 * Output is one static block, or a stored one if that is smaller. */
#include "library.h"
#include <immintrin.h>
#include <string.h>
#include <stdlib.h>
typedef uint8_t u8; typedef uint16_t u16; typedef uint32_t u32; typedef uint64_t u64;
#define FI static inline __attribute__((always_inline))
static u32 LT[72], OT[72]; static _Alignas(64) u64 LIM[64]; static _Alignas(64) u8 iota[64], KEY0[64][1]; static _Alignas(64) u64 DK[64];
static u32 rev(u32 c, int n) { u32 r = 0; while (n--) r = r << 1 | (c & 1), c >>= 1; return r; }
__attribute__((constructor)) static void init(void) {
	static const u8 le[29] = {0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0}; int L = 3;
	for (int s = 0; s < 28 && L < 72; s++) for (int e = 0; e < 1 << le[s] && L < 72; e++, L++) LT[L] = (rev(s + 1, 7) | e << 7) | (7 + le[s]) << 24;
	int d = 1; for (int s = 0; s < 30 && d < 72; s++) { int x = s < 4 ? 0 : s / 2 - 1; for (int e = 0; e < 1 << x && d < 72; e++, d++) OT[d] = (rev(s, 5) | e << 5) | (5 + x) << 24; }
	for (int i = 0; i < 64; i++) { LIM[i] = i ? ~0ull << i : 0; iota[i] = i; DK[i] = 63 - i; }
}
FI void put(u8 *out, u64 *b, u64 v, u32 n) { u8 *p = out + (*b >> 3); u32 s = *b & 7; u64 w; memcpy(&w, p, 8); w = _bzhi_u64(w, s) | v << s; memcpy(p, &w, 8); *b += n; }
/* r literals from src: 8-bit codes only (all bytes < 144): the bit-reversed codes, shifted as one long string */
FI void lits8(u8 *out, u64 *b, __m512i codes, u32 r) {
	u8 *p = out + (*b >> 3); u32 s = *b & 7; const __m512i Z = _mm512_setzero_si512();
	__m512i lo = _mm512_sll_epi64(codes, _mm_cvtsi32_si128(s)), hi = _mm512_srl_epi64(_mm512_alignr_epi64(codes, Z, 7), _mm_cvtsi32_si128(64 - s)); __m512i y = _mm512_or_si512(lo, hi);
	y = _mm512_or_si512(y, _mm512_zextsi128_si512(_mm_cvtsi32_si128(_bzhi_u32(*p, s)))); u8 top = _mm_extract_epi8(_mm512_castsi512_si128(_mm512_permutexvar_epi8(_mm512_set1_epi8(63), codes)), 0);
	_mm512_storeu_si512(p, y); p[64] = s ? top >> (8 - s) : 0; *b += 8 * r;
}
/* any literals: codes of 8 or 9 bits, joined in pairs, then in fours */
FI void lits9(u8 *out, u64 *b, const u8 *src, u32 r) {
	for (u32 o = 0; o < r; o += 32) {
		u32 m = r - o >= 32 ? ~0u : _bzhi_u32(~0u, r - o); __m256i v = _mm256_maskz_loadu_epi8(m, src + o); const __m256i RV = _mm256_set1_epi64x(0x8040201008040201ull);
		__mmask32 big = _mm256_mask_cmpge_epu8_mask(m, v, _mm256_set1_epi8((char)144)); __m256i c8 = _mm256_gf2p8affine_epi64_epi8(_mm256_mask_mov_epi8(_mm256_add_epi8(v, _mm256_set1_epi8(0x30)), big, v), RV, 0);
		__m512i c = _mm512_maskz_cvtepu8_epi16(m, c8), l = _mm512_maskz_set1_epi16(m, 8); c = _mm512_mask_add_epi16(c, big, _mm512_add_epi16(c, c), _mm512_set1_epi16(1)); l = _mm512_mask_add_epi16(l, big, l, _mm512_set1_epi16(1));
		const __m512i M16 = _mm512_set1_epi32(0xFFFF), M32 = _mm512_set1_epi64(0xFFFFFFFF);
		__m512i l0 = _mm512_and_si512(l, M16), l1 = _mm512_srli_epi32(l, 16); c = _mm512_or_si512(_mm512_and_si512(c, M16), _mm512_sllv_epi32(_mm512_srli_epi32(c, 16), l0)); l = _mm512_add_epi32(l0, l1);
		l0 = _mm512_and_si512(l, M32); l1 = _mm512_srli_epi64(l, 32); c = _mm512_or_si512(_mm512_and_si512(c, M32), _mm512_sllv_epi64(_mm512_srli_epi64(c, 32), l0)); l = _mm512_add_epi64(l0, l1);
		_Alignas(64) u64 C[8], N[8]; _mm512_store_si512(C, c); _mm512_store_si512(N, l); u32 k = (r - o + 3) >> 2; if (k > 8) k = 8; for (u32 i = 0; i < k; i++) put(out, b, C[i], N[i]);
	}
}
static size_t tiny(const u8 *in, size_t n, u8 *out) {
	__mmask64 nm = _bzhi_u64(~0ull, n); const __m512i x = _mm512_maskz_loadu_epi8(nm, in), I0 = _mm512_load_si512(iota), ONE = _mm512_set1_epi8(1);
	__m512i any = _mm512_setzero_si512(), E[8]; _Alignas(64) u64 eq[64]; __m512i I = I0; eq[0] = 0;
	u32 dn = n > 3 ? n - 3 : 0, g = (dn >> 3) + 1; /* distances up to n - 3 */
	for (u32 d = 1; d < 8 * g; d++) { I = _mm512_sub_epi8(I, ONE); eq[d] = _cvtmask64_u64(_mm512_cmpeq_epi8_mask(x, _mm512_permutexvar_epi8(I, x))); }
	const __m512i NM = _mm512_set1_epi64(nm);
	for (u32 j = 0; j < g; j++) { __m512i e = _mm512_ternarylogic_epi64(_mm512_loadu_si512(eq + 8 * j), _mm512_load_si512(LIM + 8 * j), NM, 0x80); E[j] = e; any = _mm512_or_si512(any, _mm512_ternarylogic_epi64(e, _mm512_srli_epi64(e, 1), _mm512_srli_epi64(e, 2), 0x80)); }
	u64 a3 = _mm512_reduce_or_epi64(any), hi = _cvtmask64_u64(_mm512_cmpge_epu8_mask(x, _mm512_set1_epi8((char)144))), b = 3; u32 p = 0; out[0] = 3; /* final, static */
	const __m512i codes = _mm512_gf2p8affine_epi64_epi8(_mm512_add_epi8(x, _mm512_set1_epi8(0x30)), _mm512_set1_epi64(0x8040201008040201ull), 0);
#define RUN(r) do { u32 r_ = (r); if (r_) { if (!(_bzhi_u64(hi >> p, r_))) lits8(out, &b, _mm512_permutexvar_epi8(_mm512_add_epi8(I0, _mm512_set1_epi8(p)), codes), r_); else lits9(out, &b, in + p, r_); } } while (0)
	while (a3) {
		u32 q = __builtin_ctzll(a3); __m512i best = _mm512_setzero_si512(); const __m128i Q = _mm_cvtsi32_si128(q); u32 jn = (q >> 3) + 1; if (jn > g) jn = g;
		for (u32 j = 0; j < jn; j++) { __m512i t = _mm512_andnot_si512(_mm512_srl_epi64(E[j], Q), _mm512_set1_epi64(-1)), l = _mm512_popcnt_epi64(_mm512_andnot_si512(t, _mm512_add_epi64(t, _mm512_set1_epi64(-1)))); best = _mm512_max_epu64(best, _mm512_or_si512(_mm512_slli_epi64(l, 6), _mm512_load_si512(DK + 8 * j))); }
		u32 k = _mm512_reduce_max_epu64(best), L = k >> 6, d = 63 - (k & 63); RUN(q - p); u32 t = LT[L], o = OT[d], nl = t >> 24; put(out, &b, (t & 0xFFFFFF) | (u64)(o & 0xFFFFFF) << nl, nl + (o >> 24)); p = q + L; a3 = p < 64 ? a3 >> p << p : 0;
	}
	RUN(n - p); put(out, &b, 0, 7); size_t z = (b + 7) >> 3;
	if (z >= n + 5) { out[0] = 1; out[1] = n; out[2] = 0; out[3] = ~n; out[4] = 0xFF; _mm512_mask_storeu_epi8(out + 5, nm, x); z = n + 5; } return z;
}
static void *cn(int l, int f, size_t h) { return malloc(1); } static void cf(void *p) { free(p); }
static size_t cr(void *p, const u8 *in, size_t n, u8 *out, size_t cap) { return n <= 64 ? tiny(in, n, out) : R_FAIL; }
static const int lv[] = { 1 }; static const library R = { "tiny", "0", lv, 1, 1 << R_RAW, cn, cr, cf }; const library *library_get(void) { return &R; }
