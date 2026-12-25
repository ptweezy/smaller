/* Every library with the zlib API: zlib, Cloudflare, Chromium, dougallj,
 * zlib-rs, AOCL, zlib-ng (native API), miniz and the system zlib on macOS. */
#include "../library.h"
#if defined(USE_ZNG)
#include "zlib-ng.h"
#define Z(x) zng_##x
typedef zng_stream zs;
#define VER ZLIBNG_VERSION
#elif defined(USE_MINIZ)
#include "miniz.h"
#define Z(x) mz_##x
typedef mz_stream zs;
#define VER MZ_VERSION
#undef Z_OK
#define Z_OK MZ_OK
#define Z_STREAM_END MZ_STREAM_END
#define Z_BUF_ERROR MZ_BUF_ERROR
#define Z_FINISH MZ_FINISH
#define Z_NO_FLUSH MZ_NO_FLUSH
#define Z_SYNC_FLUSH MZ_SYNC_FLUSH
#define Z_DEFLATED MZ_DEFLATED
#define Z_DEFAULT_STRATEGY MZ_DEFAULT_STRATEGY
#else
#include "zlib.h"
#define Z(x) x
typedef z_stream zs;
#ifndef VER
#define VER ZLIB_VERSION
#endif
#endif
#ifndef LEVELS
#define LEVELS 1, 2, 3, 4, 5, 6, 7, 8, 9
#endif
#ifndef FMTS
#define FMTS R_ALLFMT
#endif
static int wbits(int fmt, int w) { return fmt == R_RAW ? -w : fmt == R_ZLIB ? w : w + 16; }
static void *c_new(int level, int fmt, size_t hint) {
	zs *s = calloc(1, sizeof *s); int w = 15, m = 8;
#ifdef TUNE_SMALL	/* window and hash table sized to the input */
	if (hint && hint <= 16384) { w = 9; while (w < 15 && ((size_t)1 << w) < hint) w++; m = w - 7 < 1 ? 1 : w - 7; }
#endif
	(void)hint;
	if (Z(deflateInit2)(s, level, Z_DEFLATED, wbits(fmt, w), m, Z_DEFAULT_STRATEGY) != Z_OK) { free(s); return NULL; }
	return s;
}
static void c_free(void *p) { Z(deflateEnd)((zs *)p); free(p); }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	zs *s = p; if (s->total_out) Z(deflateReset)(s); /* a new one is ready */
	s->next_in = (void *)in; s->avail_in = (unsigned)n; s->next_out = out; s->avail_out = (unsigned)cap;
	return Z(deflate)(s, Z_FINISH) == Z_STREAM_END ? cap - s->avail_out : R_FAIL;
}
static size_t cs_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t cap, size_t oc) {
	zs *s = p; size_t ip = 0, op = 0; int r; if (s->total_out) Z(deflateReset)(s);
	s->avail_in = 0; s->avail_out = 0; s->next_out = out;
	if (!oc) { /* messages */
		s->avail_out = (unsigned)cap;
		for (; ip < n; ip += ic) {
			s->next_in = (void *)(in + ip); s->avail_in = (unsigned)R_MIN(ic, n - ip);
			if (Z(deflate)(s, Z_SYNC_FLUSH) != Z_OK || s->avail_in) return R_FAIL;
		}
		return Z(deflate)(s, Z_FINISH) == Z_STREAM_END ? cap - s->avail_out : R_FAIL;
	}
	do {
		if (!s->avail_in && ip < n) { size_t k = R_MIN(ic, n - ip); s->next_in = (void *)(in + ip); s->avail_in = (unsigned)k; ip += k; }
		if (!s->avail_out) { size_t k = R_MIN(oc, cap - op); if (!k) return R_FAIL; s->next_out = out + op; s->avail_out = (unsigned)k; op += k; }
		r = Z(deflate)(s, ip == n ? Z_FINISH : Z_NO_FLUSH);
	} while (r == Z_OK || r == Z_BUF_ERROR);
	return r == Z_STREAM_END ? op - s->avail_out : R_FAIL;
}
static void *d_new(int fmt) { zs *s = calloc(1, sizeof *s); if (Z(inflateInit2)(s, wbits(fmt, 15)) != Z_OK) { free(s); return NULL; } return s; }
static void d_free(void *p) { Z(inflateEnd)((zs *)p); free(p); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	zs *s = p; if (s->total_in) Z(inflateReset)(s);
	s->next_in = (void *)in; s->avail_in = (unsigned)n; s->next_out = out; s->avail_out = (unsigned)outlen;
	return Z(inflate)(s, Z_FINISH) == Z_STREAM_END ? outlen - s->avail_out : R_FAIL;
}
static size_t ds_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t outlen, size_t oc) {
	zs *s = p; size_t ip = 0, op = 0; int r; if (s->total_in) Z(inflateReset)(s);
	s->avail_in = 0; s->avail_out = 0; s->next_out = out;
	do {
		if (!s->avail_in && ip < n) { size_t k = R_MIN(ic, n - ip); s->next_in = (void *)(in + ip); s->avail_in = (unsigned)k; ip += k; }
		if (!s->avail_out) { size_t k = R_MIN(oc, outlen - op); s->next_out = out + op; s->avail_out = (unsigned)k; op += k; }
		r = Z(inflate)(s, Z_NO_FLUSH);
	} while (r == Z_OK);
	return r == Z_STREAM_END ? op - s->avail_out : R_FAIL;
}
#ifdef NO_CSUM
#define crc 0
#define adl 0
#else
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return (uint32_t)Z(crc32)(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return (uint32_t)Z(adler32)(c, p, n); }
#endif
static const int lv[] = { LEVELS };
static const library R = { RNAME, VER, lv, sizeof lv / sizeof *lv, FMTS, c_new, c_run, c_free, d_new, d_run, d_free, cs_run, ds_run, crc, adl };
const library *library_get(void) {
#ifndef NO_CSUM
	/* Chromium and AOCL only pick their SIMD checksums once these are called
	 * with a null buffer or a stream has been opened. */
	Z(crc32)(0, 0, 0); Z(adler32)(0, 0, 0);
	R.d_free(R.d_new(R_ZLIB)); R.c_free(R.c_new(6, R_ZLIB, 0));
#endif
	return &R;
}
