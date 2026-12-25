/* How long does a lane that starts at a guessed bit position take to fall into
 * step with the true tokens? Also: how often are codes too long for the tables?
 *   sync LEVEL FILES... */
#include "dectab.h"
#include "zlib.h"
static int cmp(const void *a, const void *b) { return *(const int *)a - *(const int *)b; }
static uint64_t bits(const uint8_t *z, uint64_t p) { uint64_t v; memcpy(&v, z + (p >> 3), 8); return v >> (p & 7); }
int main(int c, char **v) {
	int level = atoi(v[1]); dtab *t = malloc(sizeof *t); static int X[1 << 20];
	printf("%-9s guesses  tokens to sync: mean  p50  p90  p99  >200   restarts/guess | bits to sync mean | rare%%: L>10  L>11  L>12  D>7   D>8   D>9\n", "file");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks K; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
		if (T_inflate(z, zn, &K)) return 1;
		uint8_t *start = calloc(zn * 8 + 512, 1); int ng = 0; double re = 0, sb = 0, sm = 0; int lg = 0; double r[6] = { 0 }, nt = 0;
		for (size_t i = 0; i < K.nt; i++) start[K.t[i].bitpos] = 1;
		for (size_t b = 0; b < K.nb; b++) {
			blk *B = &K.b[b]; if (B->type != 2 || B->ntok < 3000) continue; dt_build(t, B->ll, B->dl);
			for (size_t i = B->tok0; i < B->tok0 + B->ntok; i++) { uint64_t q = bits(z, K.t[i].bitpos); int a = t->nl[q & 32767]; r[0] += a > 10; r[1] += a > 11; r[2] += a > 12; if (K.t[i].len > 2) { uint32_t e = dt_lone(t->sl[q & 32767], a); int o = t->nd[(q >> (e & 63)) & 32767]; r[3] += o > 7; r[4] += o > 8; r[5] += o > 9; } nt++; }
			uint64_t lo = K.t[B->tok0].bitpos, hi = K.t[B->tok0 + B->ntok - 2000].bitpos;
			for (uint64_t g = lo + 50; g < hi && ng < 1 << 20; g += 1009) {
				uint64_t p = g; int k = 0;
				while (!start[p] && k < 1900) {
					uint64_t q = bits(z, p); int a = t->nl[q & 32767], s = t->sl[q & 32767], o;
					if (!a || s == 256) { re++; p++; continue; }
					uint32_t e = dt_lone(s, a); p += e & 63; k++;
					if (s > 256) { q >>= e & 63; o = t->nd[q & 32767]; if (!o) { re++; p++; continue; } p += (unsigned)(o + T_dext[t->sd[q & 32767]]); }
				}
				X[ng++] = k; sm += k; sb += (double)(p - g); lg += k > 200;
			}
		}
		if (ng) { qsort(X, (size_t)ng, sizeof *X, cmp); printf("%-9.9s %7d %21.1f %4d %4d %4d %4.1f%% %12.2f %21.0f        ", strrchr(v[f], '/') + 1, ng, sm / ng, X[ng / 2], X[ng * 9 / 10], X[ng * 99 / 100], 100.0 * lg / ng, re / ng, sb / ng); for (int i = 0; i < 6; i++) printf(" %5.2f", 100 * r[i] / nt); printf("\n"); }
		free(start); free(d); free(z); free(K.t); free(K.b);
	}
	return 0;
}
