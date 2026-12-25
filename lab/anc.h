/* Experiment: level 1 from content-selected anchors, inside a copy of PR #501's deflate_compress.c.
 * A: hash the 4 bytes at every position with SIMD and keep the positions whose hash has its top bit set ("anchors"). The choice depends
 *    only on the 4 bytes, so equal text has equal anchors.
 * B: for each anchor look up and replace one table entry, and compare 32 bytes around it, which extends the match both ways. No
 *    unpredictable branch, except for the rare long matches.
 * C: go through the matches in order, cut off what is covered already, and write literals and matches as tokens, again without
 *    unpredictable branches. Then count the symbols, and let #501's code build the Huffman codes and write the block.
 * Parts of this are adapted from libdeflate's lib/deflate_compress.c: see COPYING.libdeflate for its licence. */
#ifdef __x86_64__
#include <immintrin.h>
#else
#include <arm_neon.h>
#endif
#ifndef AN_HB
#define AN_HB 13
#endif
#ifndef AN_CH
#define AN_CH 4096
#endif
#ifndef AN_LAZY
#define AN_LAZY 1
#endif
#define AN_BLK 61440
#define AN_K 0x9E3779B1u
static struct { _Alignas(64) u16 T[1 << AN_HB]; _Alignas(64) u32 A[AN_CH + 64]; u16 at[AN_CH / 64 + 2]; _Alignas(64) u64 R[AN_CH + 64]; _Alignas(64) u32 ca[1024], cb[512]; u32 tok[140000]; } an;
static u8 an_lut[256][8]; __attribute__((constructor)) static void an_init(void) { for (int m = 0; m < 256; m++) { int k = 0; for (int i = 0; i < 8; i++) if (m >> i & 1) an_lut[m][k++] = i; } }
#ifdef __x86_64__
#define SEL(c, a, b) ({ u64 r_ = (u64)(a); __asm__("test %1, %1\n\tcmovz %2, %0" : "+r"(r_) : "r"((u64)(c)), "r"((u64)(b)) : "cc"); r_; })
#else
#define SEL(c, a, b) ({ u64 r_; __asm__("cmp %1, #0\n\tcsel %0, %2, %3, ne" : "=r"(r_) : "r"((u64)(c)), "r"((u64)(a)), "r"((u64)(b)) : "cc"); r_; })
#endif
/* A: anchors of [q, q + AN_CH) as hash << 16 | position; at[i] = number of anchors before q + 64 * i */
static __attribute__((noinline)) u32 an_select(const u8 *q, u32 pos) {
	u32 n = 0;
	for (u32 i = 0; i < AN_CH; i += 64) {
		an.at[i / 64] = n; const u8 *s = q + i; u64 run;
#ifdef __AVX512VBMI__
		run = _mm512_cmpeq_epi8_mask(_mm512_loadu_si512(s), _mm512_loadu_si512(s - 1)); run &= run >> 1; run &= run >> 2;
		const __m512i ix = _mm512_add_epi32(_mm512_mullo_epi32(_mm512_setr_epi32(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15), _mm512_set1_epi32(0x01010101)), _mm512_set1_epi32(0x03020100)), id = _mm512_setr_epi32(0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15);
		for (int k = 0; k < 64; k += 16) { __m512i h = _mm512_mullo_epi32(_mm512_permutexvar_epi8(ix, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(s + k)))), _mm512_set1_epi32(AN_K)); __mmask16 m = _mm512_movepi32_mask(h) | (u16)(run >> k);
			__m512i e = _mm512_or_si512(_mm512_slli_epi32(_mm512_srli_epi32(_mm512_slli_epi32(h, 1), 32 - AN_HB), 16), _mm512_add_epi32(_mm512_set1_epi32((pos + i + k) & 0xFFFF), id)); _mm512_storeu_si512(an.A + n, _mm512_maskz_compress_epi32(m, e)); n += __builtin_popcount(m); }
