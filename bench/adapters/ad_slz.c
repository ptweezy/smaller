#include "../library.h"
#include "slz.h"
/* Levels 1 to 4, and 2 is the default. From 2 on, it chooses between the fixed codes and codes made for text. Its structures
 * keep nothing between calls that would save time, so both directions work without a context. */
typedef struct { int level, fmt; } cc;
static const int fm[] = { SLZ_FMT_DEFLATE, SLZ_FMT_ZLIB, SLZ_FMT_GZIP };
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->level = level; c->fmt = fmt; return c; }
static size_t c_once(int level, int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	struct slz_stream s; long r; if (cap < n + SLZ_MAX_OVERHEAD(n) + 32) return R_FAIL;
	slz_init(&s, level, fm[fmt]); r = slz_encode(&s, out, in, (long)n, 0); return (size_t)(r + slz_finish(&s, out + r));
}
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { cc *c = p; return c_once(c->level, c->fmt, in, n, out, cap); }
static size_t cs_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t cap, size_t oc) {
	cc *c = p; struct slz_stream s; size_t r = 0, i;
	slz_init(&s, c->level, fm[c->fmt]);
	/* Messages: small ones have an encoder of their own, which looks back up to 2 KB into a ring. slz_flush() ends the block and
	 * starts the next one, which takes 10 bits. The others use a sync flush, whose empty stored block makes it about 48 bits, and
	 * then the next message starts with a whole byte. So libslz's messages are 4 to 5 bytes smaller because of this alone. */
	uint8_t ring[oc ? 1 : slz_ring_size + 63]; size_t to_line = -(uintptr_t)ring & 63;
	if (!oc && ic <= 2048) { s.ring = memset(ring + to_line, 0, (size_t)slz_ring_size); slz_set_content_type(&s, SLZ_CT_EVENT); }
	for (i = 0; i < n; i += ic) {
		size_t k = R_MIN(ic, n - i); if (cap - r < k + SLZ_MAX_OVERHEAD(k) + 32) return R_FAIL;
		r += (size_t)slz_encode(&s, out + r, in + i, (long)k, !oc || i + k < n);
		if (!oc) r += (size_t)slz_flush(&s, out + r);
	}
	return r + (size_t)slz_finish(&s, out + r);
}
static void *d_new(int fmt) { return c_new(0, fmt, 0); }
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	struct uslz_stream s; unsigned char *dp = out; long ds = 0, used = 0; uint32_t cr = 0;
	uslz_init_fmt(&s, out, (long)outlen, fm[fmt]);
	return uslz_decode(&s, in, (long)n, &dp, &ds, &used, &cr) == USLZ_DECODE_SUCCESS ? outlen : R_FAIL;
}
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { return d_once(((cc *)p)->fmt, in, n, out, outlen); }
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return slz_crc32_by4(c, p, (int)n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return slz_adler32_block(c, p, (long)n); }
static const int lv[] = { 1, 2, 3, 4 };
static const library R = { "libslz", VER, lv, 4, R_ALLFMT, c_new, c_run, free, d_new, d_run, free, cs_run, 0, crc, adl, c_once, d_once };
const library *library_get(void) { return &R; }
