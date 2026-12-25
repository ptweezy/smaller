/* Prototype decoder body with scalar lanes (all machines). Table entries are record templates,
 * so a step is: load bits, litlen entry, offset entry (masked), one 8-byte store.
 * One segment per lane per block; the block's size is estimated from its code lengths.
 *   decs LEVEL PREDICTED_TOKENS FILES... */
#include "tokens.h"
#include "cyc.h"
#include "zlib.h"
#if defined(__x86_64__)
#include <immintrin.h>
#define LOWB(x, n) _bzhi_u64(x, (unsigned)(n))
#define L32(p) _mm256_loadu_si256((const void *)(p))
#define S32(p, v) _mm256_storeu_si256((void *)(p), v)
#define CP32(d, s) S32(d, L32(s))
#else
#include <arm_neon.h>
#define LOWB(x, n) ((x) & ((1ull << ((n) & 63)) - 1))
#define CP32(d, s) vst1q_u8_x2(d, vld1q_u8_x2(s))
#endif
#ifndef N
#define N 6
#endif
#ifndef LB
#define LB 12
#endif
#ifndef DB
#define DB 9
#endif
#ifndef KMAX
#define KMAX 1024
#endif
#define NOINL __attribute__((noinline))
#define UNL(x) __builtin_expect(!!(x), 0)
#define DUMMY 32767u
/* record: [15:0] literals, [31:16] offset-1, [47:32] output bytes (bit 47 = special), [54:48] literals count, bit 55 = match, [63:56] bits */
typedef uint64_t rec;
#define RARE (1ull << 54)
typedef struct { uint64_t L[1 << LB] __attribute__((aligned(64))), D[1 << DB]; uint16_t sl[1 << 15], sd[1 << 15]; uint8_t nl[1 << 15], nd[1 << 15], ds[256], n2[64], cl[64]; uint16_t msk[32], base[32]; double ebits, estep; } dtab;
static struct { double steps, useful, rounds, special, stuck, broken; } st; static double tl, tr;
static void dt_build(dtab *t, const uint8_t *ll, const uint8_t *dl) {
	T_dec *d = malloc(sizeof *d); T_build(d, ll, 286); memcpy(t->sl, d->sym, sizeof t->sl); memcpy(t->nl, d->len, sizeof t->nl); T_build(d, dl, 30); memcpy(t->sd, d->sym, sizeof t->sd); memcpy(t->nd, d->len, sizeof t->nd); free(d);
	double es = 0;
	for (uint32_t i = 0; i < 1u << LB; i++) {
		uint64_t n = t->nl[i], s = t->sl[i], b = 0, nl = 0, lits = 0, adv = 0, m = 0, off = DUMMY; if (!n || n > LB || s == 256) { t->L[i] = (uint64_t)DUMMY << 16 | RARE; continue; }
		if (s < 256) { lits = s; nl = 1; b = n; uint32_t j = i >> n; uint64_t n2 = t->nl[j], s2 = t->sl[j]; if (n2 && n + n2 <= LB && s2 != 256) { if (s2 < 256) { lits |= s2 << 8; nl = 2; b += n2; s = 0; } else { s = s2; n = n2; } } else s = 0; }
		adv = nl; if (s > 256) { uint64_t x = T_lext[s - 257], len = T_lbase[s - 257], at = b + n; int sp = 0; if (at + x <= LB) len += (i >> at) & ((1u << x) - 1); else sp = 1; adv = sp ? 0x8000 | x << 12 | at << 8 | (len - 3) : len > 32 ? 0x8000 | (len - 3) : nl + len; b = at + x; m = 1; off = 0; }
		t->L[i] = lits | off << 16 | adv << 32 | nl << 48 | m << 55 | b << 56; es += (double)b;
	}
	/* offset entry: [5:0] 16 - code length, [15:8] 16 + extra bits (end of the wanted field after the shift), [30:16] base-1, [63:56] bits */
	for (uint32_t i = 0; i < 1u << DB; i++) { uint64_t n = t->nd[i], s = t->sd[i]; t->D[i] = !n || n > DB || s > 29 ? RARE : (16 - n) | (16 + (uint64_t)T_dext[s]) << 8 | (uint64_t)(T_dbase[s] - 1) << 16 | (n + T_dext[s]) << 56; }
	for (int i = 0; i < 256; i++) t->ds[i] = !t->nd[i] || t->nd[i] > 8 || t->sd[i] > 29 ? 30 : (uint8_t)t->sd[i]; memset(t->n2, 0, 64); memset(t->cl, 0, 64); memset(t->msk, 0, 64); memset(t->base, 0, 64);
	for (int s = 0; s < 30; s++) { t->n2[s] = dl[s] + T_dext[s]; t->cl[s] = dl[s]; t->msk[s] = (uint16_t)((1u << T_dext[s]) - 1); t->base[s] = T_dbase[s] - 1; } t->n2[30] = 128;
	double e = 0, pm = 0, ed = 0; for (int s = 0; s < 286; s++) if (ll[s]) { double p = 1.0 / (1 << ll[s]); e += p * (ll[s] + (s > 256 ? T_lext[s - 257] : 0)); if (s > 256) pm += p; } for (int s = 0; s < 30; s++) if (dl[s]) ed += (dl[s] + T_dext[s]) / (double)(1 << dl[s]); t->ebits = e + pm * ed; t->estep = es / (1 << LB) + pm * ed;
}
static inline uint64_t rd(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }
/* a rare litlen code leaves a record with 0 bits (the lane stands still); a rare offset code leaves offset-1 = 0xFFFF */
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7), e = L[b & ((1u << LB) - 1)], c = b >> (e >> 56), d = D[c & ((1u << DB) - 1)] & (uint64_t)((int64_t)(e << 8) >> 63); \
	uint64_t x = LOWB(c << (d & 63), d >> 8 & 255), r = e + ((d | x) & ~0xFFFFull); any |= r; R[k * KMAX + i] = r; p##k += r >> 56; } while (0)
