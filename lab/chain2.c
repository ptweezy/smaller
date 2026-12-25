/* Second version of the token-finding ceiling: records of all lanes in one
 * interleaved array, one check per round for rare codes, fewer instructions.
 * LD  = one literal/length lookup + one offset lookup per step
 * LLD = two literal/length lookups + one offset lookup per step (literal-heavy data) */
#include "dectab.h"
#include "cyc.h"
#include "zlib.h"
#if defined(__x86_64__)
#include <immintrin.h>
#define LOW(b, n) _bzhi_u64(b, n)
#else
#define LOW(b, n) ((b) & ((1u << (n)) - 1))
#endif
typedef struct { uint64_t buf; uint32_t e1, e2; } rec;		/* LD */
typedef struct { uint64_t buf; uint32_t e1, e2, e3, pad; } rec3;	/* LLD: e3 = second litlen entry */
#define NOINL __attribute__((noinline))
#define UNL(x) __builtin_expect(!!(x), 0)
static inline uint64_t rd(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }
static uint32_t slow_l(const dtab *t, uint64_t b) { int n = t->nl[b & 32767], s = t->sl[b & 32767]; return !n || s == 256 ? 0 : dt_lone(s, n); }
static uint32_t slow_d(const dtab *t, uint64_t b) { int n = t->nd[b & 32767], s = t->sd[b & 32767]; return !n || s > 29 ? 0 : (uint32_t)(n + T_dext[s]) | (uint32_t)T_dext[s] << 6 | (uint32_t)T_dbase[s] << 10; }
/* undo a lane's step and do it again with the full-length tables */
static NOINL uint64_t fix(const dtab *t, rec *r, uint64_t p) { p -= (r->e1 + r->e2) & 63; r->e1 = slow_l(t, r->buf); r->e2 = r->e1 & MATCH ? slow_d(t, r->buf >> (r->e1 & 63)) : 0; return p + ((r->e1 + r->e2) & 63); }
static NOINL uint64_t fix3(const dtab *t, rec3 *r, uint64_t p) { p -= (r->e1 + r->e2 + r->e3) & 63; uint64_t b = r->buf; r->e1 = slow_l(t, b); b >>= r->e1 & 63; r->e3 = r->e1 & MATCH || !r->e1 ? 0 : slow_l(t, b); b >>= r->e3 & 63; r->e2 = (r->e1 | r->e3) & MATCH ? slow_d(t, b) : 0; return p + ((r->e1 + r->e2 + r->e3) & 63); }
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7); uint32_t e1 = L[LOW(b, LB)], e2 = D[LOW(b >> (e1 & 63), DB)] & (uint32_t)((int32_t)e1 >> 31); r[k].buf = b; r[k].e1 = e1; r[k].e2 = e2; any |= e1 | e2; p##k += (e1 + e2) & 63; } while (0)
/* the second lookup is dropped when the first already ended in a match */
#define STEP3(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7), c; uint32_t e1 = L[LOW(b, LB)], e2, e3; c = b >> (e1 & 63); e3 = L[LOW(c, LB)] & ~(uint32_t)((int32_t)e1 >> 31); c >>= e3 & 63; e2 = D[LOW(c, DB)] & (uint32_t)((int32_t)(e1 | e3) >> 31); r[k].buf = b; r[k].e1 = e1; r[k].e2 = e2; r[k].e3 = e3; any |= e1 | e2 | e3; p##k += (e1 + e2 + e3) & 63; } while (0)
#define X1(M) M(0);
#define X5(M) M(0); M(1); M(2); M(3); M(4);
#define X6(M) X5(M) M(5);
#define X7(M) X6(M) M(6);
#define X8(M) X7(M) M(7);
#define DP(k) uint64_t p##k = pp[k]
#define SP(k) pp[k] = p##k
#define FX(k) if ((r[k].e1 | r[k].e2) & RARE) p##k = fix(t, &r[k], p##k)
#define FX3(k) if ((r[k].e1 | r[k].e2 | r[k].e3) & RARE) p##k = fix3(t, &r[k], p##k)
#define DEF(N) static NOINL void ld##N(const dtab *t, const uint8_t *in, uint64_t *pp, void *rr, int K) { const uint32_t *L = t->L, *D = t->D; rec *r = rr, *e = r + (size_t)K * N; X##N(DP) do { uint32_t any = 0; X##N(STEP) if (UNL(any & RARE)) { X##N(FX) } r += N; } while (r < e); X##N(SP) } \
	static NOINL void lld##N(const dtab *t, const uint8_t *in, uint64_t *pp, void *rr, int K) { const uint32_t *L = t->L, *D = t->D; rec3 *r = rr, *e = r + (size_t)K * N; X##N(DP) do { uint32_t any = 0; X##N(STEP3) if (UNL(any & RARE)) { X##N(FX3) } r += N; } while (r < e); X##N(SP) }
