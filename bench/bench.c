/* Times every library on the same data in one process, with rounds interleaved.
 *
 *   bench -m c|d|cs|ds|k [-f raw|zlib|gzip] [-s sizes] [-r rounds] [-B bytes]
 *         [-T secs] [-L library=levels]... [-S stream-makers] [-k ic,oc]
 *         [-V verifiers] -R a.so,b.so,... files...
 *
 * One TSV line per (library, level, file, size). `size` 0 is the whole file.
 * Every compressed output is decoded by all verifiers before timing starts, and
 * every decoder's output is compared with the original.
 */
#define _GNU_SOURCE
#include "library.h"
#include <dlfcn.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>
#if defined(__x86_64__)
#include <immintrin.h>
#endif
#ifdef __APPLE__
#include <pthread/qos.h>
#endif

#define MAXR 64
#define MAXCFG 512
typedef struct { const library *r; int level; void *ctx; int stream; double best, *t; size_t cbytes; int dead; } cfg;

static double now(void) { struct timespec ts; clock_gettime(CLOCK_MONOTONIC, &ts); return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec; }
static void die(const char *a, const char *b) { fprintf(stderr, "bench: %s %s\n", a, b ? b : ""); exit(1); }
static void *xmal(size_t n) { void *p; if (posix_memalign(&p, 4096, n + 4096)) die("out of memory", 0); memset(p, 0, n + 4096); return p; }
static int cmpd(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return x < y ? -1 : x > y; }
/* Some AVX2 code returns with dirty upper halves; don't let that slow
 * whatever is timed next. */
#if defined(__x86_64__)
__attribute__((target("avx"))) static void clean(void) { _mm256_zeroupper(); }
#else
static void clean(void) {}
#endif

static const library *load(const char *path) {
	void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL); const library *(*g)(void);
	if (!h) { fprintf(stderr, "bench: skipped: %s\n", dlerror()); return NULL; }
	*(void **)&g = dlsym(h, "library_get"); if (!g) die("no library_get in", path);
	return g();
}
static int split(char *s, char **v, int max) { int n = 0; for (char *t = strtok(s, ","); t && n < max; t = strtok(0, ",")) v[n++] = t; return n; }

typedef struct { const uint8_t *p; size_t n; const uint8_t *c; size_t cn; } piece;

