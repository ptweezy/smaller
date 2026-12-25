/* Experiment: level 1 as a pipeline of SIMD passes over compact lists, inside a copy of PR #501's deflate_compress.c (AVX-512 version).
 *  1 select   hash every position, keep those whose hash has its top bit set ("anchors": equal text has equal anchors)
 *  2 lookup   read and replace one table entry per anchor (the only scalar part of matching: 5 instructions)
 *  3 chain    check 4 bytes of 16 candidates at once. Neighbouring hits with the same offset are one match: keep its first and last hit
 *  4 extend   per match, compare 8 bytes before the first hit and 32 bytes after the last one
 *  5 resolve  starts and ends in SIMD; drop a match if the next one is better; cut off what earlier matches cover (prefix maximum)
 *  6 tokens   offset slots and tokens in SIMD, then per match one copy of its literals and one token
 * No step has an unpredictable branch.
 * Parts of this are adapted from libdeflate's lib/deflate_compress.c: see COPYING.libdeflate for its licence. */
#include <immintrin.h>
#ifndef PI_HB
#define PI_HB 13
#endif
#ifndef PI_W
#define PI_W 1 /* candidates per anchor: 1 or 4 */
#endif
#ifndef PI_CH
#define PI_CH 4096
#endif
#define PI_BLK 61440
#define PI_BIAS 4096 /* positions are counted from this far before the block, because a match may start or end past a border */
#ifndef PI_LONG
#define PI_LONG 1024
#endif
#define PI_K 0x9E3779B1u
typedef __m512i V; typedef __mmask16 M;
#define L512(p) _mm512_loadu_si512(p)
#define S512(p, v) _mm512_storeu_si512(p, v)
#define D(x) _mm512_set1_epi32(x)
static struct { _Alignas(64) u16 T[1 << PI_HB]; _Alignas(64) u64 T4[PI_W == 4 ? 1 << PI_HB : 1], C4[PI_CH + 64], G8[PI_CH + 64]; _Alignas(64) u32 A[PI_CH + 64], G[PI_CH + 64]; _Alignas(64) u16 C[PI_CH + 64]; _Alignas(64) u32 F[PI_CH + 64], E[PI_CH + 64]; _Alignas(64) u64 XB[PI_CH + 64]; _Alignas(64) u32 XF[PI_CH + 64], XL[PI_CH + 64], S[PI_CH + 64], N[PI_CH + 64], K1[PI_CH + 64], K2[PI_CH + 64], K3[PI_CH + 64], LM[PI_CH + 64], TK[PI_CH + 64]; u16 dr[PI_CH / 16 + 8]; _Alignas(64) u32 ca[1024], cb[512]; u32 tok[150000]; } pi;
#define NI static __attribute__((noinline))
#ifndef PI_DENS
#define PI_DENS 2 /* one position in this many becomes an anchor */
#endif
#define PI_SEL(h) (PI_DENS == 1 ? 0xFFFF : PI_DENS == 2 ? _mm512_movepi32_mask(h) : PI_DENS == 3 ? _mm512_cmpge_epu32_mask(h, D(0xAAAAAAAA)) : _mm512_mask_testn_epi32_mask(_mm512_movepi32_mask(h), h, D(PI_DENS == 4 ? 1 << 16 : 3 << 15)))
NI u32 pi_select(const u8 *q, u32 pos) {
	u32 n = 0; const V id = _mm512_setr_epi32(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15), ix = _mm512_add_epi32(_mm512_mullo_epi32(id, D(0x01010101)), D(0x03020100)); V ps = _mm512_add_epi32(D(pos & 0xFFFF), id);
	for (u32 i = 0; i < PI_CH; i += 16, ps = _mm512_add_epi32(ps, D(16))) {
		V x = _mm512_permutexvar_epi8(ix, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(q + i)))), h = _mm512_mullo_epi32(x, D(PI_K)); M m = PI_SEL(h) | _mm512_cmpeq_epi32_mask(x, _mm512_permutexvar_epi8(ix, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(q + i - 1)))));
		S512(pi.A + n, _mm512_maskz_compress_epi32(m, _mm512_ternarylogic_epi32(_mm512_srli_epi32(h, 15 - PI_HB), D(((1 << PI_HB) - 1) << 16), ps, 0xEA))); if (PI_W == 4) { const V i8 = _mm512_add_epi64(_mm512_set1_epi64(0x0706050403020100), _mm512_mullo_epi64(_mm512_setr_epi64(0,1,2,3,4,5,6,7), _mm512_set1_epi64(0x0101010101010101))); V y = _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(q + i))); u32 a = (u32)(m) & 255, b = (u32)(m) >> 8; S512(pi.G8 + n, _mm512_maskz_compress_epi64(a, _mm512_permutexvar_epi8(i8, y))); S512(pi.G8 + n + __builtin_popcount(a), _mm512_maskz_compress_epi64(b, _mm512_permutexvar_epi8(_mm512_add_epi8(i8, _mm512_set1_epi8(8)), y))); }
		else S512(pi.G + n, _mm512_maskz_compress_epi32(m, x)); n += __builtin_popcount(m);
	}
	return n;
}
NI void pi_lookup(u32 na, u32 safe) { u16 *T = pi.T; u32 *A = pi.A; u16 *C = pi.C;
	S512(A + na, D(safe)); _mm256_storeu_si256((void *)(C + na), _mm256_set1_epi16(safe - 1)); /* the last vector reads past the list */
#pragma GCC unroll 4
	for (u32 i = 0; i < na; i++) { u32 a = A[i], h = a >> 16; C[i] = T[h]; T[h] = a; } }
