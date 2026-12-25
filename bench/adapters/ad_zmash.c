#include "../library.h"
#include "zmash.h"
#ifndef RNAME
#define RNAME "zmash"
#endif
#ifdef NO_STREAMS /* an older version */
typedef struct { zmash_compressor *c; int fmt; } cc;
#else
typedef struct { zmash_compressor *c; zmash_stream_compressor *s; int fmt, level; } cc;
#endif
typedef struct { zmash_decompressor *d; int fmt; } dc;
#ifdef NO_STREAMS
#define cs_run 0
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->c = zmash_compressor_new(level); c->fmt = fmt; if (c->c) return c; free(c); return NULL; }
static void c_free(void *p) { cc *c = p; zmash_compressor_free(c->c); free(c); }
#else
static void *c_new(int level, int fmt, size_t hint) { cc *c = calloc(1, sizeof *c); (void)hint; c->c = zmash_compressor_new(level); c->fmt = fmt; c->level = level; if (c->c) return c; free(c); return NULL; }
static void c_free(void *p) { cc *c = p; zmash_compressor_free(c->c); zmash_stream_compressor_free(c->s); free(c); }
static size_t cs_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t cap, size_t oc) {
	cc *c = p; size_t ip = 0, op = 0, ni = 0, no = 0, used, made; zmash_status s = ZMASH_NEEDS_INPUT;
	if (c->s) zmash_stream_compressor_reset(c->s, (zmash_format)c->fmt, NULL, 0);
	else if (!(c->s = zmash_stream_compressor_new(c->level, (zmash_format)c->fmt))) return R_FAIL;
	if (!oc) { /* messages */
		for (; ip < n; ip += ic, op += made)
			if (zmash_stream_compress(c->s, in + ip, R_MIN(ic, n - ip), out + op, cap - op, ZMASH_SYNC_FLUSH, &used, &made) != ZMASH_NEEDS_INPUT) return R_FAIL;
		return zmash_stream_compress(c->s, NULL, 0, out + op, cap - op, ZMASH_FINISH, NULL, &made) == ZMASH_DONE ? op + made : R_FAIL;
	}
	do {
		if (!ni) ni = R_MIN(ic, n - ip);
		if (!no && !(no = R_MIN(oc, cap - op))) return R_FAIL;
		s = zmash_stream_compress(c->s, in + ip, ni, out + op, no, ip + ni == n ? ZMASH_FINISH : ZMASH_NO_FLUSH, &used, &made);
		if (s == ZMASH_NO_MEMORY) return R_FAIL;
		ip += used; ni -= used; op += made; no -= made;
	} while (s != ZMASH_DONE);
	return op;
}
#endif
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { cc *c = p; return zmash_compress(c->c, (zmash_format)c->fmt, in, n, out, cap); }
static size_t c_once(int level, int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	zmash_compressor *c = zmash_compressor_new(level); size_t r = c ? zmash_compress(c, (zmash_format)fmt, in, n, out, cap) : R_FAIL;
	zmash_compressor_free(c); return r;
}
static void *d_new(int fmt) { dc *d = malloc(sizeof *d); d->d = zmash_decompressor_new(); d->fmt = fmt; return d; }
static void d_free(void *p) { dc *d = p; zmash_decompressor_free(d->d); free(d); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { dc *d = p; size_t m; return zmash_decompress(d->d, (zmash_format)d->fmt, in, n, out, outlen, NULL, &m) == ZMASH_OK ? m : R_FAIL; }
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc d = { zmash_decompressor_new(), fmt }; size_t r = d.d ? d_run(&d, in, n, out, outlen) : R_FAIL;
	zmash_decompressor_free(d.d); return r;
}
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return zmash_crc32(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return zmash_adler32(c, p, n); }
static const int lv[] = { 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15 };
_Static_assert(ZMASH_MAX_LEVEL < sizeof lv / sizeof *lv, "the list above is too short");
static const library R = { RNAME, ZMASH_VERSION, lv, ZMASH_MAX_LEVEL + 1, R_ALLFMT, c_new, c_run, c_free, d_new, d_run, d_free, cs_run, 0, crc, adl, c_once, d_once };
const library *library_get(void) { return &R; }
