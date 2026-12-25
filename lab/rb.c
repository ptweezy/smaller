/* Which replay loop is fastest? Captures the library's records, and then replays them again and again: with the
 * library's own function and with the loops below. Every segment's records are first copied to a buffer like
 * the one in struct lanes, so that they come from the L2 cache as in the decoder.
 *	rb LEVEL FILES...	build: see lab/rb.sh */
#define _GNU_SOURCE
#define inflate zmash_inflate
#include "../src/inflate.c"
#undef inflate
#include "cyc.h"
#include "prof.h"
#include <zlib.h>
#include <stdio.h>
#if ARCH_ARM64
#define REPLAY replay_neon
#define TGT
#elif defined(USE512)
#define REPLAY replay_avx512
#define TGT TARGET_AVX512
#else
#define REPLAY replay_avx2
#define TGT TARGET_AVX2
#endif
typedef struct { long at, n; size_t out, size; int block; } seg;
#define CAPN (1L << 23)
static u32 *RE; static long nr; static seg *S; static long ns; static struct tables *TB; static int nb;
u8 *rb_capture(REPLAY_ARGS) {
	const u32 *r0 = *recp; u8 *o0 = out; static u64 lastsig;
	out = REPLAY(t, recp, end, rest, out_begin, out, out_end, why);
	long n = *recp - r0; u64 sig = 0; for (int i = 0; i < 4096; i++) sig = sig * 0x9E3779B97F4A7C15ull + t->litlen[i]; for (int i = 0; i < 256; i++) sig = sig * 0x9E3779B97F4A7C15ull + t->offset_info[i];
	if (!nb || sig != lastsig) { TB[nb++] = *t; lastsig = sig; }
	for (int p = 0; p < RECORD_PARTS; p++) memcpy(RE + p * CAPN + nr, r0 + p * rest, n * 4);
	S[ns++] = (seg){ nr, n, (size_t)(o0 - out_begin), (size_t)(out - o0), nb - 1 }; nr += n; return out;
}
#include "rb_loops.h"

int main(int c, char **v) {
	enum { N = ARRAY_LEN(loops) };
	double ghz = core_ghz(); RE = malloc((RECORD_PARTS * CAPN + 1024) * 4); S = malloc(sizeof(seg) * 1000000); TB = aligned_alloc(64, sizeof(struct tables) * 3000); zmash_detect_cpu();
	u64 t0 = PROF_TICK(); double n0 = ns_now(); while (ns_now() - n0 < 2e7); double f = ghz * (ns_now() - n0) / (PROF_TICK() - t0);	/* cycles per tick */
	u32 *buf = aligned_alloc(4096, 4096 * (RECORD_PARTS * REST / 1024 + 2)); const int rounds = getenv("ROUNDS") ? atoi(getenv("ROUNDS")) : 30, only = getenv("ONLY") ? atoi(getenv("ONLY")) : -1;
	printf("%-9s %6s | cycles per record:", "file", "rec/KB"); for (int w = 0; w < N; w++) printf(" %8s", loops[w].name); printf("\n"); double all[N] = { 0 }; long alln = 0;
	for (int k = 2; k < c; k++) {
		FILE *fp = fopen(v[k], "rb"); fseek(fp, 0, SEEK_END); size_t n = ftell(fp); rewind(fp); u8 *in = malloc(n + 64), *z = calloc(n + n / 8 + 4096, 1), *o = malloc(n + 4096); fread(in, 1, n, fp); fclose(fp);
		z_stream zs = { 0 }; deflateInit2(&zs, atoi(v[1]), 8, -15, 8, 0); zs.next_in = in; zs.avail_in = n; zs.next_out = z; zs.avail_out = n + n / 8 + 4000; deflate(&zs, Z_FINISH); size_t zn = zs.total_out, m; deflateEnd(&zs);
		nr = ns = nb = 0; zmash_decompressor *d = zmash_decompressor_new(); if (zmash_decompress(d, ZMASH_RAW, z, zn, o, n + 4096, 0, &m) || m != n || memcmp(in, o, n)) return printf("bad\n"), 1;
		double D[N]; long na = 0; for (int w = 0; w < N; w++) D[w] = 1e30;
		for (long i = 0; i < ns; i++) if (S[i].out > 40000 && S[i].out < n - 40000) na += S[i].n;
		for (int r = 0; r < rounds; r++) for (int w = 0; w < N; w++) {
			if (only >= 0 && w != only) continue;
			u64 sum = 0;
			for (long i = 0; i < ns; i++) {
				const seg *g = S + i; if (!g->n || g->out <= 40000 || g->out >= n - 40000 || g->n > LANE_STRIDE) continue;
				u32 *b = buf + i % LANES * LANE_STRIDE; const u32 *rp = b; for (int p = 0; p < RECORD_PARTS; p++) memcpy(b + p * REST, RE + p * CAPN + g->at, g->n * 4);
				int why; u8 *w0 = o + g->out; u64 t = PROF_TICK(); u8 *w1 = loops[w].f(TB + g->block, &rp, b + g->n, REST, o, w0, o + n + 4096, &why); sum += PROF_TICK() - t;
				if (w1 != w0 + g->size) return printf("%s: wrong size, %s, segment %ld: %ld instead of %ld, %ld records\n", v[k], loops[w].name, i, (long)(w1 - w0), (long)g->size, g->n), 1;
				if (!r) memcpy(w1, in + (w1 - o), MIN(400, n - (w1 - o)));	/* it may write too far */
			}
			if (!r && memcmp(o, in, n)) return printf("%s: wrong output, %s\n", v[k], loops[w].name), 1;
			D[w] = MIN(D[w], sum * f);
		}
		printf("%-9.9s %6.1f |                   ", strrchr(v[k], '/') + 1, 1024. * nr / n); for (int w = 0; w < N; w++) printf(" %8.2f", only >= 0 && w != only ? 0 : D[w] / na), all[w] += D[w]; printf("\n"); fflush(stdout); alln += n;
		free(in); free(z); free(o); zmash_decompressor_free(d);
	}
	printf("%-9s cycles per KB:              ", "ALL"); for (int w = 0; w < N; w++) printf(" %8.0f", only >= 0 && w != only ? 0 : all[w] / alln * 1024); printf("\n");
}