#elif defined(__AVX2__)
		run = (u32)_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)s), _mm256_loadu_si256((const void *)(s - 1)))) | (u64)(u32)_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)(s + 32)), _mm256_loadu_si256((const void *)(s + 31)))) << 32; run &= run >> 1; run &= run >> 2;
		const __m256i ix = _mm256_setr_epi8(0,1,2,3,1,2,3,4,2,3,4,5,3,4,5,6,4,5,6,7,5,6,7,8,6,7,8,9,7,8,9,10), id = _mm256_setr_epi32(0,1,2,3,4,5,6,7);
		for (int k = 0; k < 64; k += 8) { __m256i h = _mm256_mullo_epi32(_mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_loadu_si128((const void *)(s + k))), ix), _mm256_set1_epi32(AN_K)); u32 m = _mm256_movemask_ps(_mm256_castsi256_ps(h)) | (u8)(run >> k);
			__m256i e = _mm256_or_si256(_mm256_slli_epi32(_mm256_srli_epi32(_mm256_slli_epi32(h, 1), 32 - AN_HB), 16), _mm256_add_epi32(_mm256_set1_epi32((pos + i + k) & 0xFFFF), id)); _mm256_storeu_si256((void *)(an.A + n), _mm256_permutevar8x32_epi32(e, _mm256_cvtepu8_epi32(_mm_loadl_epi64((const void *)an_lut[m])))); n += __builtin_popcount(m); }
#else
		static const u8 wb[16] = {1,2,4,8,16,32,64,128,1,2,4,8,16,32,64,128}; const uint8x16_t W = vld1q_u8(wb); uint8x16x4_t a = vld1q_u8_x4(s), b = vld1q_u8_x4(s - 1); uint8x16_t t = vpaddq_u8(vpaddq_u8(vandq_u8(vceqq_u8(a.val[0], b.val[0]), W), vandq_u8(vceqq_u8(a.val[1], b.val[1]), W)), vpaddq_u8(vandq_u8(vceqq_u8(a.val[2], b.val[2]), W), vandq_u8(vceqq_u8(a.val[3], b.val[3]), W)));
		run = vgetq_lane_u64(vreinterpretq_u64_u8(vpaddq_u8(t, t)), 0); run &= run >> 1; run &= run >> 2; static const u8 ib[16] = {0,1,2,3,1,2,3,4,2,3,4,5,3,4,5,6}; static const u32 idb[4] = {0,1,2,3}, wd[4] = {1,2,4,8}; const uint8x16_t ix = vld1q_u8(ib); const uint32x4_t id = vld1q_u32(idb), w4 = vld1q_u32(wd);
		for (int k = 0; k < 64; k += 4) { uint32x4_t h = vmulq_n_u32(vreinterpretq_u32_u8(vqtbl1q_u8(vld1q_u8(s + k), ix)), AN_K); u32 m = vaddvq_u32(vandq_u32(vreinterpretq_u32_s32(vshrq_n_s32(vreinterpretq_s32_u32(h), 31)), w4)) | ((run >> k) & 15);
			uint32x4_t e = vorrq_u32(vshlq_n_u32(vshrq_n_u32(vshlq_n_u32(h, 1), 32 - AN_HB), 16), vaddq_u32(vdupq_n_u32((pos + i + k) & 0xFFFF), id)); uint8x8_t l = vld1_u8(an_lut[m]); uint8x16_t l4 = vreinterpretq_u8_u32(vmovl_u16(vget_low_u16(vmovl_u8(l)))); l4 = vreinterpretq_u8_u32(vmlaq_n_u32(vdupq_n_u32(0x03020100), vreinterpretq_u32_u8(l4), 0x04040404)); vst1q_u32(an.A + n, vreinterpretq_u32_u8(vqtbl1q_u8(vreinterpretq_u8_u32(e), l4))); n += __builtin_popcount(m); }
