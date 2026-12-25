/* Prototype decoder body with scalar lanes (all machines). Table entries are record templates,
 * so a step is: load bits, litlen entry, offset entry (masked), one 8-byte store.
 * One segment per lane per block; the block's size is estimated from its code lengths.
 *   decs LEVEL PREDICTED_TOKENS FILES... */
#include "tokens.h"
#include "cyc.h"
#include "zlib.h"
#if defined(__x86_64__)
#include <immintrin.h>
#define LOWB(x, n) _bzhi_u64(x, (unsigned)(n))
#define L32(p) _mm256_loadu_si256((const void *)(p))
#define S32(p, v) _mm256_storeu_si256((void *)(p), v)
#define CP32(d, s) S32(d, L32(s))
#else
#include <arm_neon.h>
#define LOWB(x, n) ((x) & ((1ull << ((n) & 63)) - 1))
#define CP32(d, s) vst1q_u8_x2(d, vld1q_u8_x2(s))
#endif
#ifndef N
#define N 6
#endif
#ifndef LB
#define LB 12
#endif
#ifndef DB
#define DB 9
#endif
#define KMAX 4096
#define NOINL __attribute__((noinline))
#define UNL(x) __builtin_expect(!!(x), 0)
#define DUMMY 32767u
/* record: [15:0] literals, [31:16] offset-1, [47:32] output bytes (bit 47 = special), [54:48] literals count, bit 55 = match, [63:56] bits */
typedef uint64_t rec;
typedef struct { uint64_t L[1 << LB] __attribute__((aligned(64))), D[1 << DB]; uint16_t sl[1 << 15], sd[1 << 15]; uint8_t nl[1 << 15], nd[1 << 15]; double ebits, estep; } dtab;
static struct { double steps, useful, rounds, special, stuck, broken; } st; static double tl, tr;
static void dt_build(dtab *t, const uint8_t *ll, const uint8_t *dl) {
	T_dec *d = malloc(sizeof *d); T_build(d, ll, 286); memcpy(t->sl, d->sym, sizeof t->sl); memcpy(t->nl, d->len, sizeof t->nl); T_build(d, dl, 30); memcpy(t->sd, d->sym, sizeof t->sd); memcpy(t->nd, d->len, sizeof t->nd); free(d);
	double es = 0;
	for (uint32_t i = 0; i < 1u << LB; i++) {
		uint64_t n = t->nl[i], s = t->sl[i], b = 0, nl = 0, lits = 0, adv = 0, m = 0, off = DUMMY; if (!n || n > LB || s == 256) { t->L[i] = (uint64_t)DUMMY << 16; continue; }
		if (s < 256) { lits = s; nl = 1; b = n; uint32_t j = i >> n; uint64_t n2 = t->nl[j], s2 = t->sl[j]; if (n2 && n + n2 <= LB && s2 != 256) { if (s2 < 256) { lits |= s2 << 8; nl = 2; b += n2; s = 0; } else { s = s2; n = n2; } } else s = 0; }
		adv = nl; if (s > 256) { uint64_t x = T_lext[s - 257], len = T_lbase[s - 257], at = b + n; int sp = 0; if (at + x <= LB) len += (i >> at) & ((1u << x) - 1); else sp = 1; if (len > 32) sp = 1; b = at + x; m = 1; off = 0; adv = sp ? 0x8000 : nl + len; }
		t->L[i] = lits | off << 16 | adv << 32 | nl << 48 | m << 55 | b << 56; es += (double)b;
	}
	/* offset entry: [5:0] 16 - code length, [15:8] 16 + extra bits (end of the wanted field after the shift), [30:16] base-1, [63:56] bits */
	for (uint32_t i = 0; i < 1u << DB; i++) { uint64_t n = t->nd[i], s = t->sd[i]; t->D[i] = !n || n > DB || s > 29 ? 0xFFFFull << 16 : (16 - n) | (16 + (uint64_t)T_dext[s]) << 8 | (uint64_t)(T_dbase[s] - 1) << 16 | (n + T_dext[s]) << 56; }
	double e = 0, pm = 0, ed = 0; for (int s = 0; s < 286; s++) if (ll[s]) { double p = 1.0 / (1 << ll[s]); e += p * (ll[s] + (s > 256 ? T_lext[s - 257] : 0)); if (s > 256) pm += p; } for (int s = 0; s < 30; s++) if (dl[s]) ed += (dl[s] + T_dext[s]) / (double)(1 << dl[s]); t->ebits = e + pm * ed; t->estep = es / (1 << LB) + pm * ed;
}
static inline uint64_t rd(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }
/* a rare litlen code leaves a record with 0 bits (the lane stands still); a rare offset code leaves offset-1 = 0xFFFF */
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7), e = L[b & ((1u << LB) - 1)], c = b >> (e >> 56), d = D[c & ((1u << DB) - 1)] & (uint64_t)((int64_t)(e << 8) >> 63); \
	uint64_t x = LOWB(c << (d & 63), d >> 8 & 255), r = e + ((d | x) & ~0xFFFFull); R[k * KMAX + i] = r; p##k += r >> 56; } while (0)
