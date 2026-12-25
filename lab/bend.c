/* How well can the end of a block be predicted from its code lengths and the symbol count of the block before?
 *   bend LEVEL FILES...    (LEVEL 0-9 = zlib, 101-112 = libdeflate 1-12, 201-203 = igzip via files made elsewhere) */
#include "tokens.h"
#include <math.h>
#include <zlib.h>
static double est(const uint8_t *ll, const uint8_t *dl) {
	double b = 0, m = 0, o = 0, sl = 0, so = 0;
	for (int i = 0; i < 286; i++) if (ll[i]) { double p = pow(2, -ll[i]); b += p * (ll[i] + (i > 256 ? T_lext[i - 257] : 0)); if (i > 256) m += p; sl += p; }
	for (int i = 0; i < 30; i++) if (dl[i]) { double p = pow(2, -dl[i]); o += p * (dl[i] + T_dext[i]); so += p; }
	return b / sl + m / sl * (so ? o / so : 0);
}
static int cmp(const void *a, const void *b) { double x = *(double *)a, y = *(double *)b; return x < y ? -1 : x > y; }
int main(int c, char **v) {
	int level = atoi(v[1]); static double all[100000]; size_t na = 0; printf("%-9s blocks  symbols: min..max | true / predicted bits: min p10 p50 p90 max\n", "file");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 131072, 1); toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000);
		deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		static double r[100000]; size_t nr = 0; size_t mn = 1e9, mx = 0;
		for (size_t b = 0; b < T.nb; b++) { size_t k = T.b[b].ntok - 1; if (b + 1 < T.nb) { if (k < mn) mn = k; if (k > mx) mx = k; } r[nr] = (double)(T.b[b].end_bit - T.b[b].data_bit) / (est(T.b[b].ll, T.b[b].dl) * (k + 1)); all[na++] = r[nr++]; }
		qsort(r, nr, 8, cmp); printf("%-9.9s %6zu  %6zu..%6zu | %.3f %.3f %.3f %.3f %.3f\n", strrchr(v[f], '/') + 1, T.nb, mn, mx, r[0], r[nr / 10], r[nr / 2], r[nr * 9 / 10], r[nr - 1]); free(d); free(z);
	}
	qsort(all, na, 8, cmp); printf("%-9s %6zu %16s | %.3f %.3f %.3f %.3f %.3f\n", "ALL", na, "", all[0], all[na / 10], all[na / 2], all[na * 9 / 10], all[na - 1]);
}