#endif
	}
	an.at[AN_CH / 64] = n; return n;
}
/* equal bytes after p (up to 24, or 16) and before it (up to 8) */
static forceinline u32 an_cmp(const u8 *p, const u8 *q, u32 *back) {
#ifdef __x86_64__
	u32 x = ~_mm256_movemask_epi8(_mm256_cmpeq_epi8(_mm256_loadu_si256((const void *)(p - 8)), _mm256_loadu_si256((const void *)(q - 8)))); *back = _lzcnt_u32(x << 24 | 1 << 23); return _tzcnt_u32(x >> 8 | 1 << 24);
#define AN_V 24
#else
	u64 m = vget_lane_u64(vreinterpret_u64_u8(vshrn_n_u16(vreinterpretq_u16_u8(vceqq_u8(vld1q_u8(p), vld1q_u8(q))), 4)), 0), b = get_unaligned_le64(p - 8) ^ get_unaligned_le64(q - 8); *back = __builtin_clzll(b | 1) >> 3; *back += b == 0; return ~m ? __builtin_ctzll(~m) >> 2 : 16;
#define AN_V 16
#endif
}
/* B: matches as start | end << 20 | offset << 40, positions counted from bb */
static __attribute__((noinline)) u32 an_match(const u8 *base, const u8 *bb, u32 na, const u8 *q, const u8 *in_end, const u8 **skip) {
	u32 nr = 0; const u8 *b64 = base; u16 *T = an.T; const u64 adj = b64 - bb + 64; /* counted from bb - 64, so that no start is negative */
	for (u32 i = 0; i < na; i++) {
		u32 e = an.A[i], pos = (u16)e, c = T[e >> 16]; T[e >> 16] = pos; u32 off = ((pos - c - 1) & 32767) + 1, back; const u8 *p = b64 + pos; u32 L = an_cmp(p, p - off, &back);
		if (unlikely(L == AN_V)) { L = lz_extend(p, p - off, AN_V, MIN(250, in_end - p)); const u8 *z = p + L; an.R[nr++] = (u64)(pos + adj - back) | (u64)(pos + adj + L) << 20 | (u64)off << 40; if (z >= q + AN_CH) { *skip = z; break; } u32 j = an.at[(z - q) >> 6]; i = MAX(i, j - 1); continue; }
		an.R[nr] = (u64)(pos + adj - back) | (u64)(pos + adj + L) << 20 | (u64)off << 40; nr += L >= 4;
	}
	return nr;
}
static forceinline u32 *an_lits(u32 *O, const u8 *s, u32 g) { /* g literals as pairs */
#ifdef __AVX512BW__
	while (unlikely(g > 32)) { __m512i x = _mm512_cvtepu16_epi32(_mm256_loadu_si256((const void *)s)); _mm512_storeu_si512(O, _mm512_or_si512(_mm512_and_si512(x, _mm512_set1_epi32(255)), _mm512_slli_epi32(_mm512_and_si512(x, _mm512_set1_epi32(0xFF00)), TOK_B_SHIFT - 8))); O += 16; s += 32; g -= 32; }
	{ __m512i x = _mm512_cvtepu16_epi32(_mm256_loadu_si256((const void *)s)); _mm512_storeu_si512(O, _mm512_or_si512(_mm512_and_si512(x, _mm512_set1_epi32(255)), _mm512_slli_epi32(_mm512_and_si512(x, _mm512_set1_epi32(0xFF00)), TOK_B_SHIFT - 8))); }
#elif defined(__AVX2__)
#define AN_L8(o_, s_) do { __m256i x = _mm256_cvtepu16_epi32(_mm_loadu_si128((const void *)(s_))); _mm256_storeu_si256((void *)(o_), _mm256_or_si256(_mm256_and_si256(x, _mm256_set1_epi32(255)), _mm256_slli_epi32(_mm256_and_si256(x, _mm256_set1_epi32(0xFF00)), TOK_B_SHIFT - 8))); } while (0)
	while (unlikely(g > 16)) { AN_L8(O, s); O += 8; s += 16; g -= 16; } AN_L8(O, s);
#else
#define AN_L8(o_, s_) do { uint16x8_t x = vld1q_u16((const void *)(s_)); uint32x4_t a = vmovl_u16(vget_low_u16(x)), b = vmovl_high_u16(x), f = vdupq_n_u32(255), g_ = vdupq_n_u32(0xFF00); vst1q_u32(o_, vorrq_u32(vandq_u32(a, f), vshlq_n_u32(vandq_u32(a, g_), TOK_B_SHIFT - 8))); vst1q_u32((o_) + 4, vorrq_u32(vandq_u32(b, f), vshlq_n_u32(vandq_u32(b, g_), TOK_B_SHIFT - 8))); } while (0)
	while (unlikely(g > 16)) { AN_L8(O, s); O += 8; s += 16; g -= 16; } AN_L8(O, s);
#endif
	put_unaligned_le32(TOK_ONE(s[(s64)g - 1]), O + (g >> 1)); return O + ((g + 1) >> 1);
}
/* C */
static __attribute__((noinline)) u32 *an_parse(const u8 *bb, u32 nr, u32 *O, u32 *cur_) {
	u32 cur = *cur_; an.R[nr] = 0xFFFFF;
	for (u32 i = 0; i < nr; i++) {
		u64 r = an.R[i], x = an.R[i + 1]; u32 s = r & 0xFFFFF, e = r >> 20 & 0xFFFFF, off = r >> 40; s = SEL(s < cur, cur, s); s32 L = e - s;
		u32 keep = L >= 4; if (AN_LAZY) { u32 xs = x & 0xFFFFF, xe = x >> 20 & 0xFFFFF; keep &= !((xs <= s + 1) & (xe > e + 1)); }
		u32 g = SEL(keep, s - cur, 0); u32 *o = an_lits(O, bb - 64 + cur, g); u32 nn = (256 - off) >> 29, sl = deflate_offset_slot[(off - 1) >> nn] + (nn << 1);
		put_unaligned_le32(L + (off << TOK_X_SHIFT) + deflate_offset_slot_token[sl], o); O = (u32 *)SEL(keep, o + 1, O); cur = SEL(keep, e, cur);
	}
	*cur_ = cur; return O;
}
static void an_end_block(struct libdeflate_compressor *c, struct deflate_output_bitstream *os, const u8 *bb, u32 len, u32 *O, bool final) {
	memset(an.ca, 0, sizeof an.ca); memset(an.cb, 0, sizeof an.cb); u32 *t = an.tok; for (; t < O; t++) { u32 v = *t; an.ca[v & 1023]++; an.cb[v >> TOK_B_SHIFT]++; }
	for (int i = 0; i < 256; i++) c->freqs.litlen[i] = an.ca[i] + an.cb[i]; for (int i = 256; i < DEFLATE_NUM_LITLEN_SYMS; i++) c->freqs.litlen[i] = 0; for (int L = 3; L <= 258; L++) c->freqs.litlen[DEFLATE_FIRST_LEN_SYM + deflate_length_slot[L]] += an.ca[TOK_LEN_BASE + L]; for (int i = 0; i < DEFLATE_NUM_OFFSET_SYMS; i++) c->freqs.offset[i] = an.cb[TOK_OFF_BASE + i];
	c->p.f.runs_head = FAST_RUNS_END; c->p.f.runs_link = NULL; c->tok_begin = (u8 *)an.tok; c->tok_end = (u8 *)O; c->freqs.litlen[DEFLATE_END_OF_BLOCK]++; c->no_dynamic = false; deflate_make_huffman_codes(&c->freqs, &c->codes); deflate_flush_block(c, os, bb, len, NULL, final);
}
#ifdef AN_TIME
static u64 an_t[5]; static u64 an_ns(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1000000000ull + t.tv_nsec; }
#define TM(k) do { u64 z_ = an_ns(); an_t[k] += z_ - tm; tm = z_; } while (0)
#else
#define TM(k)
#endif
static void deflate_compress_anc(struct libdeflate_compressor *restrict c, const u8 *in, size_t n, struct deflate_output_bitstream *os) {
	if (n < 16384) { deflate_compress_fastest(c, in, n, os); return; }
	for (u32 i = 0; i < 1 << AN_HB; i++) an.T[i] = 8;
	const u8 *bb = in, *end = in + n, *stop = end - 300, *q = in, *skip = in; u32 *O = an.tok, cur = 64;
#ifdef AN_TIME
	u64 tm = an_ns();
#endif
	while (q + AN_CH + 64 < stop) {
		if (skip >= q + AN_CH) { q += AN_CH; }
		else { size_t pos = q - in; u32 na, k = 0; if (pos == 0) { /* the first bytes have no history */ static u8 pad[AN_CH + 64 + 16]; memcpy(pad + 16, in, AN_CH + 64); pad[15] = ~in[0]; na = an_select(pad + 16, 0); while ((u16)an.A[k] < 16) k++; if (k) { memmove(an.A, an.A + k, (na - k) * 4); na -= k; for (int i = 0; i <= AN_CH / 64; i++) an.at[i] = an.at[i] > k ? an.at[i] - k : 0; } }
			else na = an_select(q, pos);
			if (skip > q) { u32 j = an.at[(skip - q) >> 6]; memmove(an.A, an.A + j, (na - j) * 4); na -= j; for (int i = 0; i <= AN_CH / 64; i++) an.at[i] = an.at[i] > j ? an.at[i] - j : 0; } TM(0);
			u32 nr = an_match(in + (pos & ~(size_t)65535), bb, na, q, end, &skip); TM(1); O = an_parse(bb, nr, O, &cur); TM(2); q += AN_CH; }
		if (q - bb >= AN_BLK) { u32 len = MAX(cur - 64, (u32)(q - bb)); O = cur - 64 < len ? an_lits(O, bb - 64 + cur, len - (cur - 64)) : O; an_end_block(c, os, bb, len, O, false); bb += len; cur = 64; O = an.tok; TM(3); if (os->overflow) return; }
	}
	{ u32 len = end - bb; O = an_lits(O, bb - 64 + cur, len - (cur - 64)); an_end_block(c, os, bb, len, O, true); }
#ifdef AN_TIME
	TM(3); if (getenv("AN_REPORT")) { fprintf(stderr, "ns/KB: select %.0f match %.0f parse %.0f block %.0f\n", an_t[0] * 1024. / n, an_t[1] * 1024. / n, an_t[2] * 1024. / n, an_t[3] * 1024. / n); } memset(an_t, 0, sizeof an_t);
#endif
}
