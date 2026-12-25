/* Why is replay slower than its instruction count? The same loop with one thing
 * changed at a time (outputs are wrong where noted; only the timing matters). */
#include "tokens.h"
#include "cyc.h"
#include "zlib.h"
#include <immintrin.h>
typedef struct { uint16_t lit, len, off, pad; } seq;
#define NOINL __attribute__((noinline))
typedef uint8_t *(*fn)(const seq *, size_t, const uint8_t *, uint8_t *);
#define L32(p) _mm256_loadu_si256((const void *)(p))
#define S32(p, v) _mm256_storeu_si256((void *)(p), v)
#define L16(p) _mm_loadu_si128((const void *)(p))
#define S16(p, v) _mm_storeu_si128((void *)(p), v)
static NOINL uint8_t *bare32(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; S32(o, L32(lit)); o += l; lit += l; S32(o, L32(o - s->off)); o += s->len; } return o; }
static NOINL uint8_t *far32(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; S32(o, L32(lit)); o += l; lit += l; S32(o, L32(o - 32768 - s->off)); o += s->len; } return o; }
static NOINL uint8_t *bare16(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; S16(o, L16(lit)); o += l; lit += l; S16(o, L16(o - s->off)); o += s->len; } return o; }
static NOINL uint8_t *far16(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; S16(o, L16(lit)); o += l; lit += l; S16(o, L16(o - 32768 - s->off)); o += s->len; } return o; }
static NOINL uint8_t *nolit(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; o += l; lit += l; S32(o, L32(o - s->off)); o += s->len; } return o; }
/* one store per sequence: literals blended over the match */
static const uint8_t slide[96] __attribute__((aligned(32))) = { [32 ... 63] = 0, [0 ... 31] = 0xFF };
static NOINL uint8_t *blend32(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; __m256i k = L32(slide + 32 - l % 33); S32(o, _mm256_blendv_epi8(L32(o - s->off), L32(lit), k)); lit += l; o += l + s->len; } return o; }
#ifdef __AVX512VBMI2__
static NOINL uint8_t *blend64(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; __mmask64 k = _cvtu64_mask64(_bzhi_u64(~0ull, (unsigned)l)); _mm512_storeu_si512(o, _mm512_mask_loadu_epi8(_mm512_loadu_si512(o - s->off), k, lit)); lit += l; o += l + s->len; } return o; }
static NOINL uint8_t *blend32k(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; __mmask32 k = _cvtu32_mask32(_bzhi_u32(~0u, (unsigned)l)); S32(o, _mm256_mask_loadu_epi8(L32(o - s->off), k, lit)); lit += l; o += l + s->len; } return o; }
#else
#define blend64 blend32
#define blend32k blend32
#endif
/* Correct replay with a single rare branch: a match is plain when it is at most
 * 32 bytes and does not overlap itself (len <= offset). Short offsets alone are fine. */
static uint8_t rep[33][32] __attribute__((aligned(64)));
static NOINL uint8_t *special(const seq *s, const uint8_t **litp, uint8_t *o) {
	size_t l = s->lit, m = s->len, d = s->off; const uint8_t *lit = *litp;
	for (size_t i = 0; i < l; i += 32) S32(o + i, L32(lit + i));
	*litp = lit + l; o += l; uint8_t *e = o + m; if (!m) return o;
	if (d >= 32) { const uint8_t *f = o - d; do { S32(o, L32(f)); o += 32; f += 32; } while (o < e); return e; }
#ifdef __AVX512VBMI__
	__m256i v = _mm256_permutexvar_epi8(L32(rep[d]), L32(o - d));
#else
	__m256i v = d <= 16 ? _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(L16(o - d)), L32(rep[d])) : ({ uint8_t t[64]; for (int i = 0; i < 64; i++) t[i] = i < (int)d ? o[i - (long)d] : t[i - d]; L32(t); });