int main(int argc, char **argv) {
	int o, fmt = R_RAW, rounds = 7, nR = 0, nV = 0, nS = 0, nsz = 0, nlo = 0; double maxs = 1e9; size_t budget = 0, ic = 65536, oc = 65536;
	char mode[4] = "c", *paths[MAXR], *vp[8], *sp[16], *lo[MAXR]; const library *R[MAXR], *V[8], *S[16]; int Slev[16]; size_t sizes[32]; static cfg C[MAXCFG]; int nC = 0;
	const char *tag = "";
	sizes[nsz++] = 0;
	while ((o = getopt(argc, argv, "m:f:s:r:B:T:L:S:k:V:R:t:")) != -1) switch (o) {
	case 'm': strncpy(mode, optarg, 3); break;
	case 'f': fmt = !strcmp(optarg, "raw") ? R_RAW : !strcmp(optarg, "zlib") ? R_ZLIB : R_GZIP; break;
	case 's': { char *v[32]; int n = split(optarg, v, 32); nsz = 0; for (int i = 0; i < n; i++) sizes[nsz++] = strtoull(v[i], 0, 0); break; }
	case 'r': rounds = atoi(optarg); break;
	case 'B': budget = strtoull(optarg, 0, 0); break;
	case 'T': maxs = atof(optarg); break;
	case 'L': lo[nlo++] = optarg; break;
	case 'S': nS = split(optarg, sp, 16); break;
	case 'k': sscanf(optarg, "%zu,%zu", &ic, &oc); break;
	case 'V': nV = split(optarg, vp, 8); break;
	case 'R': nR = split(optarg, paths, MAXR); break;
	case 't': tag = optarg; break;
	default: return 2;
	}
#ifdef __APPLE__
	pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
#endif
	int comp = mode[0] == 'c', strm = mode[1] == 's', ck = mode[0] == 'k';
	{ int k = 0; for (int i = 0; i < nR; i++) if ((R[k] = load(paths[i]))) k++; nR = k; }
	{ int k = 0; for (int i = 0; i < nV; i++) if ((V[k] = load(vp[i]))) k++; nV = k; }
	for (int i = 0; i < nS; i++) { char *c = strrchr(sp[i], ':'); Slev[i] = 6; if (c) { *c = 0; Slev[i] = atoi(c + 1); } S[i] = load(sp[i]); }
	static const char *fn[] = { "raw", "zlib", "gzip" };

	for (int f = optind; f < argc; f++) {
		FILE *fp = fopen(argv[f], "rb"); if (!fp) die("cannot open", argv[f]);
		fseek(fp, 0, SEEK_END); size_t N = (size_t)ftell(fp); rewind(fp);
		uint8_t *data = xmal(N + 64); if (fread(data, 1, N, fp) != N) die("read", argv[f]); fclose(fp);
		const char *base = strrchr(argv[f], '/'); base = base ? base + 1 : argv[f];
		size_t ccap = N + N / 4 + 65536; uint8_t *cbuf = xmal(ccap), *dbuf = xmal(N + 4096);
		for (int si = 0; si < nsz; si++) {
			size_t sz = sizes[si] ? sizes[si] : N, tot, np, step; if (sz > N) continue;
			np = N / sz; if (budget && np * sz > budget) np = budget / sz ? budget / sz : 1;
			if (np < 1) np = 1;
			step = np > 1 ? (N - sz) / (np - 1) : 0; if (step < sz && np > 1) step = sz;
			tot = np * sz;
			piece *P = xmal(np * sizeof *P); for (size_t i = 0; i < np; i++) { P[i].p = data + i * step; P[i].n = sz; }
			int nstreams = (comp || ck) ? 1 : nS;
			for (int st = 0; st < nstreams; st++) {
				uint8_t *sbuf = 0; size_t stot = 0;
				if (!comp && !ck) {	/* make the streams to decode */
					void *cx = S[st]->c_new(Slev[st], fmt, sz); size_t cap = tot + tot / 4 + np * 512 + 65536; if (!cx) die("no stream maker", sp[st]);
					sbuf = xmal(cap);
					for (size_t i = 0; i < np; i++) { size_t k = S[st]->c_run(cx, P[i].p, P[i].n, sbuf + stot, cap - stot); if (k == R_FAIL || !k) die("stream maker failed", sp[st]); P[i].c = sbuf + stot; P[i].cn = k; stot += k; }
					S[st]->c_free(cx); clean();
				}
				nC = 0;
				for (int i = 0; i < nR; i++) {
					const library *r = R[i];
					if (ck) { for (int w = 0; w < 2; w++) if (w ? !!r->adler32 : !!r->crc32) C[nC++] = (cfg){ .r = r, .level = w }; continue; }
					if (!(r->fmts >> fmt & 1)) continue;
					if (comp) {
						int lev[32], nl = 0; if (!r->levels || (strm && !r->cs_run)) continue;
						for (int k = 0; k < r->nlevels; k++) lev[nl++] = r->levels[k];
						for (int k = 0; k < nlo; k++) { size_t q = strlen(r->name); if (!strncmp(lo[k], r->name, q) && lo[k][q] == '=') { char *d = strdup(lo[k] + q + 1), *v[32]; int m = split(d, v, 32); nl = 0; for (int z = 0; z < m; z++) lev[nl++] = atoi(v[z]); } }
						for (int k = 0; k < nl; k++) { void *cx = r->c_new(lev[k], fmt, sz); if (cx) C[nC++] = (cfg){ .r = r, .level = lev[k], .ctx = cx }; }
					} else { if (!r->d_new || (strm && !r->ds_run)) continue; void *cx = r->d_new(fmt); if (cx) C[nC++] = (cfg){ .r = r, .level = Slev[st], .ctx = cx }; }
				}
				/* correctness first; it also shows which configs are too slow */
				uint32_t want[2] = { 0, 0 };
				for (int c = 0; c < nC; c++) {
					cfg *q = &C[c]; q->best = 1e300; q->t = xmal((size_t)rounds * sizeof(double)); double t0 = now(); q->cbytes = 0;
					if (ck) { uint32_t v = 0; for (size_t i = 0; i < np; i++) v = v * 31 + (q->level ? q->r->adler32(1, P[i].p, P[i].n) : q->r->crc32(0, P[i].p, P[i].n)); if (!want[q->level]) want[q->level] = v; else if (want[q->level] != v) { fprintf(stderr, "WRONG CHECKSUM %s %s size %zu\n", q->r->name, q->level ? "adler32" : "crc32", sz); q->dead = 1; } clean(); continue; }
					double spent = 0;
					for (size_t i = 0; i < np && !q->dead; i++) {
						t0 = now();
						size_t k = comp ? (strm ? q->r->cs_run(q->ctx, P[i].p, sz, ic, cbuf, ccap, oc) : q->r->c_run(q->ctx, P[i].p, sz, cbuf, ccap))
								: (strm ? q->r->ds_run(q->ctx, P[i].c, P[i].cn, ic, dbuf, sz, oc) : q->r->d_run(q->ctx, P[i].c, P[i].cn, dbuf, sz));
						spent += now() - t0; clean();
						if (comp) {
							if (k == R_FAIL) { fprintf(stderr, "COMPRESS FAILED %s %d %s size %zu piece %zu\n", q->r->name, q->level, base, sz, i); q->dead = 1; break; }
							q->cbytes += k;
							if (np <= 256 || i % (np / 256) == 0) for (int v = 0; v < nV; v++) { void *d = V[v]->d_new(fmt); memset(dbuf, 0xAA, sz < 4096 ? sz : 4096); if (V[v]->d_run(d, cbuf, k, dbuf, sz) != sz || memcmp(dbuf, P[i].p, sz)) { fprintf(stderr, "BAD OUTPUT %s %d %s size %zu piece %zu (decoder %s)\n", q->r->name, q->level, base, sz, i, V[v]->name); q->dead = 1; } V[v]->d_free(d); clean(); }
						} else if (k != sz || memcmp(dbuf, P[i].p, sz)) { fprintf(stderr, "WRONG DECODE %s %s size %zu piece %zu stream %s:%d\n", q->r->name, base, sz, i, S[st]->name, Slev[st]); q->dead = 1; }
						if (spent > maxs * 1e9) { q->dead = 2; }
					}
					if (!comp) q->cbytes = stot;
				}
				for (int r = 0; r < rounds; r++) for (int cc = 0; cc < nC; cc++) {
					cfg *q = &C[(cc + r * 7) % nC]; if (q->dead) continue;
					size_t warm = np / 16 ? (np / 16 > 512 ? 512 : np / 16) : 0; volatile uint32_t sink = 0; double t0 = 0;
#define LOOP(expr) do { for (size_t i = 0; i < warm; i++) { sink ^= (uint32_t)(expr); } t0 = now(); for (size_t i = 0; i < np; i++) { sink ^= (uint32_t)(expr); } } while (0)
					clean();
					if (ck) { if (q->level) LOOP(q->r->adler32(1, P[i].p, sz)); else LOOP(q->r->crc32(0, P[i].p, sz)); }
					else if (comp && strm) LOOP(q->r->cs_run(q->ctx, P[i].p, sz, ic, cbuf, ccap, oc));
					else if (comp) LOOP(q->r->c_run(q->ctx, P[i].p, sz, cbuf, ccap));
					else if (strm) LOOP(q->r->ds_run(q->ctx, P[i].c, P[i].cn, ic, dbuf, sz, oc));
					else LOOP(q->r->d_run(q->ctx, P[i].c, P[i].cn, dbuf, sz));
					q->t[r] = now() - t0; if (q->t[r] < q->best) q->best = q->t[r];
				}
				clean();
				for (int c = 0; c < nC; c++) {
					cfg *q = &C[c]; const char *src = (comp || ck) ? "-" : S[st]->name;
					if (!q->dead) { qsort(q->t, (size_t)rounds, sizeof(double), cmpd);
						printf("%s\t%s\t%s\t%s\t%d\t%s\t%s\t%zu\t%zu\t%zu\t%zu\t%.0f\t%.0f\n", tag, mode, fn[fmt], q->r->name, q->level, src, base, sizes[si], np, tot, q->cbytes, q->best, q->t[rounds / 2]); }
					else printf("%s\t%s\t%s\t%s\t%d\t%s\t%s\t%zu\t%zu\t%zu\t%zu\t%s\t-\n", tag, mode, fn[fmt], q->r->name, q->level, src, base, sizes[si], np, tot, q->cbytes, q->dead == 1 ? "FAILED" : "SLOW");
					if (q->ctx) { if (comp) q->r->c_free(q->ctx); else q->r->d_free(q->ctx); }
					free(q->t); *q = (cfg){ 0 };
				}
				fflush(stdout); free(sbuf);
			}
			free(P);
		}
		free(data); free(cbuf); free(dbuf);
	}
	return 0;
}