DEF(1) DEF(5) DEF(6) DEF(7) DEF(8)
typedef void (*fn)(const dtab *, const uint8_t *, uint64_t *, void *, int);
int main(int c, char **v) {
	enum { NF = 10 }; static const int Ns[NF] = { 1, 5, 6, 7, 8, 1, 5, 6, 7, 8 }; static const fn F[NF] = { ld1, ld5, ld6, ld7, ld8, lld1, lld5, lld6, lld7, lld8 };
	double ghz = core_ghz(), TT[NF] = { 0 }, SS[NF] = { 0 }; int nf = 0, level = atoi(v[1]); dtab *t = aligned_alloc(64, (sizeof *t + 63) & ~63ul); static uint8_t R[8 * 256 * 24 + 64] __attribute__((aligned(4096)));
	printf("%.2f GHz; cycles per token (per step)\n%-9s", ghz, "file"); for (int i = 0; i < NF; i++) printf("  %s x%d     ", i < 5 ? "LD " : "LLD", Ns[i]); printf(" tok/step\n");
	for (int f = 2; f < c; f++, nf++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
		if (T_inflate(z, zn, &K)) return 1;
		double tt[NF] = { 0 }, ss[NF] = { 0 }, kk[NF] = { 0 };
		for (size_t b = 0; b < K.nb; b++) {
			blk *B = &K.b[b]; if (B->type != 2) continue; dt_build(t, B->ll, B->dl); enum { ST = 96 };
			for (int i = 0; i < NF; i++) {
				int N = Ns[i], w = i < 5 ? 16 : 24; size_t G = 400, ng, idx[8]; if (B->ntok < (size_t)N * G + 500) continue; ng = (B->ntok - 500) / ((size_t)N * G); double best = 1e30;
				for (int rep = 0; rep < 9; rep++) { double t0 = ns_now(); uint64_t p[8]; for (size_t g = 0; g < ng; g++) { for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](t, z, p, R, ST); } t0 = ns_now() - t0; if (t0 < best) best = t0; }
				for (size_t g = 0; g < ng; g++) {	/* check every record against the true tokens */
					uint64_t p[8]; for (int k = 0; k < N; k++) { idx[k] = B->tok0 + (g * (size_t)N + (size_t)k) * G; p[k] = K.t[idx[k]].bitpos; } F[i](t, z, p, R, ST);
					for (int k = 0; k < N; k++) { size_t ti = idx[k]; for (int s = 0; s < ST; s++) { rec3 r; memset(&r, 0, sizeof r); memcpy(&r, R + (size_t)(s * N + k) * (size_t)w, (size_t)w); uint64_t bf = r.buf; uint32_t es[2] = { r.e1, w == 24 ? r.e3 : 0 };
						for (int q = 0; q < 2; q++) { uint32_t e = es[q]; if (!e) continue; int nl = e >> 6 & 3; for (int l = 0; l < nl; l++, ti++) if (K.t[ti].len || K.t[ti].dist != (e >> (8 + 8 * l) & 255)) { printf("bad literal\n"); return 1; }
							unsigned n1 = e & 63, n2 = r.e2 & 63; if (e & MATCH) { int xl = e >> 25 & 7, xo = r.e2 >> 6 & 15; unsigned len = (e >> 16 & 511) + (unsigned)(bf >> (n1 - xl) & ((1u << xl) - 1)), off = (r.e2 >> 10 & 32767) + (unsigned)(bf >> (n1 + n2 - xo) & ((1u << xo) - 1)); if (K.t[ti].len != len || K.t[ti].dist != off) { printf("bad match\n"); return 1; } ti++; } bf >>= n1; } }
						if (p[k] != K.t[ti].bitpos) { printf("bad end\n"); return 1; } kk[i] += (double)(ti - idx[k]); } ss[i] += N * ST; }
				tt[i] += best;
			}
		}
		printf("%-9.9s", strrchr(v[f], '/') + 1); for (int i = 0; i < NF; i++) { printf(" %5.2f (%5.2f)", tt[i] * ghz / kk[i], tt[i] * ghz / ss[i]); TT[i] += tt[i] / kk[i]; SS[i] += tt[i] / ss[i]; } printf("  %4.2f %4.2f\n", kk[2] / ss[2], kk[7] / ss[7]); free(d); free(z); free(K.t); free(K.b);
	}
	printf("%-9s", "MEAN"); for (int i = 0; i < NF; i++) printf(" %5.2f (%5.2f)", TT[i] * ghz / nf, SS[i] * ghz / nf); printf("\n"); return 0;
}
