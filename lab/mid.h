/* Experiment: a sorted, read-only index with parallel parse lanes. Included in a copy of libdeflate's deflate_compress.c,
 * in place of the lazy compressor's match finder and parse. Codes and output stay libdeflate's.
 *
 * Each 32 KB chunk is sorted by the hash of 4 bytes (one counting sort). The chunk before it stays as it was sorted then.
 * A search reads the 16 entries before its own in the new half and the last 16 of its bucket in the old half: one vector of
 * 32 candidates, compared on the 10 bytes stored beside the positions. Nothing is inserted while parsing, so several lanes
 * parse different parts of the chunk at once and hide each other's latency. */
#include <immintrin.h>
#include <time.h>
#define MC 32768
#ifndef MHB
#define MHB 14
#endif
#ifndef MLANES
#define MLANES 4
#endif
#ifndef MBLK
#define MBLK 2 /* chunks per block */
#endif
#ifndef MTHR
#define MTHR 4
#endif
#ifndef MNEW
#define MNEW 8
#endif
#ifndef MCOMMIT
#define MCOMMIT 16
#endif
#define MST (MC + 128)
static struct {
	_Alignas(64) u32 mul[MC + 64]; _Alignas(64) u16 cnt[(1 << MHB) + 32]; _Alignas(64) u32 tab[1 << MHB]; _Alignas(64) u32 sl[MC + 64]; _Alignas(64) u64 ent[MC + 64]; _Alignas(64) u64 half[2][MST]; u16 d3[MC + 64]; u32 h3[1 << 15];
	u8 slotof[32769]; struct deflate_sequence sq[MLANES][MC / 3 / MLANES * 2 + 64], out[MBLK * (MC / 3) + 256]; int init, cur; double t[8];
} md;
static forceinline u32 md4(const void *p) { u32 v; memcpy(&v, p, 4); return v; }
static forceinline u64 md8(const void *p) { u64 v; memcpy(&v, p, 8); return v; }
#ifdef AP_TIME
static double ap_now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
#define LAP(i) do { double n_ = ap_now(); md.t[i] += n_ - ap_t0; ap_t0 = n_; } while (0)
#define LAP0 double ap_t0 = ap_now()
#else
#define LAP(i)
#define LAP0
#endif
/* Sort the M positions from q on into the new half; the other half becomes the old one */
static __attribute__((noinline)) void md_build(const u8 *in, const u8 *q, u32 M) {
	const __m512i MUL = _mm512_set1_epi32(0x9E3779B1u); static const _Alignas(64) u8 ex[64] = {0,1,2,3,1,2,3,4,2,3,4,5,3,4,5,6,4,5,6,7,5,6,7,8,6,7,8,9,7,8,9,10,8,9,10,11,9,10,11,12,10,11,12,13,11,12,13,14,12,13,14,15,13,14,15,16,14,15,16,17,15,16,17,18}; const __m512i EX = _mm512_load_si512(ex);
	u32 i, *tab = md.tab, *mul = md.mul; u16 *cnt = md.cnt, base = q - in; LAP0;
	for (i = 0; i < M; i += 16) _mm512_store_si512(mul + i, _mm512_mullo_epi32(_mm512_permutexvar_epi8(EX, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(q + i)))), MUL));
	memset(cnt, 0, sizeof md.cnt); for (i = 0; i < M; i++) cnt[mul[i] >> (32 - MHB)]++;
	/* tab: next free place in the new half | end of the bucket in the old half << 16 */
	{ u32 a = 0; for (i = 0; i < 1 << MHB; i++) { tab[i] = a | tab[i] << 16; a += cnt[i]; } } LAP(0);
	md.cur ^= 1; u64 *H = md.half[md.cur] + 64, *O = md.half[!md.cur] + 64; const u32 bad = (u32)(u16)(base + 0x8000) << 16;
	{ static const _Alignas(64) u8 e8[64] = {0,0,0,0,4,5,6,7,0,0,0,0,5,6,7,8,0,0,0,0,6,7,8,9,0,0,0,0,7,8,9,10,0,0,0,0,8,9,10,11,0,0,0,0,9,10,11,12,0,0,0,0,10,11,12,13,0,0,0,0,11,12,13,14}; const __m512i E8 = _mm512_load_si512(e8), EIGHT = _mm512_set1_epi64(8 << 16), M0 = _mm512_set1_epi64(0xFFFF), M1 = _mm512_set1_epi64(0xFFFF0000u); __m512i P = _mm512_add_epi16(_mm512_set1_epi64((u64)base << 16), _mm512_set_epi64(7 << 16, 6 << 16, 5 << 16, 4 << 16, 3 << 16, 2 << 16, 1 << 16, 0));
	  for (i = 0; i < M; i += 8, P = _mm512_add_epi16(P, EIGHT)) { __m512i h = _mm512_cvtepu32_epi64(_mm256_loadu_si256((const void *)(mul + i))), v = _mm512_maskz_permutexvar_epi8(0xF0F0F0F0F0F0F0F0ull, E8, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(q + i)))); _mm512_store_si512(md.ent + i, _mm512_ternarylogic_epi64(v, P, _mm512_and_si512(h, M0), 0xFE)); } }
	LAP(1); for (i = 0; i < M; i++) { u32 b = mul[i] >> (32 - MHB), c = tab[b]; tab[b] = c + 1; md.sl[i] = c; H[c & 0xFFFF] = md.ent[i]; }
	for (i = 1; i <= 64; i++) H[-(int)i] = O[-(int)i] = bad; LAP(2);
