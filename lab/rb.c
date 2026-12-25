/* Which part of the replay takes how long? Captures the library's records, and then replays them again and again:
 * with the library's own function and with several other loops.
 *	rb LEVEL FILES...	build: see lab/rb.sh */
#define _GNU_SOURCE
#define inflate zmash_inflate
#include "../src/inflate.c"
#undef inflate
#include "cyc.h"
#include <zlib.h>
#include <stdio.h>
#if ARCH_ARM64
#define REPLAY replay_neon
#define TGT
#elif defined(USE512)
#define REPLAY replay_avx512
#define TGT TARGET_AVX512
#else
#define REPLAY replay_avx2
#define TGT TARGET_AVX2
#endif
typedef struct { long at, n; size_t out, size; int block; } seg;
#define CAPN (1L << 23)
static u32 *RE; static long nr; static seg *S; static long ns; static struct tables *TB; static int nb;
u8 *rb_capture(REPLAY_ARGS) {
	const u32 *r0 = *recp; u8 *o0 = out; static u64 lastsig;
	out = REPLAY(t, recp, end, rest, out_begin, out, out_end, why);
	long n = *recp - r0; u64 sig = 0; for (int i = 0; i < 4096; i++) sig = sig * 0x9E3779B97F4A7C15ull + t->litlen[i]; for (int i = 0; i < 256; i++) sig = sig * 0x9E3779B97F4A7C15ull + t->offset_info[i];
	if (!nb || sig != lastsig) { TB[nb++] = *t; lastsig = sig; }
	for (int p = 0; p < RECORD_PARTS; p++) memcpy(RE + p * CAPN + nr, r0 + p * rest, n * 4);
	S[ns++] = (seg){ nr, n, (size_t)(o0 - out_begin), (size_t)(out - o0), nb - 1 }; nr += n; return out;
}
/* Without preparation: one record after the other, without branches that depend on the data except for rare cases */
typedef struct { u32 mask, base; } px;
static px *PX; static u64 *E64; static u32 *XX;
static void direct_tables(void) {	/* what the library would have in its own tables */
	PX = aligned_alloc(64, sizeof(px) * 512 * nb);
	for (int b = 0; b < nb; b++) for (int i = 0; i < 256; i++) { const struct tables *t = TB + b; u64 o = t->offset_info[i]; PX[b * 512 + i] = (px){ (u32)(o >> 48) << (o >> 8 & 63), (u32)o >> 16 }; }
	E64 = malloc(8 * nr + 64); XX = malloc(4 * nr + 64);
	for (long s_ = 0; s_ < ns; s_++) for (long i = S[s_].at; i < S[s_].at + S[s_].n; i++) { u32 e = RE[i], c = RE[CAPN + i], lit = e >> 6 & 3, len = e & ENTRY_NO_OFFSET ? 0 : e >> 18 & 0xff; const struct tables *t = TB + S[s_].block;
		u32 off, sp = lit == 3 || (e & ENTRY_NO_OFFSET && lit == 3); if (lit == 3) { len += 3; lit = 0; if (!RECORD_PARTS || (e & ENTRY_LONG && RECORD_PARTS == 2)) { lit = c >> 8 & 1; len -= lit; } }
		off = e & ENTRY_NO_OFFSET ? 1024 : (e & ENTRY_LONG && RECORD_PARTS == 2) ? (c >> 16) + 1 : record_offset(t, RE + i, CAPN);
		/* [5:0] shift, [9:8] flags, [15:10] - ; [31:16] literals; [41:32] size; [47:44] literals; [62] special; [63] over 64 */
		E64[i] = (u64)(e >> 10 & 0xffff) << 16 | (u64)(lit + len) << 32 | (u64)lit << 44 | (u64)(len > 32 || len > off) << 62 | (u64)(len > 64 || len > off) << 63;
		u32 cb, x; if (e & ENTRY_NO_OFFSET || (e & ENTRY_LONG) || !t->offset_info[(u8)c]) { XX[i] = 63 | 63 << 8 | (off - (c & 1)) << 16; } else { u64 o = t->offset_info[(u8)c]; cb = o >> 8 & 63; x = (o & 63) - cb; u32 base = (u32)o >> 16; if (!x) { x = 1; cb--; base -= c >> cb & 1; } XX[i] = (64 - cb - x) | (64 - x) << 8 | base << 16; } }
}
#define COPYL(o, d, n) do { u8 *o_ = (o); long n_ = (n); u32 d_ = (d); if (d_ >= 32) { u8 *e_ = o_ + n_; do { STORE32(o_, LOAD32(o_ - d_)); STORE32(o_ + 32, LOAD32(o_ + 32 - d_)); o_ += 64; } while (o_ < e_); } else copy_long(o_, d_, (u32)n_); } while (0)
#if ARCH_X86
static NOINLINE TGT u8 *direct(const struct tables *t, const px *p, const u32 *rec, const u32 *end, size_t rest, u8 *out) {
	do { u32 e = rec[0], c = rec[rest]; const px *q = p + (u8)c; u32 off = _pext_u32(c, q->mask) + q->base, lit = e >> 6 & 3, len = e >> 18 & 0xff, zero = 0;
		__asm__("test $0x100, %1\n cmovne %2, %0" : "+r"(len) : "r"(e), "r"(zero) : "cc");
		if (unlikely(lit == 3) || unlikely(off < len)) { if (lit == 3) { lit = 0; len += 3; if (e & ENTRY_LONG) { lit = c >> 8 & 1; len -= lit; off = (c >> 16) + 1; } } store16(out, (u16)(e >> 10)); out += lit; if (e & ENTRY_NO_OFFSET) { if ((e & 0xc0) == 0xc0) continue; } COPYL(out, off, len); out += len; continue; }
		store16(out, (u16)(e >> 10)); out += lit; STORE32(out, LOAD32(out - off)); out += len; } while (++rec < end);
	return out;
}
/* 64 bytes at once */
static NOINLINE TGT u8 *direct64(const struct tables *t, const px *p, const u32 *rec, const u32 *end, size_t rest, u8 *out) {
	do { u32 e = rec[0], c = rec[rest]; const px *q = p + (u8)c; u32 off = _pext_u32(c, q->mask) + q->base, lit = e >> 6 & 3, len = e >> 18 & 0xff, zero = 0, size;
		__asm__("test $0x100, %1\n cmovne %2, %0" : "+r"(len) : "r"(e), "r"(zero) : "cc"); size = lit + len; __asm__("cmp $3, %0\n cmove %1, %0" : "+r"(lit) : "r"(zero) : "cc"); len = size - lit;
		if (unlikely(len > 64) || unlikely(off < len) || unlikely((e & 0x2c0) == 0x2c0)) { if (e & ENTRY_LONG) { lit = c >> 8 & 1; len -= lit; off = (c >> 16) + 1; } store16(out, (u16)(e >> 10)); out += lit; COPYL(out, off, len); out += len; continue; }
		store16(out, (u16)(e >> 10)); out += lit; __m256i a = LOAD32(out - off), b = LOAD32(out - off + 32); STORE32(out, a); STORE32(out + 32, b); out += len; } while (++rec < end);
	return out;
}
#endif
/* from 64-bit entries that already say everything */
#define FROM_E64(NAME, COPY, SPECIAL) static NOINLINE TGT u8 *NAME(const u64 *e64, const u32 *cs, const u32 *xs, long n, u8 *out) { \
	for (long i = 0; i < n; i++) { u64 e = e64[i], c = cs[i]; u32 x = xs[i]; u64 off = (c << (x & 63) >> (x >> 8 & 63)) + (x >> 16); \
		store16(out, (u16)(e >> 16)); u8 *to = out + (e >> 44 & 15); u32 size = e >> 32 & 1023; \
		if (unlikely(e >> SPECIAL & 1)) { COPYL(to, off, size - (e >> 44 & 15)); out += size; continue; } \
		COPY; out += size; } return out; }
