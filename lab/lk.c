/* How cheap can a decoder lane be? Lanes run from true token starts, so this times the lane step alone.
 *   lk LEVEL FILES...      build with -DN=lanes -DLB=table bits [-DV=variant]
 * L entry: [5:0] shift to the offset code (63 = no offset), [7:6] literals, [8] no offset, [9] long code,
 *          [25:10] literals, or literal and length - 3, [31:26] bits used
 * D entry: [31:26] bits used, all ones for a long code (the sum then overflows); index [7:0] code, [9:8] from L
 * Record:  L entry | input bits from the offset code on << 32 */
#include "tokens.h"
#include "cyc.h"
#include "zlib.h"
#ifndef N
#define N 7
#endif
#ifndef LB
#define LB 12
#endif
#ifndef V
#define V 0
#endif
#define NOOFF 0x100u
#define LONG 0x200u
typedef struct { uint32_t L[1 << LB] __attribute__((aligned(64))), D[1024]; uint64_t W[1024]; uint8_t B[1024]; uint16_t sl[1 << 15], sd[1 << 15]; uint8_t nl[1 << 15], nd[1 << 15]; } dtab;
static uint32_t lone(int s, int n, uint32_t rest, int avail) {
	if (s < 256) return 63u | 1u << 6 | NOOFF | (uint32_t)s << 10 | (uint32_t)n << 26;
	if (s == 256) return 63u | NOOFF | (uint32_t)n << 26;
	unsigned x = T_lext[s - 257], len = T_lbase[s - 257] - 3u, f = 0;
	if ((int)x <= avail - n) len += (rest >> n) & ((1u << x) - 1); else f = 3u << 6;
	return ((unsigned)n + x) * 0x04000001u | f | len << 18;
}
static void dt_build(dtab *t, const uint8_t *ll, const uint8_t *dl) {
	T_dec *d = malloc(sizeof *d); T_build(d, ll, 286); memcpy(t->sl, d->sym, sizeof t->sl); memcpy(t->nl, d->len, sizeof t->nl); T_build(d, dl, 30); memcpy(t->sd, d->sym, sizeof t->sd); memcpy(t->nd, d->len, sizeof t->nd); free(d);
	for (uint32_t i = 0; i < 1u << LB; i++) {
		int n = t->nl[i], s = t->sl[i]; if (!n || n > LB) { t->L[i] = 62u | NOOFF | LONG | 1u << 26; continue; }
		uint32_t e = lone(s, n, i, LB);
		if (s < 256) { uint32_t j = i >> n; int n2 = t->nl[j], s2 = t->sl[j];
			if (n2 && n + n2 <= LB && s2 != 256) {
				if (s2 < 256) e = 63u | 2u << 6 | NOOFF | (uint32_t)s << 10 | (uint32_t)s2 << 18 | (uint32_t)(n + n2) << 26;
				else { uint32_t m = lone(s2, n2, j, LB - n); if ((m >> 6 & 3) == 0) e = (m + (uint32_t)n * 0x04000001u) | 1u << 6 | (uint32_t)s << 10; } } }
		t->L[i] = e;
	}
	for (uint32_t i = 0; i < 256; i++) { int n = t->nd[i], s = t->sd[i]; t->D[i] = !n || n > 8 ? 0xFC000000u : (uint32_t)(n + T_dext[s]) << 26; }
	for (int i = 256; i < 512; i++) t->D[i] = 0;
	for (int i = 512; i < 1024; i++) t->D[i] = 0xFC000000u;
	/* W: like D, and [35:32] code length, [39:36] extra bits, [40] long, [63:48] base. B: just the bits, 128 = long */
	for (int i = 0; i < 1024; i++) { int n = i < 256 ? t->nd[i] : 0, s = i < 256 ? t->sd[i] : 0, bad = i >= 512 || (i < 256 && (!n || n > 8)); t->W[i] = bad ? 1ull << 40 : i >= 256 ? 1024ull << 48 : (uint64_t)(n + T_dext[s]) << 26 | (uint64_t)n << 32 | (uint64_t)T_dext[s] << 36 | (uint64_t)T_dbase[s] << 48; t->B[i] = bad ? 128 : t->D[i] >> 26; }
}
#if defined(__x86_64__)
#define MERGE(t, c) __asm__("movb %b1, %b0" : "+q"(t) : "q"(c))
#else
#define MERGE(t, c) (t) = ((t) & ~255u) | (uint8_t)(c)
#endif
static inline uint64_t rd(const uint8_t *p) { uint64_t v; memcpy(&v, p, 8); return v; }
static uint64_t nfix;
/* a long code: decode with the full tables */
static uint64_t fix(const dtab *t, const uint8_t *in, uint64_t p, uint64_t *r) {
	uint64_t b = rd(in + (p >> 3)) >> (p & 7); int n = t->nl[b & 32767], s = t->sl[b & 32767]; if (!n) return p + 1; nfix++;
	if (s <= 256) { *r = lone(s, n, 0, 99); return p + (unsigned)n; }
	uint32_t e = lone(s, n, (uint32_t)b, 99); uint64_t c = b >> (e & 63); *r = e | c << 32; int m = t->nd[c & 32767], x = t->sd[c & 32767]; return p + (e >> 26) + (unsigned)(m ? m + T_dext[x] : 1);
}
#define KM 8192
static uint64_t R[16][KM + 64] __attribute__((aligned(4096)));
static uint32_t C[16][KM + 64] __attribute__((aligned(4096)));
#if V == 2 || V == 4
#if V == 2
#define IX(t, e, c) t = (e & 0x300) | (uint8_t)c
#else
#define IX(t, e, c) t = e & 0x300; MERGE(t, c)
#endif
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7), x; uint32_t e = L[b & ((1u << LB) - 1)], t_; uint64_t c = b >> (e & 63); IX(t_, e, c); \
	x = t->W[t_] + e; any |= x; r[k * (KM + 64)] = x; q[k * (KM + 64)] = (uint32_t)c; p##k += (uint32_t)x >> 26; } while (0)
