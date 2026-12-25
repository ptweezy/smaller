/* How cheap can the second half of a lane decoder be? Turns the true records of each block into output.
 *   rp LEVEL FILES...
 * Record from the lanes: [5:0] shift, [7:6] literals, [8] no offset, [25:10] literals or literal and length - 3,
 * [31:26] bits used by the whole step, [63:32] input bits from the offset code on.
 * "prep" (SIMD) makes of it: [15:0] literals, [31:16] offset, [47:32] output bytes, [55:48] literals count, [63] special */
#define N 7
#define main lk_main
#include "lk.c"
#undef main
#if defined(__x86_64__)
#include <immintrin.h>
#define CP32(d, s) _mm256_storeu_si256((void *)(d), _mm256_loadu_si256((const void *)(s)))
#else
#include <arm_neon.h>
#define CP32(d, s) vst1q_u8_x2(d, vld1q_u8_x2(s))
#endif
#define DUMMY 1024
#define UNL(x) __builtin_expect(!!(x), 0)
#define NOINL __attribute__((noinline))
/* offset info: [3:0] code length, [7:4] extra bits, [31:16] base */
static uint32_t OI[1024], OM[1024];
static void oi_build(const dtab *t) {
	for (int i = 0; i < 256; i++) { int n = t->nd[i], s = t->sd[i]; OI[i] = !n || n > 8 ? 0 : (uint32_t)n | (uint32_t)T_dext[s] << 4 | (uint32_t)T_dbase[s] << 16; }
	for (int i = 256; i < 1024; i++) OI[i] = (uint32_t)DUMMY << 16;
	for (int i = 0; i < 1024; i++) OM[i] = (1u << (OI[i] >> 4 & 15)) - 1;
}
static uint64_t nspecial;
static NOINL void prep_scalar(const uint64_t *r, uint64_t *o, long n) {
	for (long i = 0; i < n; i++) {
		uint32_t e = (uint32_t)r[i], c = (uint32_t)(r[i] >> 32), ix = (e & 0x300) | (uint8_t)c, d = OI[ix], off = (d >> 16) + ((c >> (d & 15)) & OM[ix]);
		uint32_t nl = e >> 6 & 3, len = e & NOOFF ? 0 : 3 + (e >> 18 & 255);
		uint64_t sp = len > 32 || len > off || nl == 3 || (nl == 0 && !len) || !d;
		o[i] = (uint16_t)(e >> 10) | (uint64_t)off << 16 | (uint64_t)(nl + len) << 32 | (uint64_t)nl << 48 | sp << 63;
	}
}
#if defined(__x86_64__)
static NOINL void prep_simd(const uint64_t *r, uint64_t *o, long n) {
	const __m256i k3 = _mm256_set1_epi32(3), kff = _mm256_set1_epi32(255), k300 = _mm256_set1_epi32(0x300), kn = _mm256_set1_epi32(0x100);
	const __m256i k15 = _mm256_set1_epi32(15), k32 = _mm256_set1_epi32(32), one = _mm256_set1_epi32(-1), zero = _mm256_setzero_si256();
	for (long i = 0; i < n; i += 8) {
		__m256 a = _mm256_loadu_ps((const float *)(r + i)), b = _mm256_loadu_ps((const float *)(r + i + 4));
		__m256i e = _mm256_castps_si256(_mm256_shuffle_ps(a, b, 0x88)), c = _mm256_castps_si256(_mm256_shuffle_ps(a, b, 0xDD));
		__m256i ix = _mm256_or_si256(_mm256_and_si256(e, k300), _mm256_and_si256(c, kff));
		__m256i d = _mm256_mask_i32gather_epi32(zero, (const int *)OI, ix, one, 4);
		__m256i ext = _mm256_andnot_si256(_mm256_sllv_epi32(one, _mm256_and_si256(_mm256_srli_epi32(d, 4), k15)), _mm256_srlv_epi32(c, _mm256_and_si256(d, k15)));
		__m256i off = _mm256_add_epi32(_mm256_srli_epi32(d, 16), ext);
		__m256i nl = _mm256_and_si256(_mm256_srli_epi32(e, 6), k3), no = _mm256_cmpeq_epi32(_mm256_and_si256(e, kn), kn);
		__m256i len = _mm256_andnot_si256(no, _mm256_add_epi32(_mm256_and_si256(_mm256_srli_epi32(e, 18), kff), k3));
		__m256i s1 = _mm256_or_si256(_mm256_cmpgt_epi32(len, off), _mm256_cmpgt_epi32(len, k32));
		__m256i s2 = _mm256_or_si256(_mm256_cmpeq_epi32(nl, k3), _mm256_or_si256(_mm256_cmpeq_epi32(_mm256_or_si256(nl, len), zero), _mm256_cmpeq_epi32(d, zero)));
		__m256i lo = _mm256_blend_epi16(_mm256_srli_epi32(e, 10), _mm256_slli_epi32(off, 16), 0xAA);
		__m256i hi = _mm256_or_si256(_mm256_or_si256(_mm256_add_epi32(nl, len), _mm256_slli_epi32(nl, 16)), _mm256_slli_epi32(_mm256_or_si256(s1, s2), 31));
		_mm256_storeu_si256((void *)(o + i), _mm256_unpacklo_epi32(lo, hi)); _mm256_storeu_si256((void *)(o + i + 4), _mm256_unpackhi_epi32(lo, hi));
	}
}
#else
static NOINL void prep_simd(const uint64_t *r, uint64_t *o, long n) {
	const uint32x4_t ones = vdupq_n_u32(~0u), k15 = vdupq_n_u32(15);
	for (long i = 0; i < n; i += 4) {
		uint32x4x2_t v = vld2q_u32((const uint32_t *)(r + i)); uint32x4_t e = v.val[0], c = v.val[1];
		uint32x4_t ix = vorrq_u32(vandq_u32(e, vdupq_n_u32(0x300)), vandq_u32(c, vdupq_n_u32(255)));
		uint64_t i0 = vgetq_lane_u64(vreinterpretq_u64_u32(ix), 0), i1 = vgetq_lane_u64(vreinterpretq_u64_u32(ix), 1);
		uint32x4_t d = vcombine_u32(vld1_lane_u32(OI + (i0 >> 32), vld1_dup_u32(OI + (uint32_t)i0), 1), vld1_lane_u32(OI + (i1 >> 32), vld1_dup_u32(OI + (uint32_t)i1), 1));
		uint32x4_t ext = vbicq_u32(vshlq_u32(c, vnegq_s32(vreinterpretq_s32_u32(vandq_u32(d, k15)))), vshlq_u32(ones, vreinterpretq_s32_u32(vandq_u32(vshrq_n_u32(d, 4), k15))));
		uint32x4_t off = vaddq_u32(vshrq_n_u32(d, 16), ext), nl = vandq_u32(vshrq_n_u32(e, 6), vdupq_n_u32(3)), no = vtstq_u32(e, vdupq_n_u32(0x100));
		uint32x4_t len = vbicq_u32(vaddq_u32(vandq_u32(vshrq_n_u32(e, 18), vdupq_n_u32(255)), vdupq_n_u32(3)), no);
		uint32x4_t sp = vorrq_u32(vorrq_u32(vcgtq_u32(len, off), vcgtq_u32(len, vdupq_n_u32(32))), vorrq_u32(vceqq_u32(nl, vdupq_n_u32(3)), vorrq_u32(vceqzq_u32(vorrq_u32(nl, len)), vceqzq_u32(d))));
		uint32x4x2_t w; w.val[0] = vsliq_n_u32(vandq_u32(vshrq_n_u32(e, 10), vdupq_n_u32(0xFFFF)), off, 16);
		w.val[1] = vsliq_n_u32(vsliq_n_u32(vaddq_u32(nl, len), nl, 16), sp, 31);
		vst2q_u32((uint32_t *)(o + i), w);
	}
}
#endif
static uint8_t rep[33][32] __attribute__((aligned(64)));
/* long or overlapping matches */
static NOINL uint8_t *special(uint64_t x, uint64_t r, uint8_t *o) {
	unsigned nl = x >> 48 & 3, d = (uint16_t)(x >> 16), len = 3 + ((uint32_t)r >> 18 & 255); nspecial++;
	uint16_t w = (uint16_t)x; memcpy(o, &w, 2); o += nl; uint8_t *end = o + len; const uint8_t *f = o - d;
	if (d >= 32) { CP32(o, f); CP32(o + 32, f + 32); if (len > 64) { o += 64; f += 64; do { CP32(o, f); o += 32; f += 32; } while (o < end); } return end; }
#if defined(__x86_64__)
	__m256i v; if (d <= 16) v = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_loadu_si128((const void *)f)), _mm256_load_si256((const void *)rep[d]));
	else { uint8_t b[64]; memcpy(b, f, d); memcpy(b + d, f, 32); v = _mm256_loadu_si256((const void *)b); }
	size_t sp = 32 - 32 % d; do { _mm256_storeu_si256((void *)o, v); o += sp; } while (o < end);
