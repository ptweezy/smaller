/* Token finding with 8 lanes per AVX-512 register.
 *  A: gathers for input, litlen table and offset table
 *  B: offset code lengths from registers (vpermi2b on 8 bits) instead of a gather
 *  C: B with one input gather for two steps; a lane that runs short of bits sits a step out */
#include "dectab.h"
#include "cyc.h"
#include "zlib.h"
#include <immintrin.h>
#define NOINL __attribute__((noinline))
#define INL static inline __attribute__((always_inline))
typedef __m512i V;
static __mmask8 all8 = 0xFF;
#define GATH(idx, base, sc) _mm512_mask_i64gather_epi64(_mm512_setzero_si512(), m8, idx, base, sc)
#define Q(x) _mm512_set1_epi64(x)
#define AND _mm512_and_si512
typedef struct { V T[4]; } dreg;
static uint32_t slow_l(const dtab *t, uint64_t b) { int n = t->nl[b & 32767], s = t->sl[b & 32767]; return !n || s == 256 ? 0 : dt_lone(s, n); }
static uint32_t slow_n2(const dtab *t, uint64_t b) { int n = t->nd[b & 32767], s = t->sd[b & 32767]; return !n || s > 29 ? 0 : (uint32_t)(n + T_dext[s]); }
static uint64_t nfix;
/* lanes in mask m: advance from old position with the full tables; patches the record */
static NOINL V fix(const dtab *t, V P, V old, V B, uint32_t *rec, __mmask8 m) { uint64_t p[8], o[8], b[8]; _mm512_storeu_si512(p, P); _mm512_storeu_si512(o, old); _mm512_storeu_si512(b, B); for (int i = 0; i < 8; i++) if (m >> i & 1) { nfix++; uint32_t e = slow_l(t, b[i]); p[i] = o[i] + (e & 63) + (e & MATCH ? slow_n2(t, b[i] >> (e & 63)) : 0); rec[2 * i] = e; } return _mm512_loadu_si512(p); }
INL V stepA(__mmask8 m8, const dtab *t, const uint8_t *in, V P, uint64_t **r) {
	V B = _mm512_srlv_epi64(GATH(_mm512_srli_epi64(P, 3), in, 1), AND(P, Q(7)));
	V e1 = GATH(AND(B, Q((1 << LB) - 1)), t->L, 4), n1 = AND(e1, Q(63));
	V e2 = GATH(AND(_mm512_srlv_epi64(B, n1), Q((1 << DB) - 1)), t->D, 4);
	__mmask8 km = _mm512_test_epi64_mask(e1, Q(MATCH)); V N = _mm512_add_epi64(_mm512_add_epi64(P, n1), _mm512_maskz_and_epi64(km, e2, Q(63)));
	__mmask8 bad = _mm512_test_epi64_mask(_mm512_mask_or_epi64(e1, km, e1, e2), Q(RARE)); _mm512_storeu_si512(*r, B); _mm512_storeu_si512(*r + 8, e1); _mm512_storeu_si512(*r + 16, e2);
	if (__builtin_expect(bad, 0)) N = fix(t, N, P, B, (uint32_t *)(*r + 8), bad); *r += 24; return N;
}
INL V look(const dreg *d, V C) { return _mm512_mask_blend_epi8(_mm512_movepi8_mask(C), _mm512_permutex2var_epi8(d->T[0], C, d->T[1]), _mm512_permutex2var_epi8(d->T[2], C, d->T[3])); }
INL V stepB(__mmask8 m8, const dtab *t, const dreg *d, const uint8_t *in, V P, uint64_t **r) {
	V B = _mm512_srlv_epi64(GATH(_mm512_srli_epi64(P, 3), in, 1), AND(P, Q(7)));
	V e1 = GATH(AND(B, Q((1 << LB) - 1)), t->L, 4), n1 = AND(e1, Q(63)), e2 = look(d, _mm512_srlv_epi64(B, n1));
	__mmask8 km = _mm512_test_epi64_mask(e1, Q(MATCH)); V N = _mm512_add_epi64(_mm512_add_epi64(P, n1), _mm512_maskz_and_epi64(km, e2, Q(63)));
	__mmask8 bad = _mm512_test_epi64_mask(e1, Q(RARE)) | _mm512_mask_test_epi64_mask(km, e2, Q(128)); _mm512_storeu_si512(*r, B); _mm512_storeu_si512(*r + 8, e1);
	if (__builtin_expect(bad, 0)) N = fix(t, N, P, B, (uint32_t *)(*r + 8), bad); *r += 16; return N;
}
/* second half of C: B2 = remaining bits, left = how many are real; lanes short of bits get a zero record */
INL V stepC(__mmask8 m8, const dtab *t, const dreg *d, const uint8_t *in, V P, uint64_t **r) {
	V s = AND(P, Q(7)), B = _mm512_srlv_epi64(GATH(_mm512_srli_epi64(P, 3), in, 1), s);
	V e1 = GATH(AND(B, Q((1 << LB) - 1)), t->L, 4), n1 = AND(e1, Q(63)), C = _mm512_srlv_epi64(B, n1), e2 = look(d, C);
	__mmask8 km = _mm512_test_epi64_mask(e1, Q(MATCH)); V n2 = _mm512_maskz_and_epi64(km, e2, Q(63)), u = _mm512_add_epi64(n1, n2);
	__mmask8 bad = _mm512_test_epi64_mask(e1, Q(RARE)) | _mm512_mask_test_epi64_mask(km, e2, Q(128));
	V B2 = _mm512_srlv_epi64(C, n2), f1 = GATH(AND(B2, Q((1 << LB) - 1)), t->L, 4), m1 = AND(f1, Q(63)), f2 = look(d, _mm512_srlv_epi64(B2, m1));
	__mmask8 jm = _mm512_test_epi64_mask(f1, Q(MATCH)); V w = _mm512_add_epi64(m1, _mm512_maskz_and_epi64(jm, f2, Q(63))), tot = _mm512_add_epi64(u, w);
	/* the second step counts only if no rare code was involved and its bits were all present */
	__mmask8 bad2 = bad | _mm512_test_epi64_mask(f1, Q(RARE)) | _mm512_mask_test_epi64_mask(jm, f2, Q(128)) | _mm512_cmpgt_epi64_mask(_mm512_add_epi64(tot, s), Q(64));
	_mm512_storeu_si512(*r, B); _mm512_storeu_si512(*r + 8, e1); _mm512_storeu_si512(*r + 16, B2); _mm512_storeu_si512(*r + 24, _mm512_maskz_mov_epi64((__mmask8)~bad2, f1));
	V N = _mm512_add_epi64(P, _mm512_mask_mov_epi64(tot, bad2, u)); if (__builtin_expect(bad, 0)) N = fix(t, N, P, B, (uint32_t *)(*r + 8), bad); *r += 32; return N;
}
#define GR1(S) S(0)
#define GR2(S) GR1(S) S(1)
#define GR3(S) GR2(S) S(2)
#define GR4(S) GR3(S) S(3)
#define LDP(k) V P##k = _mm512_loadu_si512(pp + 8 * k);
#define STP(k) _mm512_storeu_si512(pp + 8 * k, P##k);
#define SA(k) P##k = stepA(m8, t, in, P##k, &r);
#define SB(k) P##k = stepB(m8, t, &d, in, P##k, &r);
#define SC(k) P##k = stepC(m8, t, &d, in, P##k, &r);
#define DEF(X, G) static NOINL void X##G(const dtab *t, const dreg *dd, const uint8_t *in, uint64_t *pp, uint64_t *r, int K) { dreg d = *dd; __mmask8 m8 = *(volatile __mmask8 *)&all8; GR##G(LDP) for (int i = 0; i < K; i++) { GR##G(S##X) } GR##G(STP) }
DEF(A, 1) DEF(A, 2) DEF(A, 3) DEF(A, 4) DEF(B, 1) DEF(B, 2) DEF(B, 3) DEF(B, 4) DEF(C, 1) DEF(C, 2) DEF(C, 3) DEF(C, 4)
typedef void (*fn)(const dtab *, const dreg *, const uint8_t *, uint64_t *, uint64_t *, int);
int main(int c, char **v) {
	enum { NF = 12 }; static const fn F[NF] = { A1, A2, A3, A4, B1, B2, B3, B4, C1, C2, C3, C4 }; double ghz = core_ghz(), TT[NF] = { 0 }, SS[NF] = { 0 }; int nf = 0, level = atoi(v[1]);
	dtab *t = aligned_alloc(64, (sizeof *t + 63) & ~63ul); static uint64_t R[32 * 4 * 128] __attribute__((aligned(4096)));
	printf("%.2f GHz; cycles per token (per lane step), 8 lanes x groups\n%-8s", ghz, "file"); for (int i = 0; i < NF; i++) printf("    %c x%d    ", 'A' + i / 4, i % 4 + 1); printf("\n");
	for (int f = 2; f < c; f++, nf++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &K)) return 1;
		uint32_t *at = calloc(zn * 8 + 64, 4); for (size_t i = 0; i < K.nt; i++) at[K.t[i].bitpos] = (uint32_t)i + 1;
		double tt[NF] = { 0 }, ss[NF] = { 0 }, kk[NF] = { 0 };
		for (size_t b = 0; b < K.nb; b++) {
			blk *B = &K.b[b]; if (B->type != 2) continue; dt_build(t, B->ll, B->dl); dreg dr; uint8_t db[256]; for (int i = 0; i < 256; i++) { int q = t->nd[i], s = t->sd[i]; db[i] = !q || q > 8 ? 128 : (uint8_t)(q + T_dext[s]); } memcpy(&dr, db, 256);
			for (int i = 0; i < NF; i++) {
				int N = 8 * (i % 4 + 1), ST = i < 8 ? 96 : 48; size_t G = 300, ng; if (B->ntok < (size_t)N * G + 500) continue; ng = (B->ntok - 500) / ((size_t)N * G); double best = 1e30;
				for (int rep = 0; rep < 9; rep++) { double t0 = ns_now(); uint64_t p[32]; for (size_t g = 0; g < ng; g++) { for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](t, &dr, z, p, R, ST); } t0 = ns_now() - t0; if (t0 < best) best = t0; }
				for (size_t g = 0; g < ng; g++) { uint64_t p[32]; for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](t, &dr, z, p, R, ST); for (int k = 0; k < N; k++) { if (!at[p[k]]) { printf("bad end\n"); return 1; } kk[i] += (double)(at[p[k]] - 1 - (B->tok0 + (g * (size_t)N + (size_t)k) * G)); } ss[i] += N * ST * (i < 8 ? 1 : 2); }
				tt[i] += best;
			}
		}
		printf("%-8.8s", strrchr(v[f], '/') + 1); for (int i = 0; i < NF; i++) { printf(" %4.2f (%4.2f)", tt[i] * ghz / kk[i], tt[i] * ghz / ss[i]); TT[i] += tt[i] / kk[i]; SS[i] += tt[i] / ss[i]; } printf("\n"); free(d); free(z); free(K.t); free(K.b); free(at);
	}
	printf("%-8s", "MEAN"); for (int i = 0; i < NF; i++) printf(" %4.2f (%4.2f)", TT[i] * ghz / nf, SS[i] * ghz / nf); printf("\n"); return 0;
}