FROM_E64(e64_32, STORE32(to, LOAD32(to - off)), 62)
FROM_E64(e64_64, v32 v1 = LOAD32(to - off); v32 v2 = LOAD32(to - off + 32); STORE32(to, v1); STORE32(to + 32, v2), 63)

/* Version 3: SIMD works out what each record needs by itself; only the output position goes from record to record. */
static u32 *NX;	/* x86: tables with 32 - total, 32 - extra, -base */
static void v3_tables(void) { NX = aligned_alloc(64, 4 * 512 * nb); for (int b = 0; b < nb; b++) for (int i = 0; i < 512; i++) { u64 o = TB[b].offset_info[i]; u32 tot = o & 63, cb = o >> 8 & 63; NX[b * 512 + i] = i >= 256 || !o ? 32 | 32 << 8 | (u32)-1024 << 16 : (32 - tot) | (32 - (tot - cb)) << 8 | (u32)-(int)((u32)o >> 16) << 16; } }
/* the records of a group, one by one */
#define ONE3(j) store16(out, (u16)lits[j]); { u8 *to = out + nlit[j]; v32 v = LOAD32(to + (long)noff[j]); STORE32(to, v); out += size[j]; }
static TGT NOINLINE u8 *slow3(const u32 *rec, size_t rest, const int *noff, unsigned m, int n, u8 *out) {
	for (int j = 0; j < n; j++) { u32 e = rec[j], c = rec[j + rest]; u32 lit = e >> 6 & 3, len = e & ENTRY_NO_OFFSET ? 0 : e >> 18 & 0xff; u32 off = (u32)-noff[j]; (void)c;
		if (lit == 3) { lit = 0; len += 3; 
#if RECORD_PARTS == 2
			if (e & ENTRY_LONG) { lit = c >> 8 & 1; len -= lit; off = (c >> 16) + 1; }
#endif
		}
		store16(out, (u16)(e >> 10)); out += lit; if (e & ENTRY_NO_OFFSET) continue;
		v32 a = LOAD32(out - off), b = LOAD32(out - off + 32); STORE32(out, a); STORE32(out + 32, b); if (unlikely(len > 64 || off < len)) COPYL(out, off, len); out += len; }
	return out;
}
#if ARCH_X86
static TGT NOINLINE u8 *v3avx2(const u32 *nx, const u32 *rec, long n, size_t rest, u8 *out) {
	const __m256i ff = _mm256_set1_epi32(0xff), three = _mm256_set1_epi32(3), b1 = _mm256_setr_epi8(1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1, 1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1);
	for (long i = 0; i + 8 <= n; i += 8, rec += 8) {
		__m256i e = _mm256_loadu_si256((void *)rec), c = _mm256_loadu_si256((void *)(rec + rest)), none = _mm256_srai_epi32(_mm256_slli_epi32(e, 23), 31);
		__m256i x = _mm256_i32gather_epi32((int *)nx, _mm256_or_si256(_mm256_and_si256(e, _mm256_set1_epi32(0x100)), _mm256_and_si256(c, ff)), 4);
		__m256i d = _mm256_srlv_epi32(_mm256_sllv_epi32(c, _mm256_and_si256(x, ff)), _mm256_shuffle_epi8(x, b1)); d = _mm256_sub_epi32(_mm256_srai_epi32(x, 16), d);
		__m256i lit = _mm256_and_si256(_mm256_srli_epi32(e, 6), three), len = _mm256_andnot_si256(none, _mm256_and_si256(_mm256_srli_epi32(e, 18), ff));
		__m256i sp = _mm256_or_si256(_mm256_cmpeq_epi32(lit, three), _mm256_cmpgt_epi32(_mm256_add_epi32(len, d), _mm256_setzero_si256()));
		int noff[8] ALIGNED(32); u32 nlit[8] ALIGNED(32), size[8] ALIGNED(32), lits[8] ALIGNED(32);
		_mm256_store_si256((void *)noff, d); 
		unsigned m = _mm256_movemask_ps(_mm256_castsi256_ps(sp));
		if (unlikely(m)) { out = slow3(rec, rest, noff, m, 8, out); continue; }
		_mm256_store_si256((void *)nlit, lit); _mm256_store_si256((void *)size, _mm256_add_epi32(lit, len)); _mm256_store_si256((void *)lits, _mm256_srli_epi32(e, 10));
		ONE3(0) ONE3(1) ONE3(2) ONE3(3) ONE3(4) ONE3(5) ONE3(6) ONE3(7)
	}
	n &= 7; if (n) { int noff[8]; for (int j = 0; j < n; j++) { u32 e = rec[j], c = rec[j + rest], x = nx[(e & 0x100) | (u8)c]; noff[j] = ((int)x >> 16) - (int)((u64)(u32)((u64)c << (x & 0xff)) >> (x >> 8 & 0xff)); } out = slow3(rec, rest, noff, 0, (int)n, out); }
	return out;
}
#ifdef USE512
static TARGET_AVX512 NOINLINE u8 *v3avx512(const struct tables *t, const u32 *nx, const u32 *rec, long n, size_t rest, u8 *out) {
	const __m512i sym0 = _mm512_load_si512(t->offset_sym), sym1 = _mm512_load_si512(t->offset_sym + 64), sym2 = _mm512_load_si512(t->offset_sym + 128), sym3 = _mm512_load_si512(t->offset_sym + 192);
	const __m512i shape0 = _mm512_load_si512(t->offset_shape), shape1 = _mm512_load_si512(t->offset_shape + 16), fields = _mm512_set1_epi64(0x2626322606061206);
	for (long i = 0; i + 16 <= n; i += 16, rec += 16) {
		__m512i e = _mm512_loadu_si512(rec), c = _mm512_loadu_si512(rec + rest);
		__m512i sym = _mm512_mask_mov_epi8(_mm512_permutex2var_epi8(sym0, c, sym1), _mm512_movepi8_mask(c), _mm512_permutex2var_epi8(sym2, c, sym3)), shape = _mm512_permutex2var_epi32(shape0, sym, shape1);
		__m512i d = _mm512_shldv_epi32(_mm512_srli_epi32(shape, 30), _mm512_rorv_epi32(c, shape), _mm512_srli_epi32(shape, 8));
		__mmask16 match = _mm512_testn_epi32_mask(e, _mm512_set1_epi32(ENTRY_NO_OFFSET));
		d = _mm512_mask_xor_epi32(_mm512_set1_epi32(-1024), match, d, _mm512_set1_epi32(-1));
		__m512i lit = _mm512_and_si512(_mm512_srli_epi32(e, 6), _mm512_set1_epi32(3)), len = _mm512_maskz_and_epi32(match, _mm512_srli_epi32(e, 18), _mm512_set1_epi32(0xff));
		__mmask16 m = _mm512_cmpeq_epi32_mask(lit, _mm512_set1_epi32(3)) | _mm512_cmpgt_epi32_mask(_mm512_add_epi32(len, d), _mm512_setzero_si512());
		int noff[16] ALIGNED(64); u32 nlit[16] ALIGNED(64), size[16] ALIGNED(64), lits[16] ALIGNED(64);
		_mm512_store_si512(noff, d);
		if (unlikely(m)) { out = slow3(rec, rest, noff, m, 16, out); continue; }
		_mm512_store_si512(nlit, lit); _mm512_store_si512(size, _mm512_add_epi32(lit, len)); _mm512_store_si512(lits, _mm512_srli_epi32(e, 10));
		ONE3(0) ONE3(1) ONE3(2) ONE3(3) ONE3(4) ONE3(5) ONE3(6) ONE3(7) ONE3(8) ONE3(9) ONE3(10) ONE3(11) ONE3(12) ONE3(13) ONE3(14) ONE3(15)
	}
	n &= 15; if (n) { int noff[16]; for (int j = 0; j < n; j++) { u32 e = rec[j], c = rec[j + rest], x = nx[(e & 0x100) | (u8)c]; noff[j] = ((int)x >> 16) - (int)((u64)(u32)((u64)c << (x & 0xff)) >> (x >> 8 & 0xff)); } out = slow3(rec, rest, noff, 0, (int)n, out); }
	return out;
}
#endif
#else
static NOINLINE u8 *v3neon(const u32 *rec, long n, size_t rest, u8 *out) {
	for (long i = 0; i + 8 <= n; i += 8, rec += 8) {
		uint32x4_t e0 = vld1q_u32(rec), e1 = vld1q_u32(rec + 4), c0 = vld1q_u32(rec + rest), c1 = vld1q_u32(rec + rest + 4), x0 = vld1q_u32(rec + 2 * rest), x1 = vld1q_u32(rec + 2 * rest + 4);
#define S32(v) vreinterpretq_s32_u32(v)
#define U16(v) vreinterpretq_u16_u32(v)
		c0 = vshlq_u32(c0, S32(vsubq_u32(vdupq_n_u32(32), x0))); c1 = vshlq_u32(c1, S32(vsubq_u32(vdupq_n_u32(32), x1)));
		c0 = vshlq_u32(c0, S32(vshrq_n_u32(x0, 8))); c1 = vshlq_u32(c1, S32(vshrq_n_u32(x1, 8)));
		uint16x8_t off = vaddq_u16(vuzp1q_u16(U16(c0), U16(c1)), vuzp2q_u16(U16(x0), U16(x1))), lo = vuzp1q_u16(U16(e0), U16(e1)), hi = vuzp2q_u16(U16(e0), U16(e1));
		uint16x8_t none = vtstq_u16(lo, vdupq_n_u16(0x100)), lit = vandq_u16(vshrq_n_u16(lo, 6), vdupq_n_u16(3)), len = vbicq_u16(vshrq_n_u16(vshlq_n_u16(hi, 6), 8), none);
		uint16x8_t sp = vorrq_u16(vceqq_u16(lit, vdupq_n_u16(3)), vcgtq_u16(len, off));
		u16 noff_[8], nlit[8], size[8], lits[8]; vst1q_u16(noff_, off);
		if (unlikely(vget_lane_u64(vreinterpret_u64_u8(vmovn_u16(sp)), 0))) { int noff[8]; for (int j = 0; j < 8; j++) noff[j] = -(int)noff_[j]; out = slow3(rec, rest, noff, 0, 8, out); continue; }
		vst1q_u16(nlit, lit); vst1q_u16(size, vaddq_u16(lit, len)); vst1q_u16(lits, vshrn_high_n_u32(vshrn_n_u32(e0, 10), e1, 10));
#undef ONE3
#define ONE3(j) store16(out, lits[j]); { u8 *to = out + nlit[j]; v32 v = LOAD32(to - noff_[j]); STORE32(to, v); out += size[j]; }
		ONE3(0) ONE3(1) ONE3(2) ONE3(3) ONE3(4) ONE3(5) ONE3(6) ONE3(7)
	}
	n &= 7; if (n) { int noff[8]; for (int j = 0; j < n; j++) noff[j] = rec[j] & ENTRY_NO_OFFSET ? -1024 : -(int)record_offset(0, rec + j, rest); out = slow3(rec, rest, noff, 0, (int)n, out); }
	return out;
}
#endif

