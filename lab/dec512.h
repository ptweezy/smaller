/* Prototype decoder body for AVX-512 (VBMI2): speculative lanes in SIMD, then replay.
 * Throwaway code for the design study; tables are built from already parsed code lengths. */
#include "tokens.h"
#include <immintrin.h>
#ifndef NG
#define NG 3
#endif
#define NLANE (8 * NG)
#define KMAX 1024
#define NOINL __attribute__((noinline))
#define INL static inline __attribute__((always_inline))
#define UNL(x) __builtin_expect(!!(x), 0)
typedef __m512i V;
#define Q(x) _mm512_set1_epi64(x)
#define AND _mm512_and_si512
#define LB 12
/* litlen entry: [4:0] bits, [6] match, [7] special (long length or length bits outside the table),
 *               [15:8] lit1, [23:16] lit2, [29:24] output bytes, [31:30] literals; 0 = stop */
typedef struct {
	uint32_t L[1 << LB] __attribute__((aligned(64))); uint8_t ds[256], n2[64], cl[64]; uint16_t msk[32], base[32];
	uint16_t sl[1 << 15], sd[1 << 15]; uint8_t nl[1 << 15], nd[1 << 15]; double bps;
} dtab;
typedef struct { uint16_t lits, off1, adv; uint8_t nl, bits; } rec;	/* off1 = offset-1; adv bit 15 = special */
static struct { double steps, useful, rounds, lanes, special, stuck, broken; } st;
#ifndef DUMMYOFF
#define DUMMYOFF 32767
#endif
#include "cyc.h"
static double tl, tr, ts;
static void dt_build(dtab *t, const uint8_t *ll, const uint8_t *dl) {
	T_dec *d = malloc(sizeof *d); T_build(d, ll, 286); memcpy(t->sl, d->sym, sizeof t->sl); memcpy(t->nl, d->len, sizeof t->nl); T_build(d, dl, 30); memcpy(t->sd, d->sym, sizeof t->sd); memcpy(t->nd, d->len, sizeof t->nd); free(d);
	for (uint32_t i = 0; i < 1u << LB; i++) {
		uint32_t n = t->nl[i], s = t->sl[i], b = 0, nl = 0, lits = 0, e = 0;
		if (!n || n > LB || s == 256) { t->L[i] = 0; continue; }
		if (s < 256) { lits = s; nl = 1; b = n; uint32_t j = i >> n, n2 = t->nl[j], s2 = t->sl[j]; if (n2 && n + n2 <= LB && s2 != 256) { if (s2 < 256) { lits |= s2 << 8; nl = 2; b += n2; s = 0; } else { s = s2; n = n2; } } else s = 0; }
		if (s > 256) { uint32_t x = T_lext[s - 257], len = T_lbase[s - 257], sp = 0, at = b + n; if (at + x <= LB) len += (i >> at) & ((1u << x) - 1); else sp = 1; if (len > 32) sp = 1; b = at + x; e = 64 | (sp ? 128 : (nl + len) << 24); } else e = nl << 24;
		t->L[i] = e | b | lits << 8 | nl << 30;
	}
	for (int i = 0; i < 256; i++) t->ds[i] = !t->nd[i] || t->nd[i] > 8 || t->sd[i] > 29 ? 30 : (uint8_t)t->sd[i];
	memset(t->n2, 0, 64); memset(t->cl, 0, 64); memset(t->msk, 0, 64); memset(t->base, 0, 64);
	for (int s = 0; s < 30; s++) { t->n2[s] = dl[s] + T_dext[s]; t->cl[s] = dl[s]; t->msk[s] = (uint16_t)((1u << T_dext[s]) - 1); t->base[s] = T_dbase[s] - 1; } t->n2[30] = 128; t->base[31] = DUMMYOFF;
}
static __mmask8 all8 = 0xFF;
#define GATH(idx, b, sc) _mm512_mask_i64gather_epi64(_mm512_setzero_si512(), m8, idx, b, sc)
static const uint8_t MS[8] = { 8, 16, 0, 0, 24, 0, 30, 0 }, MM[8] = { 255, 255, 0, 0, 63, 128, 3, 0 };
/* run every lane for n steps (a multiple of 16), records go lane by lane */
static NOINL void lanes(const dtab *t, const uint8_t *in, uint64_t *pp, rec (*R)[KMAX], uint64_t (*snap)[NLANE], uint8_t *dead, int k0, int n) {
	V P[NG], T0 = _mm512_load_si512(t->ds), T1 = _mm512_loadu_si512(t->ds + 64), T2 = _mm512_loadu_si512(t->ds + 128), T3 = _mm512_loadu_si512(t->ds + 192);
	V N2 = _mm512_loadu_si512(t->n2), CL = _mm512_loadu_si512(t->cl), MSK = _mm512_castsi256_si512(_mm256_loadu_si256((void *)t->msk)), BASE = _mm512_castsi256_si512(_mm256_loadu_si256((void *)t->base));
	MSK = _mm512_loadu_si512(t->msk); BASE = _mm512_loadu_si512(t->base);
	V c7 = Q(7), cL = Q((1 << LB) - 1), c31 = Q(31), c64 = Q(64), c128 = Q(128), ms = Q(*(uint64_t *)MS), mm = Q(*(uint64_t *)MM), so = _mm512_set1_epi64(0), ub; V tmp[NG][8], last[NG]; __mmask8 m8 = *(volatile __mmask8 *)&all8;
	const __mmask64 k01 = 0x0101010101010101ull, k80 = 0x8080808080808080ull; { uint8_t a[64], b[64]; for (int i = 0; i < 64; i++) { a[i] = (i & 7) == 2 ? (i & 8) : (i & 7) == 3 ? (i & 8) + 1 : 128; b[i] = (uint8_t)(i & ~7); } so = _mm512_loadu_si512(a); ub = _mm512_loadu_si512(b); }
	for (int g = 0; g < NG; g++) P[g] = _mm512_loadu_si512(pp + 8 * g);
	for (int k = k0; k < k0 + n; k += 8) {
		if (!(k & 15)) for (int g = 0; g < NG; g++) _mm512_storeu_si512(snap[k >> 4] + 8 * g, P[g]);
		for (int j = 0; j < 8; j++) for (int g = 0; g < NG; g++) {
			V p = P[g], B = _mm512_srlv_epi64(GATH(_mm512_srli_epi64(p, 3), in, 1), AND(p, c7)), e = GATH(AND(B, cL), t->L, 4), n1 = AND(e, c31), C = _mm512_srlv_epi64(B, n1);
			V s = _mm512_mask_blend_epi8(_mm512_movepi8_mask(C), _mm512_permutex2var_epi8(T0, C, T1), _mm512_permutex2var_epi8(T2, C, T3));
			s = _mm512_mask_mov_epi64(c31, _mm512_test_epi64_mask(e, c64), s);
			V n2 = _mm512_maskz_permutexvar_epi8(k01, s, N2); __mmask8 ok = _mm512_testn_epi64_mask(n2, c128); V u = _mm512_maskz_add_epi64(ok, n1, n2);
			P[g] = _mm512_add_epi64(p, u); last[g] = u;
			V o = _mm512_ternarylogic_epi64(_mm512_srlv_epi64(C, _mm512_maskz_permutexvar_epi8(k01, s, CL)), _mm512_permutexvar_epi16(s, MSK), _mm512_permutexvar_epi16(s, BASE), 0xEA);
			V r = _mm512_maskz_ternarylogic_epi64(ok, _mm512_multishift_epi64_epi8(ms, e), mm, _mm512_shuffle_epi8(o, so), 0xEA);
			tmp[g][j] = _mm512_mask_permutexvar_epi8(r, k80, ub, u);
		}
		for (int g = 0; g < NG; g++) {	/* 8 x 8 transpose: one lane's 8 records per store */
			V *a = tmp[g], b[8], c[8];
			for (int i = 0; i < 4; i++) { b[2 * i] = _mm512_unpacklo_epi64(a[2 * i], a[2 * i + 1]); b[2 * i + 1] = _mm512_unpackhi_epi64(a[2 * i], a[2 * i + 1]); }
			for (int i = 0; i < 2; i++) for (int h = 0; h < 2; h++) { c[4 * i + h] = _mm512_shuffle_i64x2(b[4 * i + h], b[4 * i + 2 + h], 0x88); c[4 * i + 2 + h] = _mm512_shuffle_i64x2(b[4 * i + h], b[4 * i + 2 + h], 0xDD); }
			for (int h = 0; h < 4; h++) { _mm512_storeu_si512(&R[8 * g + h][k], _mm512_shuffle_i64x2(c[h], c[4 + h], 0x88)); _mm512_storeu_si512(&R[8 * g + 4 + h][k], _mm512_shuffle_i64x2(c[h], c[4 + h], 0xDD)); }
		}
		if (k & 8) for (int g = 0; g < NG; g++) {
			unsigned m = _mm512_testn_epi64_mask(last[g], last[g]); if (!UNL(m)) continue;
			_mm512_storeu_si512(pp + 8 * g, P[g]);
			do {	/* a code the tables do not hold: one token with the full tables, in place of the empty last record */
				int l = 8 * g + __builtin_ctz(m); m &= m - 1; if (dead[l]) continue; uint64_t p = pp[l], w; memcpy(&w, in + (p >> 3), 8); w >>= p & 7; int a = t->nl[w & 32767], y = t->sl[w & 32767]; rec r = { 0 };
				st.stuck++; if (!a || y == 256) { dead[l] = a ? 1 : 2; continue; }
				if (y < 256) r = (rec){ (uint16_t)y, DUMMYOFF, 1, 1, (uint8_t)a }; else { a += T_lext[y - 257]; w >>= a; int x = t->nd[w & 32767]; if (!x || t->sd[w & 32767] > 29) { dead[l] = 2; continue; } r = (rec){ 0, 0, 0x8000, 0, (uint8_t)(a + x + T_dext[t->sd[w & 32767]]) }; }
				R[l][k + 7] = r; pp[l] = p + r.bits;
			} while (m);
			P[g] = _mm512_loadu_si512(pp + 8 * g);
		}
	}
	for (int g = 0; g < NG; g++) _mm512_storeu_si512(pp + 8 * g, P[g]);
}
static uint8_t rep[33][32] __attribute__((aligned(64)));
#define L32(p) _mm256_loadu_si256((const void *)(p))
#define S32(p, v) _mm256_storeu_si256((void *)(p), v)
/* everything unusual: decode the record's tokens again from the bit stream */
static NOINL uint8_t *special(const dtab *t, const uint8_t *in, const rec *r, uint8_t *o, uint64_t p) {
	unsigned len, d;
	if (r->adv & 0x8000) {
		uint64_t w; memcpy(&w, in + (p >> 3), 8); w >>= p & 7;
		for (;;) { int a = t->nl[w & 32767], y = t->sl[w & 32767]; w >>= a; if (y < 256) { *o++ = (uint8_t)y; continue; } y -= 257; len = T_lbase[y] + ((unsigned)w & ((1u << T_lext[y]) - 1)); w >>= T_lext[y]; break; }
		int a = t->nd[w & 32767], y = t->sd[w & 32767]; w >>= a; d = T_dbase[y] + ((unsigned)w & ((1u << T_dext[y]) - 1));
	} else { memcpy(o, &r->lits, 2); o += r->nl; len = r->adv - r->nl; d = r->off1 + 1u; }
	uint8_t *e = o + len; const uint8_t *f = o - d;
	if (d >= 32) { do { S32(o, L32(f)); o += 32; f += 32; } while (o < e); return e; }
	__m256i v = _mm256_permutexvar_epi8(L32(rep[d]), L32(f)); size_t sp = 32 - 32 % d; do { S32(o, v); o += sp; } while (o < e); return e;
}
static NOINL uint8_t *replay(const dtab *t, const uint8_t *in, const rec *base, int a, int b, uint8_t *o, uint64_t (*snap)[NLANE], int lane) {
	const rec *r = base + a, *e = base + b;
	while (r < e) {
		unsigned adv = r->adv, off1 = r->off1; memcpy(o, &r->lits, 2); uint8_t *q = o + r->nl;
		if (UNL(off1 < adv)) { int k = (int)(r - base); uint64_t p = 0; if (adv & 0x8000) { p = snap[k >> 4][lane]; for (int i = k & ~15; i < k; i++) p += base[i].bits; } o = special(t, in, r, o, p); r++; st.special++; continue; }
		S32(q, L32(q - 1 - off1)); o += adv; r++;
	}
	return o;
}
/* where does lane i (from step a on) fall into step with lane i+1? */
static int sync_at(const rec *A, int ka, uint64_t (*snap)[NLANE], int lane, uint64_t s1, const rec *B, int kb, int *u, int *w) {
	uint64_t bm[32] = { 0 }; uint16_t at[2048]; unsigned p = 0; int i;
	for (i = 0; i < kb && p < 2048; i++) { bm[p >> 6] |= 1ull << (p & 63); at[p] = (uint16_t)i; p += B[i].bits; }
	int c = ka >> 4; while (c > 0 && snap[c - 1][lane] >= s1) c--; if (c) c--;	/* last snapshot before the border */
	uint64_t q = snap[c][lane];
	for (i = c << 4; i < ka; i++) { if (q >= s1) { if (q - s1 >= 2048) return 0; if (bm[(q - s1) >> 6] >> ((q - s1) & 63) & 1) { *u = i; *w = at[q - s1]; return 1; } } q += A[i].bits; }
	return 0;
}
/* decode one block's tokens starting at bit p; returns the output end */
static uint8_t *block(const dtab *t, const uint8_t *in, uint64_t p, uint64_t limit, uint8_t *o, double *bps, int K, double slack, uint64_t *endp) {
	static rec R[NLANE][KMAX] __attribute__((aligned(4096))); static uint64_t snap[KMAX / 16 + 1][NLANE]; uint64_t P[NLANE], s[NLANE + 1]; uint8_t dead[NLANE];
	for (;;) {
		uint64_t S = (uint64_t)(K * *bps * slack); st.rounds++;
		for (int i = 0; i < NLANE; i++) { s[i] = P[i] = p + (uint64_t)i * S; dead[i] = 0; if (P[i] > limit) { P[i] = limit; dead[i] = 3; } }
		int k = K, a = 0, done = 0; { double x = ns_now(); lanes(t, in, P, R, snap, dead, 0, K); tl += ns_now() - x; } double b0 = (double)(P[0] - p) / K; if (!dead[0]) *bps = b0;
		for (int i = 0; i < NLANE; i++) {
			int u, w;
			for (;;) {
				if (i == NLANE - 1 || dead[i + 1] == 3) { u = k; w = -1; break; }
				if (sync_at(R[i], k, snap, i, s[i + 1], R[i + 1], k < 128 ? k : 128, &u, &w)) break;
				if (dead[i] || k + 32 > KMAX) { u = k; w = -1; break; }
				{ double x = ns_now(); lanes(t, in, P, R, snap, dead, k, 32); tl += ns_now() - x; } k += 32;
			}
			{ double x = ns_now(); o = replay(t, in, R[i], a, u, o, snap, i); tr += ns_now() - x; } st.useful += u - a; if (w < 0) { p = P[i]; done = dead[i]; if (i < NLANE - 1 && !done) st.broken++; st.lanes += i + 1; break; } a = w;
		}
		st.steps += k * NLANE; if (done == 1) { *endp = p; return o; } if (done) return 0;
	}
}
