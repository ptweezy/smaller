/* Token finding with 4 lanes per AVX2 register, all lookups by gather. Rare codes
 * have a zero entry, so the lane simply stops until the next check ("stuck" lanes):
 * the inner loop needs no test and no branch.
 * L entry (32 bits): [4:0] bits used, [6:5] literals, [15:8] lit1, [23:16] lit2 or length base-3,
 *                    [26:24] extra bits, [31:27] = 31 for a match (the mask for the offset lookup)
 * D entry (32 bits): [4:0] bits used, [8:5] extra bits, [24:9] base; 0 = rare (then the lane goes wrong: counted, not handled) */
#include "dectab.h"
#include "cyc.h"
#include "zlib.h"
#include <immintrin.h>
#define NOINL __attribute__((noinline))
#define INL static inline __attribute__((always_inline))
typedef __m256i V;
#define Q(x) _mm256_set1_epi64x(x)
#define AND _mm256_and_si256
static uint32_t TL[1 << LB] __attribute__((aligned(64))), TD[1 << DB] __attribute__((aligned(64)));
static uint32_t cv(uint32_t e) { uint32_t nl = e >> 6 & 3, n = e & 63, r; if (e & RARE) return 0; r = n | nl << 5 | (nl ? (e >> 8 & 255) << 8 : 0); if (e & MATCH) return r | ((e >> 16 & 511) - 3) << 16 | (e >> 25 & 7) << 24 | 31u << 27; return r | (nl == 2 ? (e >> 16 & 255) << 16 : 0); }
/* two gathers' worth of qwords; the upper half of each table qword is the next entry and is masked off where it matters */
INL V step(const uint8_t *in, V P, V c7, V cl, V c31, uint8_t **r) {
	V B = _mm256_srlv_epi64(_mm256_i64gather_epi64((const void *)in, _mm256_srli_epi64(P, 3), 1), AND(P, c7));
	V e1 = _mm256_i64gather_epi64((const void *)TL, AND(B, cl), 4), n1 = AND(e1, c31);
	V C = _mm256_srlv_epi64(B, n1), e2 = _mm256_i64gather_epi64((const void *)TD, _mm256_srli_epi64(_mm256_slli_epi64(C, 64 - DB), 64 - DB), 4);
	V n2 = AND(AND(e2, _mm256_srli_epi64(e1, 27)), c31);
	_mm256_store_si256((V *)*r, B); _mm256_store_si256((V *)*r + 1, _mm256_blend_epi32(e1, _mm256_slli_epi64(e2, 32), 0xAA)); *r += 64;
	return _mm256_add_epi64(_mm256_add_epi64(P, n1), n2);
}
#define G1(S) S(0)
#define G2(S) G1(S) S(1)
#define G3(S) G2(S) S(2)
#define G4(S) G3(S) S(3)
#define G5(S) G4(S) S(4)
#define G6(S) G5(S) S(5)
#define G7(S) G6(S) S(6)
#define G8(S) G7(S) S(7)
#define LP(k) V P##k = _mm256_loadu_si256((V *)pp + k);
#define SP(k) _mm256_storeu_si256((V *)pp + k, P##k);
#define ST(k) P##k = step(in, P##k, c7, cl, c31, &r);
#define DEF(N) static NOINL void g##N(const uint8_t *in, uint64_t *pp, uint8_t *r, int K) { V c7 = Q(7), cl = Q((1 << LB) - 1), c31 = Q(31); G##N(LP) for (int i = 0; i < K; i++) { G##N(ST) } G##N(SP) }
DEF(1) DEF(2) DEF(3) DEF(4) DEF(5) DEF(6) DEF(8)
typedef void (*fn)(const uint8_t *, uint64_t *, uint8_t *, int);
int main(int c, char **v) {
	enum { NF = 7 }; static const fn F[NF] = { g1, g2, g3, g4, g5, g6, g8 }; static const int Gs[NF] = { 1, 2, 3, 4, 5, 6, 8 }; double ghz = core_ghz(), TT[NF] = { 0 }, SS[NF] = { 0 }; int nf = 0, level = atoi(v[1]);
	dtab *t = aligned_alloc(64, (sizeof *t + 63) & ~63ul); static uint8_t R[64 * 8 * 128] __attribute__((aligned(4096)));
	printf("%.2f GHz; cycles per token (per lane step), 4 lanes x groups; stopped = share of lane steps lost\n%-8s", ghz, "file"); for (int i = 0; i < NF; i++) printf("     x%d     ", Gs[i]); printf(" stopped\n");
	for (int f = 2; f < c; f++, nf++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &K)) return 1;
		uint32_t *at = calloc(zn * 8 + 65536, 4); for (size_t i = 0; i < K.nt; i++) at[K.t[i].bitpos] = (uint32_t)i + 1;
		double tt[NF] = { 0 }, ss[NF] = { 0 }, kk[NF] = { 0 }, lost = 0, all = 0;
		for (size_t b = 0; b < K.nb; b++) {
			blk *B = &K.b[b]; if (B->type != 2) continue; dt_build(t, B->ll, B->dl); for (int i = 0; i < 1 << LB; i++) TL[i] = cv(t->L[i]); for (int i = 0; i < 1 << DB; i++) TD[i] = t->D[i] & RARE ? 0 : (t->D[i] & 63) | (t->D[i] >> 6 & 15) << 5 | (t->D[i] >> 10 & 32767) << 9;
			for (int i = 0; i < NF; i++) {
				int N = 4 * Gs[i], S = 96; size_t G = 300, ng; if (B->ntok < (size_t)N * G + 500) continue; ng = (B->ntok - 500) / ((size_t)N * G); double best = 1e30;
				for (int rep = 0; rep < 9; rep++) { double t0 = ns_now(); uint64_t p[32]; for (size_t g = 0; g < ng; g++) { for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](z, p, R, S); } t0 = ns_now() - t0; if (t0 < best) best = t0; }
				for (size_t g = 0; g < ng; g++) { uint64_t p[32]; for (int k = 0; k < N; k++) p[k] = K.t[B->tok0 + (g * (size_t)N + (size_t)k) * G].bitpos; F[i](z, p, R, S);
					for (int k = 0; k < N; k++) { uint32_t *q = (uint32_t *)R; int dead = 0; for (int s = 0; s < S; s++) dead += !(q[(s * Gs[i] + k / 4) * 16 + 8 + 2 * (k & 3)] & 31); lost += dead; all += S; if (!at[p[k]]) { kk[i] += S * 1.2; continue; } double u = (double)(at[p[k]] - 1 - (B->tok0 + (g * (size_t)N + (size_t)k) * G)); kk[i] += dead ? u * S / (S - dead + 1e-9) : u; } ss[i] += N * S; }
				tt[i] += best;
			}
		}
		printf("%-8.8s", strrchr(v[f], '/') + 1); for (int i = 0; i < NF; i++) { printf(" %4.2f (%4.2f)", tt[i] * ghz / kk[i], tt[i] * ghz / ss[i]); TT[i] += tt[i] / kk[i]; SS[i] += tt[i] / ss[i]; } printf("  %.1f%%\n", 100 * lost / all); free(d); free(z); free(K.t); free(K.b); free(at);
	}
	printf("%-8s", "MEAN"); for (int i = 0; i < NF; i++) printf(" %4.2f (%4.2f)", TT[i] * ghz / nf, SS[i] * ghz / nf); printf("\n"); return 0;
}
