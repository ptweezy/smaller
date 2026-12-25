/* Which loop for the lanes is fastest, and with how many lanes? Runs them over the blocks of zlib streams, without any
 * driver, and with codes that the tables can't resolve replaced by ones that they can.	lane LEVEL FILES...	(see lab/lane.sh) */
#define inflate zmash_inflate
#include "../src/inflate.c"
#undef inflate
#include "cyc.h"
#include "prof.h"
#include <zlib.h>
#include <stdio.h>
#define ST LANE_STRIDE
#define RS (12 * ST)
/* The new layout: [5:0] bits, [7:6] literals, [8] no offset, [12:9] bits again, [31:16] literals. t2[row][next 8 bits] = bits of the whole step */
struct nt { u32 lit[4096]; u8 t2[32 * 256]; } ALIGNED(4096);
static struct nt *N; static struct tables *O; static u32 *rec;
#define FRAME(BEFORE, BODY, END) "lea -128(%%rsp), %%rsp\n push %%rbp\n push 24(%[a])\n push 16(%[a])\n mov 0(%[a]), %%rsi\n mov 8(%[a]), %%rdx\n mov 24(%[a]), %%rax\n" BEFORE ".p2align 6\n 1:\n" BODY "cmp (%%rsp), %%rdx\n jb 1b\n pop %%rax\n pop %%rax\n" END "pop %%rbp\n lea 128(%%rsp), %%rsp\n"
#define R8(S) S("r8", "0") S("r9", "1") S("r10", "2") S("r11", "3") S("r12", "4") S("r13", "5") S("r14", "6") S("r15", "7")
#define R9(S) R8(S) S("rbp", "8")
#define R10(S) R9(S) S("rdi", "9")
#define R11(S) R10(S) S("rbx", "10")
#define LOADP(P, K) "mov 8*" K "(%%rax), %%" P "\n"
#define SAVEP(P, K) "mov %%" P ", 8*" K "(%%rax)\n"
#define CLOB "rbx", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "memory", "cc"
#define NEW(NAME, L, STEP, ...) static NOINLINE void NAME(const struct nt *t, u32 *r, long n, u64 *pos) { const void *args[4] = { t, r, r + n, pos }; \
	__asm__ volatile(FRAME(L(LOADP), L(STEP) "add $4, %%rdx\n", L(SAVEP)) : : [a] "a"(args), [stride] "i"(ST * 4), [rest] "i"(RS * 4), [bits] "i"(4096 * 4) : CLOB); }
/* only rax and rcx are temporary */
#define T(P, K) "mov %%" P ", %%rax\n mov %%" P ", %%rcx\n shr $3, %%rax\n and $7, %%ecx\n shrx %%rcx, (%%rax), %%rax\n mov %%eax, %%ecx\n and $4095, %%ecx\n mov (%%rsi,%%rcx,4), %%ecx\n shrx %%rcx, %%rax, %%rax\n" \
	"mov %%ecx, " K "*%c[stride](%%rdx)\n mov %%eax, " K "*%c[stride]+%c[rest](%%rdx)\n and $0x1f00, %%ecx\n mov %%al, %%cl\n movzbl %c[bits](%%rsi,%%rcx), %%ecx\n add %%rcx, %%" P "\n"
