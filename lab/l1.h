/* Experiment: level 1 in lanes, inside a copy of PR #501's deflate_compress.c. The input is cut into L1_N regions. Every lane has its own
 * region, hash table, histogram and output, and takes one step in turn: look up two positions, take the first match, write one or two
 * tokens. A step has no unpredictable branch, so the core works on several lanes at once. The outputs are joined with a bit shift.
 * Parts of this are adapted from libdeflate's lib/deflate_compress.c: see COPYING.libdeflate for its licence. */
#ifdef __x86_64__
#include <immintrin.h>
#else
#include <arm_neon.h>
#endif
#ifndef L1_N
#define L1_N 4
#endif
#ifndef L1_HB
#define L1_HB 13
#endif
#define L1_BLK 65535
static struct { _Alignas(64) u16 T[L1_N][1 << L1_HB]; _Alignas(64) u32 fl[L1_N][320], fo[L1_N][64]; u32 tok[L1_N][L1_BLK + 512]; u8 tmp[L1_N][3 << 20]; } l1;
#ifdef __x86_64__
#define SEL(c, a, b) ({ u64 r_ = (u64)(a); __asm__("test %1, %1\n\tcmovz %2, %0" : "+r"(r_) : "r"((u64)(c)), "r"((u64)(b)) : "cc"); r_; })
static forceinline u32 l1_eq(const u8 *a, const u8 *b) { u32 m = _mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)a), _mm256_loadu_si256((const void *)b))); return _tzcnt_u32(~m); } /* 0..32 equal bytes */
#define L1_V 32
#else
#define SEL(c, a, b) ({ u64 r_; __asm__("cmp %1, #0\n\tcsel %0, %2, %3, ne" : "=r"(r_) : "r"((u64)(c)), "r"((u64)(a)), "r"((u64)(b)) : "cc"); r_; })
static forceinline u32 l1_eq(const u8 *a, const u8 *b) { u64 m = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(vceqq_u8(vld1q_u8(a), vld1q_u8(b))), 4)), 0); return ~m ? __builtin_ctzll(~m) >> 2 : 16; }
#define L1_V 16
#endif
#define L1_H(x) ((u32)((u32)(x) * 0x1E35A7BDu) >> (32 - L1_HB))
static forceinline void l1_step(int k, const u8 *in, const u8 **P, u32 **O) {
	const u8 *p = P[k]; u16 *T = l1.T[k]; u32 *t = O[k], *fl = l1.fl[k], *fo = l1.fo[k]; const u64 v = get_unaligned_le64(p), pos = p - in; const u32 a = v, b = v >> 8, h0 = L1_H(a), h1 = L1_H(b);
	s64 n0 = (s64)((T[h0] - pos) | ~32767ull); T[h0] = pos; s64 n1 = (s64)((T[h1] - (pos + 1)) | ~32767ull); T[h1] = pos + 1;
	u64 m0 = get_unaligned_le32(p + n0) == a, m1 = get_unaligned_le32(p + 1 + n1) == b, any = m0 | m1, r = m0 ^ 1; s64 n = SEL(m0, n0, n1);
	const u8 *q = p + r; u32 L = l1_eq(q, q + n); if (unlikely(L == L1_V) && any) L = lz_extend(q, q + n, L1_V, 258); L = SEL(any, L, 0);
	u32 off = -n, nn = (256 - off) >> 29, sl = deflate_offset_slot[(off - 1) >> nn] + (nn << 1), mt = L + (off << TOK_X_SHIFT) + deflate_offset_slot_token[sl], l0 = (u8)v, l1_ = (u8)(v >> 8);
	u32 t0 = SEL(any, SEL(m0, mt, TOK_ONE(l0)), l0 | l1_ << TOK_B_SHIFT); put_unaligned_le32(t0, t); put_unaligned_le32(mt, t + 1); O[k] = t + 1 + (any & r); P[k] = p + SEL(any, r + L, 2);
	fl[SEL(m0, 319, l0)]++; fl[SEL(any, 319, l1_)]++; fl[SEL(any, DEFLATE_FIRST_LEN_SYM + deflate_length_slot[L], 318)]++; fo[SEL(any, sl, 63)]++;
}
static void l1_end_block(struct libdeflate_compressor *c, struct deflate_output_bitstream *os, int k, const u8 *bb, const u8 *be, u32 *t, bool final) {
	memcpy(c->freqs.litlen, l1.fl[k], sizeof c->freqs.litlen); memcpy(c->freqs.offset, l1.fo[k], sizeof c->freqs.offset); memset(l1.fl[k], 0, sizeof l1.fl[k]); memset(l1.fo[k], 0, sizeof l1.fo[k]);
	c->p.f.runs_head = FAST_RUNS_END; c->p.f.runs_link = NULL; c->tok_begin = (u8 *)l1.tok[k]; c->tok_end = (u8 *)t; c->freqs.litlen[DEFLATE_END_OF_BLOCK]++; c->no_dynamic = false; deflate_make_huffman_codes(&c->freqs, &c->codes); deflate_flush_block(c, os, bb, be - bb, NULL, final);
}
static void deflate_compress_l1(struct libdeflate_compressor *restrict c, const u8 *in, size_t n, struct deflate_output_bitstream *os) {
	if (n < L1_N * 131072 || n > 2 << 20) { deflate_compress_fastest(c, in, n, os); return; }
	const u8 *P[L1_N], *lim[L1_N], *bb[L1_N], *re[L1_N], *be[L1_N]; u32 *O[L1_N]; struct deflate_output_bitstream S[L1_N]; int live = L1_N, id[L1_N]; memset(l1.T, 0, sizeof l1.T);
	for (int k = 0; k < L1_N; k++) { bb[k] = P[k] = in + n / L1_N * k; re[k] = k == L1_N - 1 ? in + n : in + n / L1_N * (k + 1); be[k] = MIN(bb[k] + L1_BLK, re[k]); lim[k] = be[k] - 40; O[k] = l1.tok[k]; id[k] = k; S[k] = *os; S[k].bitbuf = S[k].bitcount = 0; S[k].next = l1.tmp[k]; S[k].end = l1.tmp[k] + sizeof l1.tmp[k]; }
	put_unaligned_le32(TOK_ONE(in[0]), O[0]++); l1.fl[0][in[0]]++; P[0]++;
	while (live) {
		if (live == L1_N) {
#pragma GCC unroll 8
			do for (int k = 0; k < L1_N; k++) l1_step(k, in, P, O); while (({ int ok = 1; for (int k = 0; k < L1_N; k++) ok &= P[k] < lim[k]; ok; }));
		} else { int k = id[0]; while (P[k] < lim[k]) l1_step(k, in, P, O); }
		for (int z = 0; z < live; z++) { int k = id[z]; if (P[k] < lim[k]) continue;
			/* a match may pass the end of a block, which then ends later; the last bytes before the end are literals */
			if (P[k] > be[k]) { if (P[k] > re[k]) { u32 cut = P[k] - re[k], tk = get_unaligned_le32(O[k] - 1), L = (tk & 1023) - TOK_LEN_BASE + 0; u32 len = L; const u8 *s = P[k] - len; l1.fl[k][DEFLATE_FIRST_LEN_SYM + deflate_length_slot[len]]--; l1.fo[k][(tk >> TOK_B_SHIFT) - TOK_OFF_BASE]--; O[k]--; P[k] = s; (void)cut; be[k] = re[k]; } else be[k] = P[k]; }
			while (P[k] < be[k]) { l1.fl[k][*P[k]]++; put_unaligned_le32(TOK_ONE(*P[k]++), O[k]++); }
			l1_end_block(c, &S[k], k, bb[k], be[k], O[k], be[k] == in + n); bb[k] = P[k]; O[k] = l1.tok[k];
			if (P[k] == re[k]) id[z--] = id[--live]; else { be[k] = MIN(bb[k] + L1_BLK, re[k]); if (re[k] - be[k] < 100) be[k] = re[k]; lim[k] = be[k] - 40; } }
	}
	for (int k = 0; k < L1_N; k++) { /* join */
		size_t bytes = S[k].next - l1.tmp[k]; const u8 *s = l1.tmp[k]; u32 sh = os->bitcount; if (os->end - os->next < bytes + 32) { os->overflow = true; return; } put_unaligned_le64(S[k].bitbuf, S[k].next); size_t bits = bytes * 8 + S[k].bitcount; u64 carry = os->bitbuf; u8 *o = os->next;
		for (size_t i = 0; i < bits; i += 64, s += 8, o += 8) { u64 w = get_unaligned_le64(s); if (bits - i < 64) w = (w & ((1ull << (bits - i)) - 1)); put_unaligned_le64(w << sh | carry, o); carry = sh ? w >> (64 - sh) : 0; } put_unaligned_le64(carry, o);
		bits += sh; os->next += bits >> 3; os->bitcount = bits & 7; os->bitbuf = *os->next & ((1 << (bits & 7)) - 1);
	}
}
