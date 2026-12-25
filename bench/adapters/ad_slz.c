#include "../library.h"
#include "slz.h"
/* libslz has levels 0-15 in its API but they select only a few behaviours;
 * 1 is the usual one, 2 adds the trained text tree. */
typedef struct { int level, fmt; } cc;
static const int fm[] = { SLZ_FMT_DEFLATE, SLZ_FMT_ZLIB, SLZ_FMT_GZIP };
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->level = level; c->fmt = fmt; return c; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = p; struct slz_stream s; long r; if (cap < n + SLZ_MAX_OVERHEAD(n) + 32) return R_FAIL;
	slz_init(&s, c->level, fm[c->fmt]); if (c->level > 1) slz_set_content_type(&s, SLZ_CT_TEXT);
	r = slz_encode(&s, out, in, (long)n, 0); return (size_t)(r + slz_finish(&s, out + r));
}
static size_t cs_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t cap, size_t oc) {
	cc *c = p; struct slz_stream s; size_t r = 0, i; (void)cap; (void)oc;
	slz_init(&s, c->level, fm[c->fmt]); if (c->level > 1) slz_set_content_type(&s, SLZ_CT_TEXT);
	for (i = 0; i < n; i += ic) { size_t k = R_MIN(ic, n - i); r += (size_t)slz_encode(&s, out + r, in + i, (long)k, i + k < n); }
	return r + (size_t)slz_finish(&s, out + r);
}
typedef struct { struct uslz_stream s; int fmt; } dc;
static void *d_new(int fmt) { dc *d = malloc(sizeof *d); d->fmt = fmt; return d; }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc *d = p; unsigned char *dp = out; long ds = 0, used = 0; uint32_t cr = 0;
	uslz_init_fmt(&d->s, out, (long)outlen, fm[d->fmt]);
	return uslz_decode(&d->s, in, (long)n, &dp, &ds, &used, &cr) == USLZ_DECODE_SUCCESS ? outlen : R_FAIL;
}
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return slz_crc32_by4(c, p, (int)n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return slz_adler32_block(c, p, (long)n); }
static const int lv[] = { 1, 2 };
static const library R = { "libslz", VER, lv, 2, R_ALLFMT, c_new, c_run, free, d_new, d_run, free, cs_run, 0, crc, adl };
const library *library_get(void) { return &R; }