#elif V == 3 || V == 5
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7); uint32_t e = L[b & ((1u << LB) - 1)], t_; uint64_t c = b >> (e & 63); t_ = e & 0x300; MERGE(t_, c); \
	uint64_t d = t->B[t_]; any |= d; p##k += e >> 26; p##k += d; ((uint32_t *)r)[k * (KM + 64) * 2] = e; ((uint32_t *)r)[k * (KM + 64) * 2 + 1] = (uint32_t)c; } while (0)
#elif V == 0
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7); uint32_t e = L[b & ((1u << LB) - 1)], x; uint64_t c = b >> (e & 63); \
	any += __builtin_add_overflow(e, D[(e & 0x300) | (uint8_t)c], &x); r[k * (KM + 64)] = c << 32 | e; p##k += x >> 26; } while (0)
#else
#define STEP(k) do { uint64_t b = rd(in + (p##k >> 3)) >> (p##k & 7); uint32_t e = L[b & ((1u << LB) - 1)]; uint64_t c = b >> (e & 63); \
	uint32_t d = D[(e & 0x300) | (uint8_t)c]; any |= d; ((uint32_t *)r)[k * (KM + 64) * 2] = e; ((uint32_t *)r)[k * (KM + 64) * 2 + 1] = (uint32_t)c; p##k += (e + d) >> 26; } while (0)
