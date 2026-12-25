/* Ceiling for the second half of a decoder: turn already-decoded tokens into
 * output bytes, in several styles. The tokens are true ones from a real stream.
 *   replay LEVEL FILES...   (cycles per output byte and per match) */
#include "tokens.h"
#include "cyc.h"
#include "zlib.h"
#include <assert.h>
#if defined(__x86_64__)
#include <immintrin.h>
#else
#include <arm_neon.h>
#endif
typedef struct { uint16_t lit, len, off, pad; } seq;	/* literal run, match length, offset; 8 bytes */
#define NOINL __attribute__((noinline))
#if defined(__x86_64__)
typedef __m256i v32;
static inline v32 ld(const uint8_t *p) { return _mm256_loadu_si256((const void *)p); }
static inline void st(uint8_t *p, v32 v) { _mm256_storeu_si256((void *)p, v); }
#else
typedef uint8x16x2_t v32;
static inline v32 ld(const uint8_t *p) { return vld1q_u8_x2(p); }
static inline void st(uint8_t *p, v32 v) { vst1q_u8_x2(p, v); }
#endif
/* A: the usual way: branches on long literals, long matches and short offsets */
static NOINL uint8_t *replay_branchy(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) {
	for (const seq *e = s + n; s < e; s++) {
		size_t l = s->lit, m = s->len, d = s->off;
		st(o, ld(lit)); if (__builtin_expect(l > 32, 0)) for (size_t i = 32; i < l; i += 32) st(o + i, ld(lit + i));
		o += l; lit += l;
		const uint8_t *f = o - d; uint8_t *oe = o + m;
		if (__builtin_expect(d >= 32, 1)) { do { st(o, ld(f)); o += 32; f += 32; } while (__builtin_expect(o < oe, 0)); }
		else if (d >= 8) { do { memcpy(o, f, 8); o += 8; f += 8; } while (o < oe); }
		else if (d == 1) { memset(o, *f, m < 32 ? 32 : m); }
		else { do { o[0] = f[0]; o[1] = f[1]; o[2] = f[2]; o[3] = f[3]; o += d; if (o >= oe) break; } while (1); for (uint8_t *q = oe - m; q < oe; q++) *q = q[-(long)d]; }
		o = oe;
	}
	return o;
}
/* B: one rare branch for everything unusual; short offsets go through a byte
 * shuffle, so a match never takes a branch on its offset. */
static uint8_t pat[33][32] __attribute__((aligned(64)));
static uint8_t back[33];
static void init_pat(void) { for (int d = 1; d <= 32; d++) { int b = 32; for (int i = 0; i < 32; i++) pat[d][i] = (uint8_t)(b - d + i % d); } for (int d = 0; d <= 32; d++) back[d] = 32; }
static NOINL uint8_t *replay_flat(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) {
	for (const seq *e = s + n; s < e; s++) {
		size_t l = s->lit, m = s->len, d = s->off;
		st(o, ld(lit));
		if (__builtin_expect((l | m) > 32, 0)) {
			for (size_t i = 32; i < l; i += 32) st(o + i, ld(lit + i));
			o += l; lit += l;
			if (d >= 32) for (size_t i = 0; i < m; i += 32) st(o + i, ld(o + i - d));
			else for (size_t i = 0; i < m; i++) o[i] = o[(long)i - (long)d];
			o += m; continue;
		}
		o += l; lit += l;
#if defined(__AVX512VBMI__) && defined(__AVX512VL__)
		{ size_t dd = d < 32 ? d : 32, b = d < 32 ? 32 : d; st(o, _mm256_permutexvar_epi8(_mm256_sub_epi8(_mm256_load_si256((void *)pat[dd]), _mm256_set1_epi8(0)), ld(o - b))); }
#elif defined(__x86_64__)
		/* AVX2 has no byte shuffle across lanes: 16-byte patterns, twice */
		if (__builtin_expect(d >= 32, 1)) st(o, ld(o - d)); else { for (size_t i = 0; i < m; i++) o[i] = o[(long)i - (long)d]; }
#else
		{ size_t dd = d < 32 ? d : 32, b = d < 32 ? 32 : d; uint8x16x2_t t = vld1q_u8_x2(o - b), x = vld1q_u8_x2(pat[dd]), r; r.val[0] = vqtbl2q_u8(t, x.val[0]); r.val[1] = vqtbl2q_u8(t, x.val[1]); vst1q_u8_x2(o, r); }
#endif
		o += m;
	}
	return o;
}
/* C: the bare minimum, for the ceiling: wrong output for short offsets and
 * anything over 32 bytes, but the same loads, stores and pointer chain. */
static NOINL uint8_t *replay_bare(const seq *s, size_t n, const uint8_t *lit, uint8_t *o) {
	for (const seq *e = s + n; s < e; s++) { size_t l = s->lit; st(o, ld(lit)); o += l; lit += l; st(o, ld(o - s->off)); o += s->len; }
	return o;
}
int main(int c, char **v) {
	double ghz = core_ghz(), T[4] = { 0 }, B = 0, M = 0; int level = atoi(v[1]); init_pat(); printf("%.2f GHz\n%-10s %8s | %23s | %23s | %23s\n", ghz, "file", "seqs/KiB", "branchy c/B  c/seq  GB/s", "flat", "bare (wrong output)");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1), *out = calloc(n + 4096 + 65536, 1) , *lit = calloc(n + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
		if (T_inflate(z, zn, &K)) return 1;
		seq *S = calloc(K.nt + 2, sizeof *S); size_t ns = 0, nl = 0, run = 0; const uint8_t *q = d;
		for (size_t i = 0; i < K.nt; i++) { tok *t = &K.t[i]; if (t->len == 1) continue; if (!t->len) { lit[nl++] = (uint8_t)t->dist; run++; q++; if (run == 60000) { S[ns++] = (seq){ (uint16_t)run, 0, 32, 0 }; run = 0; } } else { S[ns++] = (seq){ (uint16_t)run, t->len, t->dist, 0 }; run = 0; q += t->len; } }
		if (run) S[ns++] = (seq){ (uint16_t)run, 0, 32, 0 };
		uint8_t *o = out + 65536; uint8_t *(*fn[3])(const seq *, size_t, const uint8_t *, uint8_t *) = { replay_branchy, replay_flat, replay_bare }; double best[3] = { 1e30, 1e30, 1e30 };
		for (int r = 0; r < 25; r++) for (int k = 0; k < 3; k++) { double t = ns_now(); uint8_t *e = fn[k](S, ns, lit, o); t = ns_now() - t; if (t < best[k]) best[k] = t; if (k < 2 && r == 0 && (e != o + n || memcmp(o, d, n))) { printf("%s: style %d WRONG\n", v[f], k); return 1; } }
		const char *nm = strrchr(v[f], '/') ? strrchr(v[f], '/') + 1 : v[f]; printf("%-10.10s %8.1f", nm, 1024.0 * (double)ns / (double)n);
		for (int k = 0; k < 3; k++) { printf(" | %7.3f %6.2f %7.2f ", best[k] * ghz / (double)n, best[k] * ghz / (double)ns, (double)n / best[k]); T[k] += best[k]; } printf("\n"); B += (double)n; M += (double)ns;
		free(d); free(z); free(out); free(lit); free(S); free(K.t); free(K.b);
	}
	printf("%-10s %8.1f", "ALL", 1024 * M / B); for (int k = 0; k < 3; k++) printf(" | %7.3f %6.2f %7.2f ", T[k] * ghz / B, T[k] * ghz / M, B / T[k]); printf("\n");
	return 0;
}