static uint64_t park;	/* finished lanes are parked in zeros behind the input: the all-zero code is always valid */
static NOINL uint64_t fix(const dtab *t, const uint8_t *in, uint64_t p, rec *r, int *dead, uint64_t *endp) {
	p -= *r >> 56; uint64_t w = rd(in + (p >> 3)) >> (p & 7); int a = t->nl[w & 32767], y = t->sl[w & 32767]; st.stuck++;
	if (!a || y == 256) goto dead; if (y < 256) { *r = (uint64_t)y | (uint64_t)DUMMY << 16 | 1ull << 32 | 1ull << 48 | (uint64_t)a << 56; return p + a; }
	y -= 257; w >>= a; unsigned len = T_lbase[y] + ((unsigned)w & ((1u << T_lext[y]) - 1)); a += T_lext[y]; w >>= T_lext[y]; int x = t->nd[w & 32767], z = t->sd[w & 32767]; if (!x || z > 29) { a = 0; goto dead; }
	uint64_t off1 = T_dbase[z] - 1 + ((w >> x) & ((1u << T_dext[z]) - 1)); a += x + T_dext[z]; *r = off1 << 16 | (uint64_t)(len > 32 ? 0x8000 | (len - 3) : len) << 32 | 1ull << 55 | (uint64_t)a << 56; return p + a;
dead:	*r = (uint64_t)DUMMY << 16; *dead = a ? 1 : 2; *endp = p; return park;
}
typedef __m512i V;
#define Q(x) _mm512_set1_epi64(x)
#define AND _mm512_and_si512
#define NG (N / 8)
static __mmask8 all8 = 0xFF;
#define GATH(idx, b, sc) _mm512_mask_i64gather_epi64(_mm512_setzero_si512(), m8, idx, b, sc)
static NOINL void run(const dtab *t, const uint8_t *in, uint64_t *pp, rec *R, int k0, int n, int *dead, uint64_t *endp) {
	V P[NG], T0 = _mm512_loadu_si512(t->ds), T1 = _mm512_loadu_si512(t->ds + 64), T2 = _mm512_loadu_si512(t->ds + 128), T3 = _mm512_loadu_si512(t->ds + 192), N2 = _mm512_loadu_si512(t->n2), CL = _mm512_loadu_si512(t->cl), MSK = _mm512_loadu_si512(t->msk), BASE = _mm512_loadu_si512(t->base);
	V c7 = Q(7), cL = Q((1 << LB) - 1), c31 = Q(31), cM = Q(1ull << 55), c128 = Q(128); V tmp[NG][8], last[NG]; __mmask8 m8 = *(volatile __mmask8 *)&all8; const __mmask64 k01 = 0x0101010101010101ull; const __mmask32 w01 = 0x11111111u;
	for (int g = 0; g < NG; g++) P[g] = _mm512_loadu_si512(pp + 8 * g);
	for (int k = k0; k < k0 + n; k += 8) {
		for (int j = 0; j < 8; j++) for (int g = 0; g < NG; g++) {
			V p = P[g], B = _mm512_srlv_epi64(GATH(_mm512_srli_epi64(p, 3), in, 1), AND(p, c7)), e = GATH(AND(B, cL), t->L, 8), n1 = _mm512_srli_epi64(e, 56), C = _mm512_srlv_epi64(B, n1);
			V s = _mm512_mask_blend_epi8(_mm512_movepi8_mask(C), _mm512_permutex2var_epi8(T0, C, T1), _mm512_permutex2var_epi8(T2, C, T3)); s = _mm512_mask_mov_epi64(c31, _mm512_test_epi64_mask(e, cM), s);
			V n2 = _mm512_maskz_permutexvar_epi8(k01, s, N2); __mmask8 ok = _mm512_testn_epi64_mask(n2, c128); V u = _mm512_maskz_add_epi64(ok, n1, n2); P[g] = _mm512_add_epi64(p, u); last[g] = u;
			V o = _mm512_ternarylogic_epi64(_mm512_srlv_epi64(C, _mm512_maskz_permutexvar_epi8(k01, s, CL)), _mm512_maskz_permutexvar_epi16(w01, s, MSK), _mm512_maskz_permutexvar_epi16(w01, s, BASE), 0xEA);
			tmp[g][j] = _mm512_maskz_add_epi64(ok, _mm512_or_si512(e, _mm512_slli_epi64(o, 16)), _mm512_slli_epi64(n2, 56));
		}
		for (int g = 0; g < NG; g++) {
			V *a = tmp[g], b[8], c[8]; for (int i = 0; i < 4; i++) { b[2 * i] = _mm512_unpacklo_epi64(a[2 * i], a[2 * i + 1]); b[2 * i + 1] = _mm512_unpackhi_epi64(a[2 * i], a[2 * i + 1]); }
			for (int i = 0; i < 2; i++) for (int h = 0; h < 2; h++) { c[4 * i + h] = _mm512_shuffle_i64x2(b[4 * i + h], b[4 * i + 2 + h], 0x88); c[4 * i + 2 + h] = _mm512_shuffle_i64x2(b[4 * i + h], b[4 * i + 2 + h], 0xDD); }
			for (int h = 0; h < 4; h++) { _mm512_store_si512(R + (8 * g + h) * KMAX + k, _mm512_shuffle_i64x2(c[h], c[4 + h], 0x88)); _mm512_store_si512(R + (8 * g + 4 + h) * KMAX + k, _mm512_shuffle_i64x2(c[h], c[4 + h], 0xDD)); }
		}
		if (k & 8) for (int g = 0; g < NG; g++) { unsigned m = _mm512_testn_epi64_mask(last[g], last[g]); if (!UNL(m)) continue; _mm512_storeu_si512(pp + 8 * g, P[g]); do { int l = 8 * g + __builtin_ctz(m); m &= m - 1; rec *r = R + l * KMAX + k + 7; *r = 0; pp[l] = fix(t, in, pp[l], r, dead + l, endp + l); } while (m); P[g] = _mm512_loadu_si512(pp + 8 * g); }
	}
	for (int g = 0; g < NG; g++) _mm512_storeu_si512(pp + 8 * g, P[g]);
}
static uint8_t rep[33][32] __attribute__((aligned(64)));
static NOINL uint8_t *special(const uint8_t *in, rec r, uint8_t *o, uint64_t p) {
	unsigned a = (uint16_t)(r >> 32), nl = r >> 48 & 63, d = (uint16_t)(r >> 16) + 1u, l1 = 3 + (a & 255) + (unsigned)((rd(in + (p >> 3)) >> (p & 7)) >> (a >> 8 & 15) & ((1u << (a >> 12 & 7)) - 1)), len = a & 0x8000 ? l1 : a - nl;
	uint16_t w = (uint16_t)r; memcpy(o, &w, 2); o += nl;
	uint8_t *e = o + len; const uint8_t *f = o - d; if (d >= 32) { CP32(o, f); CP32(o + 32, f + 32); if (len > 64) { o += 64; f += 64; do { CP32(o, f); o += 32; f += 32; } while (o < e); } return e; }
#if defined(__x86_64__)
	__m256i v; if (d <= 16) v = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_loadu_si128((const void *)f)), L32(rep[d])); else { uint8_t b[64]; memcpy(b, f, d); memcpy(b + d, f, 32); v = L32(b); } size_t sp = 32 - 32 % d; do { S32(o, v); o += sp; } while (o < e);