#endif
	size_t st = 32 - 32 % d; do { S32(o, v); o += st; } while (o < e); return e;
}
#define ONE do { size_t l = s->lit, m = s->len, d = s->off; if (__builtin_expect((l | m) > 32 || m > d, 0)) { o = special(s, &lit, o); s++; break; } S32(o, L32(lit)); o += l; lit += l; S32(o, L32(o - d)); o += m; s++; } while (0)
static NOINL uint8_t *plain1(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { const seq *e = s + n; while (s < e) ONE; return o; }
static NOINL uint8_t *plain4(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { const seq *e = s + n; while (e - s >= 4) { ONE; ONE; ONE; ONE; } while (s < e) ONE; return o; }
/* literals in 16-byte steps: fewer line crossings, but longer runs become rare cases */
#define ONE16 do { size_t l = s->lit, m = s->len, d = s->off; if (__builtin_expect(l > 16 || m > 32 || m > d, 0)) { o = special(s, &lit, o); s++; break; } S16(o, L16(lit)); o += l; lit += l; S32(o, L32(o - d)); o += m; s++; } while (0)
static NOINL uint8_t *plain16(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { const seq *e = s + n; while (e - s >= 4) { ONE16; ONE16; ONE16; ONE16; } while (s < e) ONE16; return o; }
#define ONE1616 do { size_t l = s->lit, m = s->len, d = s->off; if (__builtin_expect((l | m) > 16 || m > d, 0)) { o = special(s, &lit, o); s++; break; } S16(o, L16(lit)); o += l; lit += l; S16(o, L16(o - d)); o += m; s++; } while (0)
static NOINL uint8_t *plain1616(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) { const seq *e = s + n; while (e - s >= 4) { ONE1616; ONE1616; ONE1616; ONE1616; } while (s < e) ONE1616; return o; }
int main(int c, char **v) { for (int d = 1; d <= 32; d++) for (int i = 0; i < 32; i++) rep[d][i] = (uint8_t)(i % d);
	static const fn F[] = { bare32, far32, bare16, far16, nolit, blend32, blend32k, plain1, plain4, plain16, plain1616 }; static const char *nm[] = { "bare32", "far32", "bare16", "far16", "nolit", "blend32", "blend32k", "plain1", "plain4", "plain16/32", "plain16" }; enum { NF = 11 };
	double ghz = core_ghz(), T[NF] = { 0 }, M = 0; int level = atoi(v[1]), only = getenv("ONLY") ? atoi(getenv("ONLY")) : -1; printf("%.2f GHz, cycles per sequence\n%-10s", ghz, "file"); for (int k = 0; k < NF; k++) printf(" %8s", nm[k]); printf("\n");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1), *out = calloc(n + 4096 + 131072, 1), *lit = calloc(n + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
		if (T_inflate(z, zn, &K)) return 1;
		seq *S = calloc(K.nt + 2, sizeof *S); size_t ns = 0, nl = 0, run = 0;
		for (size_t i = 0; i < K.nt; i++) { tok *t = &K.t[i]; if (t->len == 1) continue; if (!t->len) { lit[nl++] = (uint8_t)t->dist; run++; if (run == 60000) { S[ns++] = (seq){ (uint16_t)run, 0, 32, 0 }; run = 0; } } else { S[ns++] = (seq){ (uint16_t)run, t->len, t->dist, 0 }; run = 0; } }
		double best[NF]; for (int k = 0; k < NF; k++) best[k] = 1e30;
		for (int r = 0; r < (only < 0 ? 25 : 200); r++) for (int k = 0; k < NF; k++) { if (only >= 0 && k != only) continue; if (k > 6) memset(out + 98304, 0, n); double t = ns_now(); F[k](S, ns, lit, out + 98304); t = ns_now() - t; if (k > 6 && r < 2 && memcmp(out + 98304, d, n - run)) { printf("%s WRONG\n", nm[k]); return 1; } if (t < best[k]) best[k] = t; }
		printf("%-10.10s", strrchr(v[f], '/') + 1); for (int k = 0; k < NF; k++) { printf(" %8.2f", best[k] * ghz / (double)ns); T[k] += best[k]; } printf("\n"); M += (double)ns; free(d); free(z); free(out); free(lit); free(S); free(K.t); free(K.b);
	}
	printf("%-10s", "ALL"); for (int k = 0; k < NF; k++) printf(" %8.2f", T[k] * ghz / M); printf("\n"); return 0;
}