NEW(new8, R8, T)
NEW(new9, R9, T)
NEW(new10, R10, T)
NEW(new11, R11, T)
/* the records of a step side by side, or as one 8-byte store, or none at all */
#define T0(P) "mov %%" P ", %%rax\n mov %%" P ", %%rcx\n shr $3, %%rax\n and $7, %%ecx\n shrx %%rcx, (%%rax), %%rax\n mov %%eax, %%ecx\n and $4095, %%ecx\n mov (%%rsi,%%rcx,4), %%ecx\n shrx %%rcx, %%rax, %%rax\n"
#define T9(P) "and $0x1f00, %%ecx\n mov %%al, %%cl\n movzbl %c[bits](%%rsi,%%rcx), %%ecx\n add %%rcx, %%" P "\n"
#define TI(P, K) T0(P) "mov %%ecx, 8*" K "(%%rdx)\n mov %%eax, 8*" K "+4(%%rdx)\n" T9(P)
#define TN(P, K) T0(P) T9(P)
#define NEWX(NAME, L, STEP, INC) static NOINLINE void NAME(const struct nt *t, u32 *r, long n, u64 *pos) { const void *args[4] = { t, r, r + n * INC, pos }; \
	__asm__ volatile(FRAME(L(LOADP), L(STEP) "add $4*" #INC ", %%rdx\n", L(SAVEP)) : : [a] "a"(args), [stride] "i"(ST * 4), [rest] "i"(RS * 4), [bits] "i"(4096 * 4) : CLOB); }
NEWX(inter10, R10, TI, 20)
NEWX(inter11, R11, TI, 22)
NEWX(none11, R11, TN, 1)
/* one lane alone, to see how long a step takes */
#define R1(S) S("r8", "0")
NEW(new1, R1, T)

int main(int c, char **v) {
	enum { V = 8 }; static const struct { const char *name; int lanes; void (*f)(const struct nt *, u32 *, long, u64 *); } l[V] = { { "1", 1, new1 }, { "8", 8, new8 }, { "9", 9, new9 }, { "10", 10, new10 }, { "11", 11, new11 }, { "10 i", 10, inter10 }, { "11 i", 11, inter11 }, { "11 -", 11, none11 } };
	double ghz = core_ghz(), all[V] = { 0 }; long alls[V] = { 0 }; u64 t0 = PROF_TICK(); double n0 = ns_now(); while (ns_now() - n0 < 2e7); double f = ghz * (ns_now() - n0) / (PROF_TICK() - t0); zmash_detect_cpu();
	O = aligned_alloc(4096, 1 << 17); N = aligned_alloc(4096, sizeof *N); rec = aligned_alloc(4096, 1 << 20); static u32 pre[128];
	printf("%-9s cycles per step with", "file"); for (int i = 0; i < V; i++) printf(" %5s", l[i].name); printf(" lanes\n");
	for (int k = 2; k < c; k++) {
		FILE *fp = fopen(v[k], "rb"); fseek(fp, 0, SEEK_END); size_t n = ftell(fp); rewind(fp); u8 *in = malloc(n + 64), *z = calloc(n + n / 8 + 4096, 1); fread(in, 1, n, fp); fclose(fp);
		z_stream zs = { 0 }; deflateInit2(&zs, atoi(v[1]), 8, -15, 8, 0); zs.next_in = in; zs.avail_in = n; zs.next_out = z; zs.avail_out = n + n / 8 + 4000; deflate(&zs, Z_FINISH);
		double D[V] = { 0 }; long steps[V] = { 0 }; u64 pos = 0; int final = 0;
		while (!final) { u32 b = load64(z + (pos >> 3)) >> (pos & 7); final = b & 1; int ty = b >> 1 & 3; pos += 3; unsigned nl = 288, no = 32;
			if (!ty) { size_t at = (pos + 7) >> 3; pos = (at + 4 + load16(z + at)) * 8; continue; }
			if (ty == 2) zmash_read_lengths(O->lens, pre, z, &pos, &nl, &no); else zmash_static_lengths(O); zmash_build_tables(O, nl, no, 12);
			u64 begin = pos; long sy = 0;
			for (;; sy++) { u64 w = load64(z + (pos >> 3)) >> (pos & 7); u32 e = O->litlen[w & 4095];
				if (e & ENTRY_LONG && e & ENTRY_NO_OFFSET) { u32 r = zmash_decode_long(&O->lc, w); e = zmash_litlen_entry(r >> 4, r & 15, w, 32); }
				pos += e >> 26; if (e & ENTRY_NO_OFFSET) { if ((e & 0xc0) == 0xc0) break; continue; }
				w >>= e & 63; u64 o = O->offset_info[(u8)w]; if (!o) { u32 r = zmash_decode_long(&O->oc, w); o = zmash_offset_info(r >> 4, r & 15); } pos += o & 63; }
			if (pos - begin < 20000) continue;
			/* no long codes */
			for (int i = 0; i < 4096; i++) { u32 e = O->litlen[i]; if (e & ENTRY_LONG || (e & 0x1c0) == 0x1c0) e = 63 | 1 << 6 | ENTRY_NO_OFFSET | ENTRY_TOTAL(12);
				u32 tot = e >> 26; N->lit[i] = tot | (e & 0x1c0) | tot << 9 | (e >> 10 & 0xffff) << 16; }
			for (int tot = 0; tot < 16; tot++) for (int i = 0; i < 256; i++) N->t2[(2 * tot) * 256 + i] = tot + (O->offset_bits[i] & 0x80 ? 8 : O->offset_bits[i]), N->t2[(2 * tot + 1) * 256 + i] = tot;
			for (int i = 0; i < V; i++) {
				const int L = l[i].lanes; long ns = MIN(sy / 12, 2000) * 8 / MAX(L, 8); u64 len = pos - begin, p[12]; double best = 1e18;
				for (int r = 0; r < 20; r++) { for (int j = 0; j < L; j++) p[j] = (u64)(uintptr_t)z * 8 + begin + len * j / L; u64 t = PROF_TICK(); l[i].f(N, rec, ns, p); t = PROF_TICK() - t; best = MIN(best, (double)t); }
				D[i] += best * f; steps[i] += L * ns;
			}
		}
		printf("%-9.9s                     ", strrchr(v[k], '/') + 1); for (int i = 0; i < V; i++) printf(" %5.2f", D[i] / steps[i]), all[i] += D[i], alls[i] += steps[i]; printf("\n"); free(in); free(z);
	}
	printf("%-9s                     ", "ALL"); for (int i = 0; i < V; i++) printf(" %5.2f", all[i] / alls[i]); printf("\n");
}