NI void pi_lookup4(u32 na, u32 safe) { u64 *T = pi.T4; u32 *A = pi.A; u64 *C = pi.C4; S512(A + na, D(safe)); S512(C + na, _mm512_set1_epi16(safe - 1)); S512(C + na + 8, _mm512_set1_epi16(safe - 1));
#pragma GCC unroll 4
	for (u32 i = 0; i < na; i++) { u32 a = A[i], h = a >> 16; u64 r = T[h]; C[i] = r; T[h] = r << 16 | (u16)a; } }
/* like pi_chain, but every anchor has 4 candidates: take the one with the most equal bytes among the first 8, the nearest if equal */
NI u32 pi_chain4(const u8 *b64, u32 na) {
	u32 nf = 0, ne = 0, ph = 0; V pp = D(0), po = D(0); const V w0 = _mm512_castsi256_si512(_mm256_setr_epi16(0,4,8,12,16,20,24,28,32,36,40,44,48,52,56,60));
	for (u32 i = 0; i <= na; i += 16) {
		V pos = _mm512_and_si512(L512(pi.A + i), D(0xFFFF)), ca = L512(pi.C4 + i), cb = L512(pi.C4 + i + 8), ga = L512(pi.G8 + i), gb = L512(pi.G8 + i + 8), best = D(3), o1 = D(0);
#pragma GCC unroll 4
		for (int w = 0; w < 4; w++) { V c = _mm512_cvtepu16_epi32(_mm512_castsi512_si256(_mm512_permutex2var_epi16(ca, _mm512_add_epi16(w0, _mm512_set1_epi16(w)), cb))), o = _mm512_and_si512(_mm512_sub_epi32(_mm512_sub_epi32(pos, c), D(1)), D(32767)), ix = _mm512_sub_epi32(_mm512_sub_epi32(pos, o), D(1));
			V x = _mm512_xor_si512(ga, _mm512_i32gather_epi64(_mm512_castsi512_si256(ix), b64, 1)), y = _mm512_xor_si512(gb, _mm512_i32gather_epi64(_mm512_extracti64x4_epi64(ix, 1), b64, 1)), one = _mm512_set1_epi64(1);
			x = _mm512_srli_epi64(_mm512_popcnt_epi64(_mm512_andnot_si512(x, _mm512_sub_epi64(x, one))), 3); y = _mm512_srli_epi64(_mm512_popcnt_epi64(_mm512_andnot_si512(y, _mm512_sub_epi64(y, one))), 3); V l = _mm512_inserti64x4(_mm512_castsi256_si512(_mm512_cvtepi64_epi32(x)), _mm512_cvtepi64_epi32(y), 1);
			M g = _mm512_cmpgt_epi32_mask(l, best); best = _mm512_mask_mov_epi32(best, g, l); o1 = _mm512_mask_mov_epi32(o1, g, o); }
		u32 hit = _mm512_cmpgt_epi32_mask(best, D(3)); if (na - i < 16) hit &= (1u << (na - i)) - 1;
		V qp = _mm512_alignr_epi32(pos, pp, 15), qo = _mm512_alignr_epi32(o1, po, 15); u32 prev = (hit << 1 | ph) & 0xFFFF, cont = hit & prev & _mm512_mask_cmple_epu32_mask(_mm512_cmpeq_epi32_mask(o1, qo), _mm512_sub_epi32(pos, qp), D(4));
		u32 first = hit & ~cont, last = prev & ~cont; S512(pi.F + nf, _mm512_maskz_compress_epi32(first, _mm512_or_si512(pos, _mm512_slli_epi32(o1, 16)))); S512(pi.E + ne, _mm512_maskz_compress_epi32(last, qp)); nf += __builtin_popcount(first); ne += __builtin_popcount(last); ph = hit >> 15; pp = pos; po = o1;
	}
	return nf;
}
NI u32 pi_chain(const u8 *b64, u32 na) {
	u32 nf = 0, ne = 0, ph = 0; V pp = D(0), po = D(0);
	for (u32 i = 0; i <= na; i += 16) {
		V pos = _mm512_and_si512(L512(pi.A + i), D(0xFFFF)), o1 = _mm512_and_si512(_mm512_sub_epi32(_mm512_sub_epi32(pos, _mm512_cvtepu16_epi32(_mm256_loadu_si256((const void *)(pi.C + i)))), D(1)), D(32767));
		V g = _mm512_i32gather_epi32(_mm512_sub_epi32(_mm512_sub_epi32(pos, o1), D(1)), b64, 1); u32 hit = _mm512_cmpeq_epi32_mask(g, L512(pi.G + i)); if (na - i < 16) hit &= (1u << (na - i)) - 1;
		V qp = _mm512_alignr_epi32(pos, pp, 15), qo = _mm512_alignr_epi32(o1, po, 15); u32 prev = (hit << 1 | ph) & 0xFFFF, cont = hit & prev & _mm512_mask_cmple_epu32_mask(_mm512_cmpeq_epi32_mask(o1, qo), _mm512_sub_epi32(pos, qp), D(4));
		u32 first = hit & ~cont, last = prev & ~cont; S512(pi.F + nf, _mm512_maskz_compress_epi32(first, _mm512_or_si512(pos, _mm512_slli_epi32(o1, 16)))); S512(pi.E + ne, _mm512_maskz_compress_epi32(last, qp)); nf += __builtin_popcount(first); ne += __builtin_popcount(last); ph = hit >> 15; pp = pos; po = o1;
	}
	if (ph) pi.E[ne++] = _mm512_cvtsi512_si32(_mm512_alignr_epi32(pp, pp, 15)); return nf;
}
NI void pi_extend(const u8 *b64, u32 nf, const u8 *in_end) {
	u32 reach = 0; /* end of the longest match so far, from b64 */
	for (u32 i = 0; i < nf; i++) { u32 f = pi.F[i]; const u8 *p = b64 + (u16)f; const size_t o = (f >> 16) + 1; pi.XB[i] = get_unaligned_le64(p - 8) ^ get_unaligned_le64(p - 8 - o); u32 ep = pi.E[i] + 4; const u8 *e = b64 + ep; u32 x = ~_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)e), _mm256_loadu_si256((const void *)(e - o))));
		pi.XL[i] = 0; pi.XF[i] = x;
		if (unlikely(x == 0) && ep + 32 > reach) { u32 L = 32, max = MIN((size_t)(in_end - e - 64), PI_LONG); for (; L < max; L += 32) { u32 y = ~_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)(e + L)), _mm256_loadu_si256((const void *)(e + L - o)))); if (y) { L += _tzcnt_u32(y); break; } } pi.XL[i] = L - 32; reach = ep + L; } }
}
#ifndef PI_D1
#define PI_D1 1
#endif
#ifndef PI_D2
#define PI_D2 1
#endif
#ifndef PI_MIN
#define PI_MIN 4
#endif
/* maximum of all earlier elements and cu */
static forceinline V pi_pmax(V e, V cu) { const V z = D(0); V m = _mm512_alignr_epi32(e, z, 15); m = _mm512_max_epu32(m, _mm512_alignr_epi32(m, z, 15)); m = _mm512_max_epu32(m, _mm512_alignr_epi32(m, z, 14)); m = _mm512_max_epu32(m, _mm512_alignr_epi32(m, z, 12)); m = _mm512_max_epu32(m, _mm512_alignr_epi32(m, z, 8)); return _mm512_max_epu32(m, cu); }
NI u32 pi_resolve(u32 adj, u32 nf, u32 *cur) {
	for (u32 i = 0; i < nf; i += 16) {
		V b = _mm512_inserti64x4(_mm512_castsi256_si512(_mm512_cvtepi64_epi32(_mm512_srli_epi64(_mm512_lzcnt_epi64(L512(pi.XB + i)), 3))), _mm512_cvtepi64_epi32(_mm512_srli_epi64(_mm512_lzcnt_epi64(L512(pi.XB + i + 8)), 3)), 1), x = L512(pi.XF + i), f = _mm512_popcnt_epi32(_mm512_andnot_si512(x, _mm512_sub_epi32(x, D(1))));
		S512(pi.S + i, _mm512_sub_epi32(_mm512_add_epi32(_mm512_and_si512(L512(pi.F + i), D(0xFFFF)), D(adj)), b)); S512(pi.N + i, _mm512_add_epi32(_mm512_add_epi32(_mm512_add_epi32(L512(pi.E + i), D(adj + 4)), f), L512(pi.XL + i)));
	}
	pi.S[nf] = 1 << 30; pi.N[nf] = 0; u32 nk = 0, cu = *cur;
	/* Match i is worth taking if at least 4 of its bytes are not covered yet, and if the next match does not both reach further and start
	 * where this one would (at most 1 byte later). Both only depend on how far the matches before it reach, so they make one limit. */
	for (u32 i = 0; i < nf; i += 16) { V st = L512(pi.S + i), e = L512(pi.N + i), s1 = L512(pi.S + i + 1), e1 = L512(pi.N + i + 1), lim = _mm512_sub_epi32(e, D(PI_MIN)); M b = _mm512_cmpgt_epi32_mask(e1, _mm512_add_epi32(e, D(PI_D2))), a = _mm512_mask_cmple_epi32_mask(b, s1, _mm512_add_epi32(st, D(PI_D1)));
		S512(pi.LM + i, _mm512_mask_mov_epi32(_mm512_mask_min_epi32(lim, b, lim, _mm512_sub_epi32(s1, D(PI_D1 + 1))), a, D(-1))); }
	for (u32 i = 0; i < nf; i++) { u32 e = pi.N[i]; pi.K1[nk] = pi.S[i]; pi.K2[nk] = e; pi.K3[nk] = pi.F[i] >> 16; u32 n1 = nk + 1; __asm__("cmp %[l], %[c]\n\tcmovle %[e], %[c]\n\tcmovle %[n1], %[n]" : [c] "+r"(cu), [n] "+r"(nk) : [l] "m"(pi.LM[i]), [e] "r"(e), [n1] "r"(n1) : "cc"); }
	/* start where the match before ends, and join pieces of one long match: same offset, and one starts where the other ends */
	u32 n1 = 0, n2 = 0; pi.K3[nk] = 1 << 30; V pe = D(*cur), po = D(1 << 30);
	for (u32 i = 0; i < nk; i += 16) { M in = nk - i < 16 ? (1u << (nk - i)) - 1 : 0xFFFF; V e = L512(pi.K2 + i), o = L512(pi.K3 + i), q = _mm512_alignr_epi32(e, pe, 15), s = L512(pi.K1 + i);
		M a = _mm512_mask_cmple_epu32_mask(_mm512_cmpeq_epi32_mask(o, _mm512_alignr_epi32(o, po, 15)), s, q), z = _mm512_mask_cmple_epu32_mask(_mm512_cmpeq_epi32_mask(o, L512(pi.K3 + i + 1)), L512(pi.K1 + i + 1), e), f = in & ~a, l = in & ~z; po = o; pe = e; s = _mm512_max_epu32(s, q);
		S512(pi.S + n1, _mm512_maskz_compress_epi32(f, s)); S512(pi.XF + n1, _mm512_maskz_compress_epi32(f, o)); S512(pi.N + n2, _mm512_maskz_compress_epi32(l, e)); n1 += __builtin_popcount(f); n2 += __builtin_popcount(l); }
	return n1;
}
static forceinline void pi_pairs(u32 *O, const u8 *s) { V x = _mm512_cvtepu16_epi32(_mm256_loadu_si256((const void *)s)); S512(O, _mm512_ternarylogic_epi32(_mm512_slli_epi32(x, TOK_B_SHIFT - 8), D((int)0xFF800000), _mm512_and_si512(x, D(255)), 0xEA)); }
static forceinline u32 *pi_lits(u32 *O, const u8 *s, u32 g) { while (unlikely(g > 32)) { pi_pairs(O, s); O += 16; s += 32; g -= 32; } pi_pairs(O, s); put_unaligned_le32(TOK_ONE(s[(s64)g - 1]), O + (g >> 1)); return O + ((g + 1) >> 1); }
NI u32 *pi_tokens(const u8 *b, u32 nk, u32 *O, u32 *cur_) {
	for (u32 i = 0; i < nk; i += 16) { /* offset slot = top two bits of offset - 1, as in its float; extra bits = the rest */
		V o = L512(pi.XF + i), lz = _mm512_sub_epi32(D(31), _mm512_lzcnt_epi32(_mm512_or_si512(o, D(1)))), nb = _mm512_max_epi32(_mm512_sub_epi32(lz, D(1)), D(0)), sl = _mm512_add_epi32(_mm512_slli_epi32(nb, 1), _mm512_srlv_epi32(o, nb)), ex = _mm512_andnot_si512(_mm512_sllv_epi32(D(-1), nb), o);
		S512(pi.TK + i, _mm512_add_epi32(_mm512_add_epi32(_mm512_add_epi32(_mm512_sub_epi32(L512(pi.N + i), L512(pi.S + i)), D(TOK_LEN_BASE)), _mm512_slli_epi32(ex, TOK_X_SHIFT)), _mm512_slli_epi32(_mm512_add_epi32(sl, D(TOK_OFF_BASE)), TOK_B_SHIFT))); }
	u32 cur = *cur_;
	for (u32 i = 0; i < nk; i++) { u32 s = pi.S[i], e = pi.N[i], L = e - s, t = pi.TK[i]; O = pi_lits(O, b + cur, s - cur); cur = e;
		while (unlikely(L > 258)) { u32 k = L - 258 < 4 ? 254 : 258; put_unaligned_le32(t - L + k, O++); t -= k; L -= k; } put_unaligned_le32(t, O++); }
	*cur_ = cur; return O;
}
NI void pi_end_block(struct libdeflate_compressor *c, struct deflate_output_bitstream *os, const u8 *bb, u32 len, u32 *O, bool final) {
	memset(pi.ca, 0, sizeof pi.ca); memset(pi.cb, 0, sizeof pi.cb); u32 *t = pi.tok; for (; t < O; t++) { u32 v = *t; pi.ca[v & 1023]++; pi.cb[v >> TOK_B_SHIFT]++; }
	for (int i = 0; i < 256; i++) c->freqs.litlen[i] = pi.ca[i] + pi.cb[i]; for (int i = 256; i < DEFLATE_NUM_LITLEN_SYMS; i++) c->freqs.litlen[i] = 0; for (int L = 3; L <= 258; L++) c->freqs.litlen[DEFLATE_FIRST_LEN_SYM + deflate_length_slot[L]] += pi.ca[TOK_LEN_BASE + L]; for (int i = 0; i < DEFLATE_NUM_OFFSET_SYMS; i++) c->freqs.offset[i] = pi.cb[TOK_OFF_BASE + i];
	c->p.f.runs_head = FAST_RUNS_END; c->p.f.runs_link = NULL; c->tok_begin = (u8 *)pi.tok; c->tok_end = (u8 *)O; c->freqs.litlen[DEFLATE_END_OF_BLOCK]++; c->no_dynamic = false; deflate_make_huffman_codes(&c->freqs, &c->codes); deflate_flush_block(c, os, bb, len, NULL, final);
}
#ifdef AN_TIME
static u64 an_t[8]; static u64 an_ns(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000ull + t.tv_nsec; }
#define TM(k) do { u64 z_ = an_ns(); an_t[k] += z_ - tm; tm = z_; } while (0)
#else
#define TM(k)
#endif
static void deflate_compress_pipe(struct libdeflate_compressor *restrict c, const u8 *in, size_t n, struct deflate_output_bitstream *os) {
	if (n < 16384) { deflate_compress_fastest(c, in, n, os); return; }
	for (u32 i = 0; i < 1 << PI_HB; i++) if (PI_W == 4) pi.T4[i] = 0x0008000800080008; else pi.T[i] = 8;
	const u8 *bb = in, *end = in + n, *stop = end - 400, *q = in; u32 *O = pi.tok, cur = PI_BIAS; u64 cn[4] = {0};
#ifdef AN_TIME
	u64 tm = an_ns();
#endif
	while (q + PI_CH + 64 < stop) {
		size_t pos = q - in; u32 na; const u8 *b64 = in + (pos & ~(size_t)65535); u32 adj = (u32)(b64 - bb) + PI_BIAS;
		if (pos == 0) { static u8 pad[PI_CH + 128]; memcpy(pad + 16, in, PI_CH + 64); pad[15] = ~in[0]; na = pi_select(pad + 16, 0); u32 k = 0; while ((u16)pi.A[k] < 16) k++; memmove(pi.A, pi.A + k, (na - k) * 4); memmove(pi.G, pi.G + k, (na - k) * 4); memmove(pi.G8, pi.G8 + k, (na - k) * 8); na -= k; } else na = pi_select(q, pos);
		TM(0); if (PI_W == 4) pi_lookup4(na, (pos & 0xFFFF) + 16); else pi_lookup(na, (pos & 0xFFFF) + 16); TM(1); u32 nf = PI_W == 4 ? pi_chain4(b64, na) : pi_chain(b64, na); TM(2); pi_extend(b64, nf, end); TM(3); u32 nk = pi_resolve(adj, nf, &cur); TM(4); O = pi_tokens(bb - PI_BIAS, nk, O, &cur); TM(5); q += PI_CH; cn[0] += na; cn[1] += nf; cn[2] += nk;
		if (q - bb >= PI_BLK) { u32 len = MAX(cur - PI_BIAS, (u32)(q - bb)); O = cur - PI_BIAS < len ? pi_lits(O, bb - PI_BIAS + cur, len - (cur - PI_BIAS)) : O; cn[3] += O - pi.tok; pi_end_block(c, os, bb, len, O, false); bb += len; cur = PI_BIAS; O = pi.tok; TM(6); if (os->overflow) return; }
	}
	{ u32 len = end - bb; O = pi_lits(O, bb - PI_BIAS + cur, len - (cur - PI_BIAS)); pi_end_block(c, os, bb, len, O, true); }
#ifdef AN_TIME
	TM(6); if (getenv("AN_REPORT")) { static const char *nm[] = {"select","lookup","chain","extend","resolve","tokens","block"}; fprintf(stderr, "ns/KB:"); for (int i = 0; i < 7; i++) fprintf(stderr, " %s %.0f", nm[i], an_t[i] * 1024. / n); fprintf(stderr, " | per KB: anchors %.0f matches %.0f kept %.0f tokens %.0f\n", cn[0] * 1024. / n, cn[1] * 1024. / n, cn[2] * 1024. / n, cn[3] * 1024. / n); } memset(an_t, 0, sizeof an_t);
#endif
}