#if N == 4
#define ALL(M) M(0); M(1); M(2); M(3)
#elif N == 5
#define ALL(M) M(0); M(1); M(2); M(3); M(4)
#elif N == 6
#define ALL(M) M(0); M(1); M(2); M(3); M(4); M(5)
#elif N == 7
#define ALL(M) M(0); M(1); M(2); M(3); M(4); M(5); M(6)
#else
#define ALL(M) M(0); M(1); M(2); M(3); M(4); M(5); M(6); M(7)
#endif
#define DP(k) uint64_t p##k = P[k]
#define SP(k) P[k] = p##k
#define RAREREC(r) (!((r) >> 56) | (uint16_t)((r) >> 16) == 0xFFFF)
/* run all lanes for steps k0..k0+n-1 */
static NOINL void run(const dtab *t, const uint8_t *in, uint64_t *P, rec *R, int k0, int n) { const uint64_t *L = t->L, *D = t->D; ALL(DP); for (long i = k0; i < k0 + n; i++) { ALL(STEP); } ALL(SP); }
/* lane k: find the first step in [a, a+n) that needs the full tables, patch it, and rerun the lane's rest alone */
static int one(const dtab *t, uint64_t w, rec *r) {	/* returns 0 for end of block, <0 for an error */
	int a = t->nl[w & 32767], y = t->sl[w & 32767]; if (!a) return -1; if (y == 256) return 0; if (y < 256) { *r = (uint64_t)y | (uint64_t)DUMMY << 16 | 1ull << 32 | 1ull << 48 | (uint64_t)a << 56; return 1; }
	a += T_lext[y - 257]; w >>= a; int x = t->nd[w & 32767], z = t->sd[w & 32767]; if (!x || z > 29) return -1; *r = 0x8000ull << 32 | 1ull << 55 | (uint64_t)(a + x + T_dext[z]) << 56; return 1;
}
static uint8_t rep[33][32] __attribute__((aligned(64)));
static NOINL uint8_t *special(const dtab *t, const uint8_t *in, rec r, uint8_t *o, uint64_t p) {
	unsigned len, d;
	if (r >> 47 & 1) { uint64_t w = rd(in + (p >> 3)) >> (p & 7); for (;;) { int a = t->nl[w & 32767], y = t->sl[w & 32767]; w >>= a; if (y < 256) { *o++ = (uint8_t)y; continue; } y -= 257; len = T_lbase[y] + ((unsigned)w & ((1u << T_lext[y]) - 1)); w >>= T_lext[y]; break; } int a = t->nd[w & 32767], y = t->sd[w & 32767]; w >>= a; d = T_dbase[y] + ((unsigned)w & ((1u << T_dext[y]) - 1)); }
	else { unsigned nl = r >> 48 & 127; o[0] = (uint8_t)r; o[1] = (uint8_t)(r >> 8); o += nl; len = (unsigned)(r >> 32 & 0xFFFF) - nl; d = (unsigned)(r >> 16 & 0xFFFF) + 1; }
	uint8_t *e = o + len; const uint8_t *f = o - d; if (d >= 32) { do { CP32(o, f); o += 32; f += 32; } while (o < e); return e; }
#if defined(__x86_64__)
	__m256i v; if (d <= 16) v = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_loadu_si128((const void *)f)), L32(rep[d])); else { uint8_t b[64]; memcpy(b, f, d); memcpy(b + d, f, 32); v = L32(b); } size_t sp = 32 - 32 % d; do { S32(o, v); o += sp; } while (o < e);