#else
	uint8x16x2_t v, s = vld1q_u8_x2(f); v.val[0] = vqtbl2q_u8(s, vld1q_u8(rep[d])); v.val[1] = vqtbl2q_u8(s, vld1q_u8(rep[d] + 16));
	size_t sp = 32 - 32 % d; do { vst1q_u8_x2(o, v); o += sp; } while (o < end);
#endif
	return end;
}
static NOINL uint8_t *replay(const uint64_t *p, const uint64_t *r, long n, uint8_t *o) {
	const uint64_t *e = p + n, *p0 = p;
	do {
		uint64_t x = *p++; if (UNL((int64_t)x < 0)) { o = special(x, r[p - p0 - 1], o); continue; }
		uint16_t w = (uint16_t)x; memcpy(o, &w, 2); uint8_t *q = o + (x >> 48); CP32(q, q - (uint16_t)(x >> 16)); o += (uint16_t)(x >> 32);
	} while (p < e);
	return o;
}
int main(int c, char **v) {
	double ghz = core_ghz(), TR = 0, T1 = 0, T2 = 0, T3 = 0; int level = atoi(v[1]); static uint64_t rec[65536 + 64], pr[1024 + 64];
	for (int d = 1; d <= 32; d++) for (int i = 0; i < 32; i++) rep[d][i] = (uint8_t)(i % d);
	printf("%-9s %9s %9s %9s | special%%\n", "cyc/rec", "prep-c", "prep-simd", "replay");
	for (int f = 2; f < c; f++) {
		size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 131072, 1), *out = calloc(n + 262144, 1), *o0 = out + 65536; toks T; z_stream zs = { 0 };
		deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000);
		deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs); if (T_inflate(z, zn, &T)) return 1;
		static dtab t; double b1 = 0, b2 = 0, b3 = 0, recs = 0, spec = 0; uint8_t *o = o0;
		for (size_t b = 0; b < T.nb; b++) {
			dt_build(&t, T.b[b].ll, T.b[b].dl); oi_build(&t); uint64_t p = T.b[b].data_bit; long k = 0;
			while (p < T.b[b].end_bit) {
				uint64_t w = rd(z + (p >> 3)) >> (p & 7); uint32_t e = t.L[w & ((1u << LB) - 1)], x; uint64_t q = w >> (e & 63);
				if (__builtin_add_overflow(e, t.D[(e & 0x300) | (uint8_t)q], &x)) { uint64_t r; p = fix(&t, z, p, &r); x = (uint32_t)r; q = r >> 32; } else p += x >> 26;
				rec[k++] = q << 32 | x;
			}
			/* only what the plain path can handle is timed; the rest is replaced by a literal */
			for (long i = 0; i < k; i++) { uint32_t e = (uint32_t)rec[i]; int nl = e >> 6 & 3; if (nl == 3 || (!nl && (e & NOOFF)) || !OI[(e & 0x300) | (uint8_t)(rec[i] >> 32)]) rec[i] = 63u | 1u << 6 | NOOFF | 65u << 10 | 8u << 26; }
			double x1 = 1e30, x2 = 1e30, x3 = 1e30; uint8_t *oo = 0;
			for (int rr = 0; rr < 15; rr++) { double a = 0, bb = 0, cc = 0; oo = o; nspecial = 0;
				for (long i = 0; i < k; i += 512) { long m = k - i < 512 ? k - i : 512; double t0 = ns_now(); prep_scalar(rec + i, pr, m); double t1 = ns_now(); prep_simd(rec + i, pr, m); double t2 = ns_now(); oo = replay(pr, rec + i, m, oo); double t3 = ns_now(); a += t1 - t0; bb += t2 - t1; cc += t3 - t2; }
				if (a < x1) x1 = a; if (bb < x2) x2 = bb; if (cc < x3) x3 = cc; }
			b1 += x1; b2 += x2; b3 += x3; recs += (double)k; spec += (double)nspecial; o = oo;
			if ((size_t)(o - o0) > n + 60000) { printf("too long\n"); return 1; }
		}
		printf("%-9.9s %9.2f %9.2f %9.2f | %.2f\n", strrchr(v[f], '/') + 1, b1 * ghz / recs, b2 * ghz / recs, b3 * ghz / recs, 100 * spec / recs); TR += recs; T1 += b1; T2 += b2; T3 += b3;
	}
	printf("%-9s %9.2f %9.2f %9.2f\n", "ALL", T1 * ghz / TR, T2 * ghz / TR, T3 * ghz / TR); return 0;
}
