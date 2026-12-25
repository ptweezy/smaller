/* How should lanes share a block? Simulates policies on real blocks with a simple cost model.
 *   steal LEVEL FILES...    (the lanes' steps are exact; the costs in cycles are assumptions, see below) */
#define N 8
#define main lk_main
#include "lk.c"
#undef main
#define ROW 32.0	/* one step of all 8 lanes */
#define EVENT 45.0	/* stopping, looking at all lanes and starting again */
#define MEET 200.0	/* finding where two lanes met */
#define REPAIR 25.0	/* one step on its own */
typedef struct { const char *name; int known, steal, split, sync, bmin, bmax; double guess; } policy;
typedef struct { uint32_t start, target; int lane, first, last, next; uint32_t end; } seg;
enum { MAXS = 60000 };
static uint32_t *trace[8]; static uint32_t *nxt; static uint64_t nxt_base;
static double sim(const policy *P, uint32_t begin, uint32_t end, double bps, double *useful) {
	double cost = 0; uint32_t pos = begin; long rows = 0;
	while (pos < end) {
		uint32_t span = P->known ? end - pos : (uint32_t)((end - begin) * P->guess) > pos - begin ? (uint32_t)((end - begin) * P->guess) - (pos - begin) : 9600; if (span < 2400) span = 2400;
		uint32_t cap = (uint32_t)(8 * 1900 * bps); if (span > cap) { int r = (span + cap - 1) / cap; span /= r; }
		static seg S[4096]; int ns = 0, act[8]; uint32_t p[8]; int i = 0;
		for (int k = 0; k < 8; k++) { S[ns] = (seg){ pos + (uint64_t)span * k / 8, pos + (uint64_t)span * (k + 1) / 8, k, 0, -1, k < 7 ? ns + 1 : -1, 0 }; act[k] = ns; p[k] = S[ns].start; ns++; }
		uint32_t rend = pos + span;
		for (;;) {
			/* how long until something can happen? */
			double m = 1e9; for (int k = 0; k < 8; k++) if (act[k] >= 0) { uint32_t goal = S[act[k]].target + (S[act[k]].next >= 0 ? P->sync : 0); double st = goal > p[k] ? (goal - p[k]) / bps : 0; if (st < m) m = st; }
			int b = (int)m + 1; if (b < P->bmin) b = P->bmin; if (b > P->bmax) b = P->bmax;
			for (int k = 0; k < 8; k++) for (int j = 0; j < b; j++) { if (i + j < MAXS) trace[k][i + j] = p[k]; if (act[k] >= 0) p[k] += nxt[p[k]] ? nxt[p[k]] : 1; }
			i += b; rows += b; cost += b * ROW + EVENT;
			int left = 0;
			for (int k = 0; k < 8; k++) if (act[k] >= 0) { seg *s = &S[act[k]]; if (p[k] >= s->target + (s->next >= 0 ? P->sync : 0)) { s->last = i; s->end = p[k]; act[k] = -1; } else left++; }
			if (!left) break;
			if (P->steal) for (int k = 0; k < 8; k++) if (act[k] < 0) {
				int bj = -1; uint32_t br = P->split; for (int j = 0; j < 8; j++) if (act[j] >= 0 && S[act[j]].target > p[j] && S[act[j]].target - p[j] > br) { br = S[act[j]].target - p[j]; bj = j; }
				if (bj < 0) break;
				seg *o = &S[act[bj]]; uint32_t at = p[bj] + br / 2; S[ns] = (seg){ at, o->target, k, i, -1, o->next, 0 }; o->target = at; o->next = ns; act[k] = ns; p[k] = at; ns++; cost += 30;
			}
		}
		/* follow the track */
		uint32_t q = pos; int s = 0;
		while (1) {
			if (S[s].next < 0) { while (q < S[s].end) q += nxt[q] ? nxt[q] : 1, (*useful)++; break; }
			seg *n = &S[S[s].next]; cost += MEET; int j = n->first;
			while (q < S[s].end && q != trace[n->lane][j]) { while (j < n->last && trace[n->lane][j] < q) j++; if (q == trace[n->lane][j]) break; q += nxt[q] ? nxt[q] : 1; (*useful)++; }
			if (q >= S[s].end) { cost += 60; while (q < n->end) { while (j < n->last && trace[n->lane][j] < q) j++; if (q == trace[n->lane][j]) break; q += nxt[q] ? nxt[q] : 1; (*useful)++; cost += REPAIR; } }
			s = S[s].next; if (q >= end) break;
		}
		pos = q; (void)rend;
	}
	(void)rows; return cost;
}
int main(int c, char **v) {
	int level = atoi(v[1]); for (int k = 0; k < 8; k++) trace[k] = malloc((MAXS + 1000) * 4);
	static const policy P[] = {
		{ "guess", 0, 0, 0, 220, 64, 64, 1.0 }, { "known", 1, 0, 0, 220, 64, 64, 1 }, { "known,var", 1, 0, 0, 220, 16, 128, 1 },
		{ "st1500", 1, 1, 1500, 220, 16, 128, 1 }, { "st2500", 1, 1, 2500, 220, 16, 128, 1 }, { "st4000", 1, 1, 4000, 220, 16, 128, 1 }, { "st6000", 1, 1, 6000, 220, 16, 128, 1 }, { "st9000", 1, 1, 9000, 220, 16, 128, 1 },
		{ "sync150", 1, 1, 4000, 150, 16, 128, 1 }, { "sync300", 1, 1, 4000, 300, 16, 128, 1 }, { "sync400", 1, 1, 4000, 400, 16, 128, 1 }, { "bmin32", 1, 1, 4000, 220, 32, 128, 1 }, { "bmin8", 1, 1, 4000, 220, 8, 128, 1 } };
	enum { NP = sizeof P / sizeof *P }; double T[NP] = { 0 }, U[NP] = { 0 };
	printf("%-9s", "eff. %"); for (int i = 0; i < NP; i++) printf(" %9s", P[i].name); puts("");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 131072, 1); toks T_; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000);
		deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T_)) return 1;
		static dtab t; double Cf[NP] = { 0 }, Uf[NP] = { 0 };
		for (size_t b = 0; b < T_.nb; b++) {
			dt_build(&t, T_.b[b].ll, T_.b[b].dl); uint64_t p0 = T_.b[b].data_bit, p1 = T_.b[b].end_bit; size_t len = p1 - p0 + 200000; nxt = realloc(nxt, len * 4); nxt_base = p0;
			for (size_t i = 0; i < len; i++) { uint64_t p = p0 + i, w = rd(z + (p >> 3)) >> (p & 7); uint32_t e = t.L[w & ((1u << LB) - 1)], x; uint64_t q = w >> (e & 63); if (__builtin_add_overflow(e, t.D[(e & 0x300) | (uint8_t)q], &x)) { uint64_t r; nxt[i] = (uint32_t)(fix(&t, z, p, &r) - p); } else nxt[i] = x >> 26; }
			double steps = 0; for (uint32_t q = 0; q < p1 - p0; q += nxt[q] ? nxt[q] : 1) steps++;
			for (int i = 0; i < NP; i++) { double u = 0; Cf[i] += sim(&P[i], 0, (uint32_t)(p1 - p0), (p1 - p0) / steps, &u); Uf[i] += steps; }
		}
		printf("%-9.9s", strrchr(v[f], '/') + 1); for (int i = 0; i < NP; i++) { printf(" %9.1f", 100 * Uf[i] * ROW / 8 / Cf[i]); T[i] += Cf[i]; U[i] += Uf[i]; } puts(""); fflush(stdout); free(d); free(z);
	}
	printf("%-9s", "ALL"); for (int i = 0; i < NP; i++) printf(" %9.1f", 100 * U[i] * ROW / 8 / T[i]); puts(""); return 0;
}