#ifdef MD3
	for (i = 0; i < M; i++) { u32 v = md4(q + i) << 8, x = (v * 0x9E3779B1u) >> 17, a = q + i - in, c = md.h3[x], d = a - c; md.h3[x] = a; md.d3[i] = (d <= MD3) & (d != 0) & (md4(in + c) << 8 == v) ? d : 0; }
#endif
	LAP(3);
}
#define SEL(c, a, b) ({ u64 r_ = (u64)(a); __asm__("test %1, %1\n\tcmovz %2, %0" : "+r"(r_) : "r"((u64)(c)), "r"((u64)(b)) : "cc"); r_; })
#define GT(a, b) ({ long a_ = (a); u8 g_; __asm__("cmp %2, %1\n\tsetg %0" : "=q"(g_) : "r"(a_), "r"((long)(b)) : "cc"); (u64)g_; })
static forceinline u32 md_search(const u8 *q, u32 i, u32 *off) {
	u32 c = md.sl[i]; const u64 *a = md.half[md.cur] + 64 + (c & 0xFFFF), *b = md.half[!md.cur] + 64 + (c >> 16); const u8 *p = q + i; const u64 me = *a;
	const __m512i e = _mm512_set1_epi64(me), M4 = _mm512_set1_epi64(0x8000FFFF), M6 = _mm512_set1_epi64(0xFFFF8000FFFF), M8 = _mm512_set1_epi64(0xFFFFFFFF8000FFFF), A = _mm512_sub_epi16(e, _mm512_loadu_si512(a - 8)), B = _mm512_sub_epi16(e, _mm512_loadu_si512(b - 8));
#define TN(x, m) _mm512_testn_epi64_mask(x, m)
#if MNEW == 16
	const __m512i A2 = _mm512_sub_epi16(e, _mm512_loadu_si512(a - 16)), B2 = _mm512_sub_epi16(e, _mm512_loadu_si512(b - 16));
	__mmask32 w8 = _mm512_kunpackw(_mm512_kunpackb(TN(A, M8), TN(A2, M8)), _mm512_kunpackb(TN(B, M8), TN(B2, M8))), w6 = _mm512_kunpackw(_mm512_kunpackb(TN(A, M6), TN(A2, M6)), _mm512_kunpackb(TN(B, M6), TN(B2, M6))), w4 = _mm512_kunpackw(_mm512_kunpackb(TN(A, M4), TN(A2, M4)), _mm512_kunpackb(TN(B, M4), TN(B2, M4)));
	u64 w = _cvtmask64_u64(_mm512_kunpackd(w8, w6)); w = SEL(w, w, (u64)_cvtmask32_u32(w4)); u32 j = 63 - __builtin_clzll(w | 1); const u64 *ab = (const u64 *)SEL(j & 16, a - 32, b - 16); u32 d = (u16)((me >> 16) - (ab[j & 31] >> 16));
#else
	__mmask16 w8 = _mm512_kunpackb(TN(A, M8), TN(B, M8)), w6 = _mm512_kunpackb(TN(A, M6), TN(B, M6)), w4 = _mm512_kunpackb(TN(A, M4), TN(B, M4));
	u64 w = _cvtmask64_u64(_mm512_kunpackd(w8, _mm512_kunpackw(w6, w4))); u32 j = 63 - __builtin_clzll(w | 1); const u64 *ab = (const u64 *)SEL(j & 8, a - 16, b - 8); u32 d = (u16)((me >> 16) - (ab[j & 15] >> 16));
#endif
	d = SEL(w, d, 0); u64 y = ~(u64)_mm512_cmpeq_epi8_mask(_mm512_loadu_si512(p), _mm512_loadu_si512(p - d)); u32 L = __builtin_ctzll(y | 1ull << 63); L = SEL(w, L, 0);
	if (unlikely(L == 63)) L = lz_extend(p, p - d, 63, 258);
	*off = d; return SEL(L >> 2, L, 0);
}
static __attribute__((noinline)) u32 md_parse(struct libdeflate_compressor *c, const u8 *in, const u8 *q, u32 M, u32 n, struct deflate_sequence *out, u32 run0, u32 *nout) {
	struct { u32 i, end, run; struct deflate_sequence *s; } L[MLANES]; int act[MLANES], na = 0; u32 *fl = c->freqs.litlen, *fo = c->freqs.offset; static u32 hl[3][512];
	for (int k = 0; k < MLANES; k++) { L[k].i = (u64)M * k / MLANES; L[k].end = k == MLANES - 1 ? M : (u64)M * (k + 1) / MLANES; L[k].run = 0; L[k].s = md.sq[k]; if (L[k].i + 3 <= L[k].end) act[na++] = k; }
	while (na) for (int z = 0; z < na; z++) {
		int k = act[z]; u32 i = L[k].i, d0, d1, d2, l0 = md_search(q, i, &d0), l1 = md_search(q, i + 1, &d1), l2 = md_search(q, i + 2, &d2);
#ifdef MD3
#define T3(l, d, i) { u64 e = md.d3[i], g = !l & (e != 0); l = SEL(g, 3, l); d = SEL(g, e, d); }
		T3(l0, d0, i) T3(l1, d1, i + 1) T3(l2, d2, i + 2)
#endif
		long s0 = 4 * (long)l0 - (31 - __builtin_clz(d0 | 1)), s1 = 4 * (long)l1 - (31 - __builtin_clz(d1 | 1)) - 2, s2 = 4 * (long)l2 - (31 - __builtin_clz(d2 | 1)) - 6; u64 r = 0, g;
		g = GT(s1, s0); s0 = SEL(g, s1, s0); l0 = SEL(g, l1, l0); d0 = SEL(g, d1, d0); r = g; g = GT(s2, s0); s0 = SEL(g, s2, s0); l0 = SEL(g, l2, l0); d0 = SEL(g, d2, d0); r = SEL(g, 2, r);
		/* take the match if it starts here or is long; else step to where the better one starts */
		u32 mx = L[k].end - i - r; g = GT(l0, mx); l0 = SEL(g, mx, l0); u64 ok = GT(s0, MTHR - 1) & GT(l0, 2), any = ok & (GT(1, r) | GT(l0, MCOMMIT - 1)); l0 = SEL(any, l0, 0); r = SEL(ok, r, 3); u32 os = md.slotof[SEL(any, d0, 1)];
		struct deflate_sequence *s = L[k].s; u32 run = L[k].run + r; s->litrunlen_and_length = run | l0 << SEQ_LENGTH_SHIFT; s->offset = d0; s->offset_slot = os; L[k].s = s + any; L[k].run = SEL(any, 0, run);
		const u8 *p = q + i; hl[0][SEL(r, p[0], 256)]++; hl[1][SEL(r >> 1, p[1], 256)]++; hl[2][SEL(GT(r, 2), p[2], 256)]++; fl[SEL(any, DEFLATE_FIRST_LEN_SYM + deflate_length_slot[l0], 287)]++; fo[SEL(any, os, 31)]++;
		L[k].i = i += r + l0; if (unlikely(i + 3 > L[k].end)) act[z--] = act[--na];
	}
	u32 run = run0; struct deflate_sequence *o = out;
	for (int k = 0; k < MLANES; k++) { u32 m = L[k].s - md.sq[k]; if (m) { memcpy(o, md.sq[k], m * sizeof *o); o->litrunlen_and_length += run; o += m; run = 0; } run += L[k].run; for (u32 i = L[k].i; i < L[k].end; i++) fl[q[i]]++, run++; }
	for (u32 i = M; i < n; i++) fl[q[i]]++, run++;
	for (int i = 0; i < 256; i++) fl[i] += hl[0][i] + hl[1][i] + hl[2][i]; memset(hl, 0, sizeof hl); fl[287] = fo[31] = 0; *nout = o - out; return run;
}
static void deflate_compress_mid(struct libdeflate_compressor *restrict c, const u8 *in, size_t in_nbytes, struct deflate_output_bitstream *os) {
	const u8 *end = in + in_nbytes, *q = in; if (!md.init) { md.init = 1; for (int s = 0; s < 30; s++) for (u32 k = deflate_offset_slot_base[s]; k < (s < 29 ? deflate_offset_slot_base[s + 1] : 32769); k++) md.slotof[k] = s; }
	memset(md.tab, 0, sizeof md.tab); memset(md.h3, 0, sizeof md.h3); 
	do {
		const u8 *bb = q; u32 run = 0; struct deflate_sequence *o = md.out; deflate_reset_symbol_frequencies(c);
		for (int k = 0; k < MBLK && q < end; k++) { u32 n = MIN(MC, end - q), M = end - q >= n + 80 ? n : end - q > 80 ? end - q - 80 : 0, m; md_build(in, q, M); LAP0; run = md_parse(c, in, q, M, n, o, run, &m); o += m; q += n; LAP(4); }
		LAP0; o->litrunlen_and_length = run; deflate_finish_block(c, os, bb, q - bb, md.out, q == end); LAP(5);
	} while (q != end && !os->overflow);
#ifdef AP_TIME
	{ static size_t tot; tot += in_nbytes; if (getenv("AP_REPORT")) fprintf(stderr, "ns/KB: count %.0f entries %.0f scatter %.0f len3 %.0f parse %.0f write %.0f\n", md.t[0]*1024/tot, md.t[1]*1024/tot, md.t[2]*1024/tot, md.t[3]*1024/tot, md.t[4]*1024/tot, md.t[5]*1024/tot); }
#endif
}
