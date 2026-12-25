/* Ceiling for the first half of a decoder: finding tokens in the bit stream.
 * N lanes start at true token positions, so no work is wasted; every step does a
 * literal/length lookup and an offset lookup without an unpredictable branch,
 * and stores a record. Prints cycles per step and per token.  chain LEVEL FILES... */
#include "dectab.h"
#include "cyc.h"
#include "zlib.h"
typedef struct { uint64_t buf; uint32_t e1, e2; } rec;
#define NOINL __attribute__((noinline))
#define INL static inline __attribute__((always_inline))
#define UNL(x) __builtin_expect(!!(x), 0)
INL uint64_t rd(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }
static NOINL uint64_t slow(const dtab *t, uint64_t buf, uint32_t *e1, uint32_t *e2) {
	int n = t->nl[buf & 32767], s = t->sl[buf & 32767]; if (s == 256 || !n) { *e1 = *e2 = 0; return 0; }
	*e1 = dt_lone(s, n); *e2 = 0; if (s > 256) { uint64_t b = buf >> (*e1 & 63); n = t->nd[b & 32767]; s = t->sd[b & 32767]; *e2 = (uint32_t)(n + T_dext[s]) | (uint32_t)T_dext[s] << 6 | (uint32_t)T_dbase[s] << 10; }
	return (*e1 & 63) + (*e2 & 63);
}
/* position only: the bit buffer is reloaded at every step, one register per lane */
#define STEP(k) do { uint64_t b = rd(in + (p[k] >> 3)) >> (p[k] & 7); uint32_t e1 = t->L[b & ((1 << LB) - 1)], e2 = t->D[(b >> (e1 & 63)) & ((1 << DB) - 1)] & (uint32_t)((int32_t)e1 >> 31); \
	uint64_t np = p[k] + ((e1 + e2) & 63); if (UNL((e1 | e2) & RARE)) np = p[k] + slow(t, b, &e1, &e2); r[k][i].buf = b; r[k][i].e1 = e1; r[k][i].e2 = e2; q[k][i] = (uint32_t)p[k]; p[k] = np; } while (0)
#define DEF(N, BODY) static NOINL void lanes##N(const dtab *t, const uint8_t *in, uint64_t *pp, rec (*r)[256], uint32_t (*q)[256], int K) { uint64_t p[N]; memcpy(p, pp, sizeof p); for (int i = 0; i < K; i++) { BODY } memcpy(pp, p, sizeof p); }
DEF(1, STEP(0);)
DEF(4, STEP(0); STEP(1); STEP(2); STEP(3);)
DEF(6, STEP(0); STEP(1); STEP(2); STEP(3); STEP(4); STEP(5);)
DEF(8, STEP(0); STEP(1); STEP(2); STEP(3); STEP(4); STEP(5); STEP(6); STEP(7);)
DEF(10, STEP(0); STEP(1); STEP(2); STEP(3); STEP(4); STEP(5); STEP(6); STEP(7); STEP(8); STEP(9);)
DEF(12, STEP(0); STEP(1); STEP(2); STEP(3); STEP(4); STEP(5); STEP(6); STEP(7); STEP(8); STEP(9); STEP(10); STEP(11);)
typedef void (*fn)(const dtab *, const uint8_t *, uint64_t *, rec (*)[256], uint32_t (*)[256], int);
int main(int c, char **v) {
	static const int Ns[] = { 1, 4, 6, 8, 10, 12 }; static const fn F[] = { lanes1, lanes4, lanes6, lanes8, lanes10, lanes12 }; enum { NF = 6 };
	double ghz = core_ghz(), TT[NF] = { 0 }, SS[NF] = { 0 }, KK[NF] = { 0 }; int level = atoi(v[1]); dtab *t = aligned_alloc(64, (sizeof *t + 63) & ~63ul); static rec r[12][256] __attribute__((aligned(64))); static uint32_t q[12][256] __attribute__((aligned(64)));
	printf("%.2f GHz; cycles per token (per step)\n%-10s", ghz, "file"); for (int i = 0; i < NF; i++) printf("   %2d lanes    ", Ns[i]); printf(" tok/step\n");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
		if (T_inflate(z, zn, &K)) return 1;
		double tt[NF] = { 0 }, ss[NF] = { 0 }, kk[NF] = { 0 };
		for (size_t b = 0; b < K.nb; b++) {
			blk *B = &K.b[b]; if (B->type != 2) continue; dt_build(t, B->ll, B->dl);
			enum { G = 256, ST = 96 };	/* lanes 256 tokens apart, 96 steps each */
			for (int i = 0; i < NF; i++) {
				int N = Ns[i]; size_t ng = 0; double best = 1e30, steps = 0, tk = 0; if (B->ntok < (size_t)(N * G + 300)) continue; ng = (B->ntok - 300) / (size_t)(N * G);
				for (int rep = 0; rep < 9; rep++) {
					double t0 = ns_now(); uint64_t p[12];
					for (size_t g = 0; g < ng; g++) { for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](t, z, p, r, q, ST); }
					t0 = ns_now() - t0; if (t0 < best) best = t0;
				}
				/* check the records and count tokens */
				for (size_t g = 0; g < ng; g++) { uint64_t p[12]; for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](t, z, p, r, q, ST);
					for (int k = 0; k < N; k++) { size_t ti = B->tok0 + (g * (size_t)N + (size_t)k) * G; for (int s = 0; s < ST; s++) { rec *R = &r[k][s]; int nl = R->e1 >> 6 & 3; if (q[k][s] != K.t[ti].bitpos) { printf("bad position\n"); return 1; }
						for (int l = 0; l < nl; l++, ti++) if (K.t[ti].len || K.t[ti].dist != (R->e1 >> (8 + 8 * l) & 255)) { printf("bad literal\n"); return 1; }
						if (R->e1 & MATCH) { int xl = R->e1 >> 25 & 7, xo = R->e2 >> 6 & 15; unsigned n1 = R->e1 & 63, n2 = R->e2 & 63; unsigned len = (R->e1 >> 16 & 511) + (unsigned)(R->buf >> (n1 - xl) & ((1u << xl) - 1)), off = (R->e2 >> 10 & 32767) + (unsigned)(R->buf >> (n1 + n2 - xo) & ((1u << xo) - 1)); if (K.t[ti].len != len || K.t[ti].dist != off) { printf("bad match\n"); return 1; } ti++; } } tk += (double)(ti - (B->tok0 + (g * (size_t)N + (size_t)k) * G)); } steps += N * ST; }
				tt[i] += best; ss[i] += steps; kk[i] += tk;
			}
		}
		const char *nm = strrchr(v[f], '/') ? strrchr(v[f], '/') + 1 : v[f]; printf("%-10.10s", nm);
		for (int i = 0; i < NF; i++) { printf(" %5.2f (%5.2f) ", tt[i] * ghz / kk[i], tt[i] * ghz / ss[i]); TT[i] += tt[i] / kk[i]; SS[i] += tt[i] / ss[i]; KK[i]++; } printf("  %5.2f\n", kk[3] / ss[3]);
		free(d); free(z); free(K.t); free(K.b);
	}
	printf("%-10s", "MEAN"); for (int i = 0; i < NF; i++) printf(" %5.2f (%5.2f) ", TT[i] * ghz / KK[i], SS[i] * ghz / KK[i]); printf("\n"); return 0;
}