#else
	uint8x16x2_t v; v.val[0] = vqtbl2q_u8(vld1q_u8_x2(f), vld1q_u8(rep[d])); v.val[1] = vqtbl2q_u8(vld1q_u8_x2(f), vld1q_u8(rep[d] + 16)); size_t sp = 32 - 32 % d; do { vst1q_u8_x2(o, v); o += sp; } while (o < e);
#endif
	return e;
}
static NOINL uint8_t *replay(const dtab *t, const uint8_t *in, const rec *base, long a, long b, uint8_t *o, uint64_t p) {
	/* the bit position is only needed for special records, so it is summed up on demand from the last special one */
	const rec *r = base + a, *e = base + b, *from = r;
	while (r < e) {
		rec x = *r; uint16_t w = (uint16_t)x; unsigned adv = (uint16_t)(x >> 32), off1 = (uint16_t)(x >> 16); memcpy(o, &w, 2); uint8_t *q = o + (x >> 48 & 127);
		if (UNL(off1 < adv)) { if (adv & 0x8000) { for (; from < r; from++) p += *from >> 56; } o = special(t, in, x, o, p); r++; st.special++; continue; }
		CP32(q, q - 1 - off1); o += adv; r++;
	}
	return o;
}
/* first place where lane A's track (records from step ka, position pa) meets lane B's first kb steps */
static int meet(const rec *A, long ka, long na, uint64_t pa, uint64_t s, const rec *B, int kb, long *u, long *w) {
	uint64_t bm[24] = { 0 }; uint16_t at[1536]; unsigned p = 0; for (int i = 0; i < kb && p < 1536; i++) { bm[p >> 6] |= 1ull << (p & 63); at[p] = (uint16_t)i; p += B[i] >> 56; }
	for (long i = ka; i < na; pa += A[i++] >> 56) { if (pa < s) continue; if (pa - s >= 1536) return 0; if (bm[(pa - s) >> 6] >> ((pa - s) & 63) & 1) { *u = i; *w = at[pa - s]; return 1; } } return 0;
}
static uint8_t *block(const dtab *t, const uint8_t *in, uint64_t p, uint64_t limit, uint8_t *o, double pred, uint64_t *endp) {
	static rec R[N * KMAX] __attribute__((aligned(4096))); static uint64_t snap[KMAX / 64 + 1][N]; uint64_t end = p + (uint64_t)pred;
	for (;;) {
		uint64_t P[N], s[N + 1]; int dead[N] = { 0 }, okl[N] = { 0 }; double S = p < end ? (double)(end - p) / N : 0; if (S < 100 * t->estep) S = 100 * t->estep; if (S > (KMAX - 700) * t->estep) S = (KMAX - 700) * t->estep; st.rounds++;
		for (int i = 0; i < N; i++) { s[i] = P[i] = p + (uint64_t)(i * S); if (P[i] > limit) { P[i] = limit; dead[i] = 3; } } s[N] = ~0ull; int k = 0, n = (int)(S / t->estep * 0.9) & ~63, done = 0; if (n < 64) n = 64;
		do {
			memcpy(snap[k >> 6], P, sizeof P); double x = ns_now(); run(t, in, P, R, k, 64); tl += ns_now() - x;
			for (int l = 0; l < N; l++) {	/* lanes with a rare code in this chunk: repair and redo alone from there */
				rec *q = R + l * KMAX; long i = k; uint64_t pos = snap[k >> 6][l];
				if (dead[l]) { P[l] = pos; for (; i < k + 64; i++) q[i] = (uint64_t)DUMMY << 16; continue; }
				/* cheap test: the lane stood still at the end, or a match without offset bits (found through the d == 0 case) */
				int bad = 0; for (long j = k; j < k + 64; j++) bad |= RAREREC(q[j]); if (!bad) continue;
				for (; i < k + 64; i++) { if (RAREREC(q[i])) { st.stuck++; int g = one(t, rd(in + (pos >> 3)) >> (pos & 7), &q[i]); if (g <= 0) { dead[l] = g ? 2 : 1; for (; i < k + 64; i++) q[i] = (uint64_t)DUMMY << 16; break; } pos += q[i] >> 56; long j = i + 1; uint64_t p0 = pos; const uint64_t *L = t->L, *D = t->D; { rec *R = q; for (long m = j; m < k + 64; m++) { long i = m; STEP(0); } } } else pos += q[i] >> 56; } P[l] = pos;
			}
			k += 64; if (k < n) continue; done = 1; for (int l = 0; l < N - 1; l++) if (!dead[l] && P[l] < s[l + 1] + 220) done = 0; int alive = 0; for (int l = 0; l < N; l++) if (dead[l] == 1) { int all = 1; for (int m = 0; m < l; m++) if (!dead[m] && P[m] < s[m + 1] + 220) all = 0; if (all) done = 1; }
		} while (!done && k + 64 <= KMAX);
		long a = 0; int fin = 0;
		for (int l = 0; l < N; l++) {
			long u = k, w = -1; if (l < N - 1 && dead[l + 1] != 3) { int c = k >> 6; while (c > 0 && (c >= (k >> 6) || snap[c][l] >= s[l + 1])) c--; if (!meet(R + l * KMAX, (long)c << 6, k, snap[c][l], s[l + 1], R + (l + 1) * KMAX, 64, &u, &w)) { u = k; w = -1; } }
			double x = ns_now(); uint64_t pp = s[l]; for (long i = 0; i < a; i++) pp += R[l * KMAX + i] >> 56; o = replay(t, in, R + l * KMAX, a, u, o, pp); tr += ns_now() - x; st.useful += (double)(u - a); if (w < 0) { p = P[l]; fin = dead[l]; if (!fin && l < N - 1) st.broken++; break; } a = w;
		}
		st.steps += (double)k * N; if (fin == 1) { *endp = p; return o; } if (fin) return 0;
	}
}
int main(int c, char **v) {
	for (int d = 1; d <= 32; d++) for (int i = 0; i < 32; i++) rep[d][i] = (uint8_t)(i % d);
	double ghz = core_ghz(), TB = 0, TT = 0, pt = atof(v[2]); int level = atoi(v[1]); printf("%d lanes; %.2f GHz\n%-9s  GB/s cyc/byte cyc/useful step | useful%% rounds/block broken stuck/100 special/100 | lanes cyc/step, replay cyc/record, rest%%\n", N, ghz, "file");
	for (int f = 3; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 65536, 1), *out = calloc(n + 131072, 1); toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		size_t sz = (sizeof(dtab) + 63) & ~63ul; char *tb = aligned_alloc(64, T.nb * sz); for (size_t b = 0; b < T.nb; b++) if (T.b[b].type) dt_build((dtab *)(tb + b * sz), T.b[b].ll, T.b[b].dl);
		uint8_t *o0 = out + 65536, *o; double best = 1e30, bl = 0, br = 0;
		for (int r = 0; r < 15; r++) { memset(o0, 0, n); memset(&st, 0, sizeof st); tl = tr = 0; double t0 = ns_now(); o = o0;
			for (size_t b = 0; b < T.nb; b++) { uint64_t e = 0; const dtab *t = (dtab *)(tb + b * sz); if (!T.b[b].type) { memcpy(o, d + (o - o0), T.b[b].ntok); fprintf(stderr, "stored\n"); return 1; } o = block(t, z, T.b[b].data_bit, zn * 8, o, pt * t->ebits, &e); if (!o) { printf("%s: decode error in block %zu\n", v[f], b); return 1; } }
			t0 = ns_now() - t0; if (t0 < best) { best = t0; bl = tl; br = tr; } if ((size_t)(o - o0) != n || memcmp(o0, d, n)) { size_t i = 0; while (i < n && o0[i] == d[i]) i++; printf("%s: WRONG at %zu of %zu\n", v[f], i, n); return 1; } }
		printf("%-9.9s %5.2f %7.3f %9.2f       | %6.1f %8.1f %8.0f %8.2f %9.2f      | %8.2f %10.2f %10.1f\n", strrchr(v[f], '/') + 1, n / best, best * ghz / n, best * ghz / st.useful, 100 * st.useful / st.steps, st.rounds / T.nb, st.broken, 100 * st.stuck / st.steps, 100 * st.special / st.useful, bl * ghz / st.steps, br * ghz / st.useful, 100 * (best - bl - br) / best); TB += n; TT += best; free(d); free(z); free(out); free(tb); free(T.t); free(T.b);
	}
	printf("ALL       %5.2f\n", TB / TT); return 0;
}