#endif
#if V == 5
/* rdi in, rsi table (L, then the byte table at BO), rdx record, then 7 or 8 lanes; rax rcx r_ = temporaries */
#define BO "28672"	/* offsetof(dtab, B) when LB is 12, checked below */
#define LS "66048"
#define AS(P, K) \
	"mov %%" P "d, %%eax\n mov %%" P "d, %%ecx\n shr $3, %%eax\n and $7, %%ecx\n shrx %%rcx, (%%rdi,%%rax), %%rax\n" \
	"mov %%eax, %%ecx\n and $4095, %%ecx\n mov (%%rsi,%%rcx,4), %%ebx\n shrx %%rbx, %%rax, %%rax\n" \
	"mov %%ebx, " K "*" LS "(%%rdx)\n mov %%eax, " K "*" LS "+4(%%rdx)\n mov %%ebx, %%ecx\n and $768, %%ecx\n mov %%al, %%cl\n" \
	"shr $26, %%ebx\n add %%ebx, %%" P "d\n movzbl " BO "(%%rsi,%%rcx), %%ecx\n add %%ecx, %%" P "d\n or %%ecx, %%ebp\n"
struct st { const uint8_t *in; const dtab *t; uint64_t *r, *e; uint64_t p[8]; };
static __attribute__((noinline)) uint64_t *run5(struct st *s) {
	_Static_assert(__builtin_offsetof(dtab, B) == 28672 || LB != 12, "BO");
	uint64_t *r;
	__asm__ volatile("lea -128(%%rsp), %%rsp\n push %%rbp\n push %[s]\n push 24(%[s])\n"
		"mov 8(%[s]), %%rsi\n mov 16(%[s]), %%rdx\n mov (%[s]), %%rdi\n"
		"mov 40(%[s]), %%r9\n mov 48(%[s]), %%r10\n mov 56(%[s]), %%r11\n mov 64(%[s]), %%r12\n mov 72(%[s]), %%r13\n mov 80(%[s]), %%r14\n mov 88(%[s]), %%r15\n mov 32(%[s]), %%r8\n"
		"xor %%ebp, %%ebp\n .p2align 6\n1:\n"
		AS("r8", "0") AS("r9", "1") AS("r10", "2") AS("r11", "3") AS("r12", "4") AS("r13", "5") AS("r14", "6")
#if N == 8
		AS("r15", "7")
#endif
		"add $8, %%rdx\n test %%bpl, %%bpl\n js 2f\n cmp (%%rsp), %%rdx\n jb 1b\n2:\n pop %%rcx\n pop %%rcx\n"
		"mov %%r8, 32(%%rcx)\n mov %%r9, 40(%%rcx)\n mov %%r10, 48(%%rcx)\n mov %%r11, 56(%%rcx)\n mov %%r12, 64(%%rcx)\n mov %%r13, 72(%%rcx)\n mov %%r14, 80(%%rcx)\n mov %%r15, 88(%%rcx)\n"
		"pop %%rbp\n lea 128(%%rsp), %%rsp\n" : "=d"(r) : [s] "a"(s) : "rcx", "rbx", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "memory", "cc");
	return r;
}
#endif
#define A4(M) M(0); M(1); M(2); M(3)
#if N == 4
#define ALL(M) A4(M)
#elif N == 5
#define ALL(M) A4(M); M(4)
#elif N == 6
#define ALL(M) A4(M); M(4); M(5)
#elif N == 7
#define ALL(M) A4(M); M(4); M(5); M(6)
#elif N == 8
#define ALL(M) A4(M); M(4); M(5); M(6); M(7)
#elif N == 9
#define ALL(M) A4(M); M(4); M(5); M(6); M(7); M(8)
#elif N == 10
#define ALL(M) A4(M); M(4); M(5); M(6); M(7); M(8); M(9)
#elif N == 12
#define ALL(M) A4(M); M(4); M(5); M(6); M(7); M(8); M(9); M(10); M(11)
#elif N == 14
#define ALL(M) A4(M); M(4); M(5); M(6); M(7); M(8); M(9); M(10); M(11); M(12); M(13)
#endif
#define DP(k) uint64_t p##k = P[k]
#define SP(k) P[k] = p##k
static __attribute__((noinline)) long run(const dtab *t, const uint8_t *in, uint64_t *P, long i, long n) {
#if V == 5
	struct st s = { in + (P[0] >> 3), t, &R[0][i], &R[0][n] }; uint64_t b0 = P[0] & ~7ull; for (int k = 0; k < N; k++) s.p[k] = P[k] - b0;
	uint64_t *r5 = run5(&s); for (int k = 0; k < N; k++) P[k] = s.p[k] + b0; return r5 - &R[0][0];
#else
	const uint32_t *L = t->L, *D = t->D; ALL(DP); uint64_t *r = &R[0][i], *e = &R[0][n]; uint64_t any = 0; uint32_t *q = &C[0][i];
#if V == 2 || V == 4
	do { ALL(STEP); r++; q++; } while (!(any >> 40 & 1) && r < e);
#elif V == 3
	do { ALL(STEP); r++; } while (!(any & 128) && r < e);
#elif V == 0
	do { ALL(STEP); r++; } while (!any && r < e);
#else
	do { ALL(STEP); r++; } while (!(any >> 31 & any >> 30 & any >> 29) && r < e);
#endif
	ALL(SP); return r - &R[0][0];
#endif
}
int main(int c, char **v) {
	double ghz = core_ghz(), TS = 0, TT = 0; int level = atoi(v[1]);
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 131072, 1); toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		size_t sz = (sizeof(dtab) + 63) & ~63ul; char *tb = aligned_alloc(64, T.nb * sz); for (size_t b = 0; b < T.nb; b++) dt_build((dtab *)(tb + b * sz), T.b[b].ll, T.b[b].dl);
		double best = 1e30, steps = 0, toksn = 0; nfix = 0; int rr;
		for (rr = 0; rr < 25; rr++) { double t0 = ns_now(); steps = 0;
			for (size_t b = 0; b < T.nb; b++) { const dtab *t = (dtab *)(tb + b * sz); uint64_t P[N]; long K = (long)(T.b[b].ntok / N / 1.7), i = 0; if (K > KM) K = KM; if (K < 16) continue;
				for (int k = 0; k < N; k++) P[k] = T.t[T.b[b].tok0 + T.b[b].ntok * (size_t)k / N].bitpos;
				while (i < K) { i = run(t, z, P, i, K);
					for (int k = 0; k < N; k++) { uint64_t r = R[k][i - 1];
#if V == 2 || V == 4
						if (r >> 40 & 1) P[k] = fix(t, z, P[k] - ((uint32_t)r >> 26), &R[k][i - 1]); continue;
#elif V == 3 || V == 5
						{ uint32_t e = (uint32_t)r; int d = t->B[(e & 0x300) | (uint8_t)(r >> 32)]; if (d & 128) P[k] = fix(t, z, P[k] - d - (e >> 26), &R[k][i - 1]); continue; }
#endif
						uint32_t e = (uint32_t)r, x; if (__builtin_add_overflow(e, t->D[(e & 0x300) | (uint8_t)(r >> 32)], &x)) P[k] = fix(t, z, P[k] - (x >> 26), &R[k][i - 1]); } }
				steps += (double)K * N; if (!rr) for (int k = 0; k < N; k++) { size_t a = T.b[b].tok0 + T.b[b].ntok * (size_t)k / N; while (T.t[a].bitpos < P[k]) a++, toksn++; if (T.t[a].bitpos != P[k]) { printf("%s: lane %d lost its way\n", v[f], k); return 1; } }
			}
			t0 = ns_now() - t0; if (t0 < best) best = t0; }
		printf("%-9.9s %6.2f cyc/step %6.2f cyc/token  %.2f tokens/step, long codes %.2f%% of steps\n", strrchr(v[f], '/') + 1, best * ghz / steps, best * ghz / toksn, toksn / steps, 100.0 * (double)nfix / rr / steps); TS += steps; TT += best;
	}
	printf("ALL       %6.2f cyc/step  N=%d LB=%d V=%d %.2f GHz\n", TT * ghz / TS, N, LB, V, ghz); return 0;
}