#else
	uint8x16x2_t v; v.val[0] = vqtbl2q_u8(vld1q_u8_x2(f), vld1q_u8(rep[d])); v.val[1] = vqtbl2q_u8(vld1q_u8_x2(f), vld1q_u8(rep[d] + 16)); size_t sp = 32 - 32 % d; do { vst1q_u8_x2(o, v); o += sp; } while (o < e);
#endif
	return e;
}
static NOINL uint8_t *replay(const uint8_t *in, const rec *r, const rec *e, uint8_t *o, uint64_t p) {
	while (r < e) {
		rec x = *r++; uint16_t w = (uint16_t)x; unsigned adv = (uint16_t)(x >> 32), off1 = (uint16_t)(x >> 16); memcpy(o, &w, 2); uint8_t *q = o + (x >> 48 & 63); uint64_t p0 = p; p += x >> 56;
		if (UNL(off1 < adv)) { o = special(in, x, o, p0); st.special++; continue; }
		CP32(q, q - 1 - off1); o += adv;
	}
	return o;
}
/* first place where lane A's track (records from step ka, position pa) meets lane B's first kb steps */
static int meet(const rec *A, long ka, long na, uint64_t pa, uint64_t s, const rec *B, int kb, long *u, long *w) {
	uint64_t bm[24] = { 0 }; uint16_t at[1536]; unsigned p = 0; for (int i = 0; i < kb && p < 1536 && B[i] != (uint64_t)DUMMY << 16; i++) { bm[p >> 6] |= 1ull << (p & 63); at[p] = (uint16_t)i; p += B[i] >> 56; }
	for (long i = ka; i < na; pa += A[i++] >> 56) { if (A[i] == (uint64_t)DUMMY << 16) return 0; if (pa < s) continue; if (pa - s >= 1536) return 0; if (bm[(pa - s) >> 6] >> ((pa - s) & 63) & 1) { *u = i; *w = at[pa - s]; return 1; } } return 0;
}
static uint8_t *block(const dtab *t, const uint8_t *in, uint64_t p, uint64_t limit, uint8_t *o, double pred, uint64_t *endp) {
	static rec R[N * KMAX] __attribute__((aligned(4096))); static uint64_t snap[KMAX / 64 + 1][N]; uint64_t end = p + (uint64_t)pred;
	for (;;) {
		uint64_t P[N], s[N + 1], ends[N]; int dead[N] = { 0 }; double S = p < end ? (double)(end - p) / N : 0; if (S < 100 * t->estep) S = 100 * t->estep; if (S > (KMAX - 300) * t->estep) S = (KMAX - 300) * t->estep; st.rounds++;
		for (int i = 0; i < N; i++) { s[i] = P[i] = p + (uint64_t)(i * S); if (P[i] > limit) { P[i] = park; dead[i] = 3; } } s[N] = ~0ull; int k = 0, n = (int)(S / t->estep * 0.9) & ~63, done = 0; if (n < 64) n = 64;
		do {
			memcpy(snap[k >> 6], P, sizeof P); double x = ns_now(); run(t, in, P, R, k, 64, dead, ends); tl += ns_now() - x;
			k += 64; if (k < n) continue; done = 1; for (int l = 0; l < N - 1; l++) if (!dead[l] && P[l] < s[l + 1] + 220) done = 0; int alive = 0; for (int l = 0; l < N; l++) if (dead[l] == 1) { int all = 1; for (int m = 0; m < l; m++) if (!dead[m] && P[m] < s[m + 1] + 220) all = 0; if (all) done = 1; }
		} while (!done && k + 64 <= KMAX);
		long a = 0; int fin = 0;
		for (int l = 0; l < N; l++) {
			long u = k, w = -1; if (l < N - 1 && dead[l + 1] != 3) { int c = k >> 6; while (c > 0 && (c >= (k >> 6) || snap[c][l] >= s[l + 1])) c--; if (dead[l] == 1) c = 0; if (!meet(R + l * KMAX, (long)c << 6, k, snap[c][l], s[l + 1], R + (l + 1) * KMAX, 64, &u, &w)) { u = k; w = -1; } }
			double x = ns_now(); uint64_t pp = s[l]; for (long i = 0; i < a; i++) pp += R[l * KMAX + i] >> 56; if (dead[l] == 1) { uint64_t q = s[l]; long i = 0; while (q < ends[l]) q += R[l * KMAX + i++] >> 56; u = i; P[l] = ends[l]; w = -1; } o = replay(in, R + l * KMAX + a, R + l * KMAX + u, o, pp); tr += ns_now() - x; st.useful += (double)(u - a); if (w < 0) { p = P[l]; fin = dead[l]; if (!fin && l < N - 1) st.broken++; break; } a = w;
		}
		st.steps += (double)k * N; if (fin == 1) { *endp = p; return o; } if (fin) return 0;
	}
}
int main(int c, char **v) {
	for (int d = 1; d <= 32; d++) for (int i = 0; i < 32; i++) rep[d][i] = (uint8_t)(i % d);
	double ghz = core_ghz(), TB = 0, TT = 0, pt = atof(v[2]); int level = atoi(v[1]); printf("%d lanes; %.2f GHz\n%-9s  GB/s cyc/byte cyc/useful step | useful%% rounds/block broken stuck/100 special/100 | lanes cyc/step, replay cyc/record, rest%%\n", N, ghz, "file");
	for (int f = 3; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 131072, 1), *out = calloc(n + 131072, 1); toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		size_t sz = (sizeof(dtab) + 63) & ~63ul; char *tb = aligned_alloc(64, T.nb * sz); for (size_t b = 0; b < T.nb; b++) if (T.b[b].type) dt_build((dtab *)(tb + b * sz), T.b[b].ll, T.b[b].dl);
		park = (zn + 1024) * 8; uint8_t *o0 = out + 65536, *o; double best = 1e30, bl = 0, br = 0;
		for (int r = 0; r < 15; r++) { memset(o0, 0, n); memset(&st, 0, sizeof st); tl = tr = 0; double t0 = ns_now(); o = o0;
			for (size_t b = 0; b < T.nb; b++) { uint64_t e = 0; const dtab *t = (dtab *)(tb + b * sz); if (!T.b[b].type) { memcpy(o, d + (o - o0), T.b[b].ntok); fprintf(stderr, "stored\n"); return 1; } o = block(t, z, T.b[b].data_bit, zn * 8, o, pt * t->ebits, &e); if (!o) { printf("%s: decode error in block %zu\n", v[f], b); return 1; } }
			t0 = ns_now() - t0; if (t0 < best) { best = t0; bl = tl; br = tr; } if ((size_t)(o - o0) != n || memcmp(o0, d, n)) { size_t i = 0; while (i < n && o0[i] == d[i]) i++; printf("%s: WRONG at %zu of %zu\n", v[f], i, n); return 1; } }
		printf("%-9.9s %5.2f %7.3f %9.2f       | %6.1f %8.1f %8.0f %8.2f %9.2f      | %8.2f %10.2f %10.1f\n", strrchr(v[f], '/') + 1, n / best, best * ghz / n, best * ghz / st.useful, 100 * st.useful / st.steps, st.rounds / T.nb, st.broken, 100 * st.stuck / st.steps, 100 * st.special / st.useful, bl * ghz / st.steps, br * ghz / st.useful, 100 * (best - bl - br) / best); TB += n; TT += best; free(d); free(z); free(out); free(tb); free(T.t); free(T.b);
	}
	printf("ALL       %5.2f\n", TB / TT); return 0;
}
