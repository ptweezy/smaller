#include "dec512.h"
#include "cyc.h"
#include "zlib.h"
int main(int c, char **v) {
	for (int d = 1; d <= 32; d++) for (int i = 0; i < 32; i++) rep[d][i] = (uint8_t)(i % d);
	double ghz = core_ghz(), slack = atof(v[3]), TB = 0, TT = 0; int level = atoi(v[1]), K = atoi(v[2]); printf("%d lanes, %d steps, slack %.2f\n%-9s  GB/s  cyc/byte cyc/step  useful%%  lanes/round broken%%  steps/round  special/100 steps  stuck/100 | lanes cyc/step  replay cyc/record  rest%%\n", NLANE, K, slack, "file");
	for (int f = 4; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 65536, 1), *out = calloc(n + 65536 + 65536, 1); toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		dtab *tb = aligned_alloc(64, T.nb * ((sizeof *tb + 63) & ~63ul)); size_t sz = (sizeof *tb + 63) & ~63ul; for (size_t b = 0; b < T.nb; b++) if (T.b[b].type) dt_build((dtab *)((char *)tb + b * sz), T.b[b].ll, T.b[b].dl);
		uint8_t *o0 = out + 65536, *o; double best = 1e30, bl, br; int R = 15;
		for (int r = 0; r < R; r++) { memset(o0, 0, n); memset(&st, 0, sizeof st); tl = tr = 0; double t0 = ns_now(), bps = 14; o = o0;
			for (size_t b = 0; b < T.nb; b++) { uint64_t e = 0; if (!T.b[b].type) { fprintf(stderr, "stored block\n"); return 1; } o = block((dtab *)((char *)tb + b * sz), z, T.b[b].data_bit, zn * 8, o, &bps, K, slack, &e); if (!o) { printf("%s: decode error in block %zu\n", v[f], b); return 1; } }
			t0 = ns_now() - t0; if (t0 < best) { best = t0; bl = tl; br = tr; } if ((size_t)(o - o0) != n || memcmp(o0, d, n)) { size_t i = 0; while (i < n && o0[i] == d[i]) i++; printf("%s: WRONG at %zu of %zu\n", v[f], i, n); return 1; } }
		printf("%-9.9s %5.2f  %7.3f %8.2f  %6.1f  %8.1f  %6.1f  %9.0f  %12.2f %14.2f  | %8.2f %14.2f %12.1f\n", strrchr(v[f], '/') + 1, n / best, best * ghz / n, best * ghz / st.steps, 100 * st.useful / st.steps, st.lanes / st.rounds, 100 * st.broken / st.rounds, st.steps / st.rounds / NLANE, 100 * st.special / st.useful, 100 * st.stuck / st.steps, bl * ghz / st.steps, br * ghz / st.useful, 100 * (best - bl - br) / best); TB += n; TT += best;
		free(d); free(z); free(out); free(tb); free(T.t); free(T.b);
	}
	printf("ALL       %5.2f\n", TB / TT); return 0;
}