int main(int c, char **v) {
	static const char *const names[] = { "direct", "dir.64", "e64", "e64-64", "v3", "v3-512" };
	double ghz = core_ghz(); RE = malloc((RECORD_PARTS * CAPN + 1024) * 4); S = malloc(sizeof(seg) * 1000000); TB = aligned_alloc(64, sizeof(struct tables) * 3000); zmash_detect_cpu();
	printf("%-9s %6s | cycles per record: %6s", "file", "rec/KB", "whole"); for (int w = 0; w < 6; w++) printf(" %6s", names[w]); printf("\n");
	for (int f = 2; f < c; f++) {
		FILE *fp = fopen(v[f], "rb"); fseek(fp, 0, SEEK_END); size_t n = ftell(fp); rewind(fp); u8 *in = malloc(n + 64), *z = calloc(n + n / 8 + 4096, 1), *o = malloc(n + 4096); fread(in, 1, n, fp); fclose(fp);
		z_stream zs = { 0 }; deflateInit2(&zs, atoi(v[1]), 8, -15, 8, 0); zs.next_in = in; zs.avail_in = n; zs.next_out = z; zs.avail_out = n + n / 8 + 4000; deflate(&zs, Z_FINISH); size_t zn = zs.total_out, m; deflateEnd(&zs);
		nr = ns = nb = 0; zmash_decompressor *d = zmash_decompressor_new(); if (zmash_decompress(d, ZMASH_RAW, z, zn, o, n + 4096, 0, &m) || m != n || memcmp(in, o, n)) return printf("bad\n"), 1;
		direct_tables(); v3_tables(); u8 *o2 = malloc(n + 4096); memcpy(o2, o, n);
		double A = 1e30, D[6] = { 1e30, 1e30, 1e30, 1e30, 1e30, 1e30 }; long na = 0; for (long i = 0; i < ns; i++) if (S[i].out > 40000 && S[i].out < n - 40000) na += S[i].n;
		for (int r = 0; r < 40; r++) { double t = ns_now(); for (long i = 0; i < ns; i++) if (S[i].out > 40000 && S[i].out < n - 40000) { const u32 *rp = RE + S[i].at; int why; REPLAY(TB + S[i].block, &rp, rp + S[i].n, CAPN, o, o + S[i].out, o + n + 4096, &why); } t = ns_now() - t; if (t < A) A = t;
			for (int w = 0; w < 6; w++) { t = ns_now(); for (long i = 0; i < ns; i++) if (S[i].out > 40000 && S[i].out < n - 40000) { const seg *g = S + i; if (!g->n) continue; u8 *w0 = o2 + g->out, *w1 = w0;
#if ARCH_X86
				if (w == 0) w1 = direct(TB + g->block, PX + g->block * 512, RE + g->at, RE + g->at + g->n, CAPN, w0);
				if (w == 1) w1 = direct64(TB + g->block, PX + g->block * 512, RE + g->at, RE + g->at + g->n, CAPN, w0);
				if (w == 4) w1 = v3avx2(NX + g->block * 512, RE + g->at, g->n, CAPN, w0);
#ifdef USE512
				if (w == 5) w1 = v3avx512(TB + g->block, NX + g->block * 512, RE + g->at, g->n, CAPN, w0);
#endif
#else
				if (w == 4) w1 = v3neon(RE + g->at, g->n, CAPN, w0);
#endif
				if (w == 2) w1 = e64_32(E64 + g->at, RE + CAPN + g->at, XX + g->at, g->n, w0);
				if (w == 3) w1 = e64_64(E64 + g->at, RE + CAPN + g->at, XX + g->at, g->n, w0);
				if (!r) memcpy(w1, in + (w1 - o2), 200);	/* it may write too far */
				if (!r && w1 != w0 && w1 != w0 + g->size) return printf("%s: wrong size %d, segment %ld: %ld instead of %ld, %ld records\n", v[f], w, i, (long)(w1 - w0), (long)g->size, g->n), 1; }
				t = ns_now() - t; if (t < D[w]) D[w] = t; if (!r && memcmp(o2, in, n)) return printf("%s: wrong output %d\n", v[f], w), 1; } }
		printf("%-9.9s %6.1f |                    %6.2f", strrchr(v[f], '/') + 1, 1024. * nr / n, A * ghz / na); for (int w = 0; w < 6; w++) printf(" %6.2f", D[w] * ghz / na); printf("\n"); fflush(stdout);
		free(in); free(z); free(o); free(o2); zmash_decompressor_free(d);
	}
}
