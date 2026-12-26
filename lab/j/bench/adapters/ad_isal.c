#include "../library.h"
#include "igzip_lib.h"
#include "crc.h"
#ifndef RNAME
#define RNAME "isa-l"
#endif
typedef struct { struct isal_zstream s; uint8_t *lb; uint32_t lbs; int level, fmt; } cc;
typedef struct { struct inflate_state s; int fmt; } dc;
static const int cf[] = { IGZIP_DEFLATE, IGZIP_ZLIB, IGZIP_GZIP };
static const int df[] = { ISAL_DEFLATE, ISAL_ZLIB, ISAL_GZIP };
/* Level 10 is level 0 with the static codes of RFC 1951 instead of ISA-L's own. It isn't in the list below: nobody would
 * choose it for its speed or size, but such streams exist, and decoders have to read them. */
enum { STATIC = 10 };
/* The size of the level buffer. Up to 8 KB, the small one gives the same output: a symbol takes 4 bytes there, and there is
 * room for 16384. */
static uint32_t buffer_size(int level, size_t n) {
	static const uint32_t small[] = { ISAL_DEF_LVL0_SMALL, ISAL_DEF_LVL1_SMALL, ISAL_DEF_LVL2_SMALL, ISAL_DEF_LVL3_SMALL },
		usual[] = { ISAL_DEF_LVL0_DEFAULT, ISAL_DEF_LVL1_DEFAULT, ISAL_DEF_LVL2_DEFAULT, ISAL_DEF_LVL3_DEFAULT };
	return (n <= 8192 ? small : usual)[level % STATIC];
}
/* Nothing has to be cleared here: the library's init functions set all that has to be set. */
static void *c_new(int level, int fmt, size_t hint) {
	cc *c = malloc(sizeof *c);
	c->level = level < 0 ? 0 : level; c->fmt = fmt; c->lbs = buffer_size(c->level, hint ? hint : SIZE_MAX);
	c->lb = c->lbs ? aligned_alloc(64, (c->lbs + 63) & ~63u) : NULL;
	return c;
}
static void c_free(void *p) { cc *c = p; free(c->lb); free(c); }
static void setup(cc *c, int stateless) {
	if (stateless) isal_deflate_stateless_init(&c->s); else isal_deflate_init(&c->s);
	if (c->level == STATIC) isal_deflate_set_hufftables(&c->s, NULL, IGZIP_HUFFTABLE_STATIC);
	c->s.level = c->level % STATIC; c->s.level_buf = c->lb; c->s.level_buf_size = c->lbs; c->s.gzip_flag = cf[c->fmt];
}
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = p; setup(c, 1);
	c->s.next_in = (uint8_t *)in; c->s.avail_in = (uint32_t)n; c->s.next_out = out; c->s.avail_out = (uint32_t)cap;
	c->s.end_of_stream = 1; c->s.flush = NO_FLUSH;
	return isal_deflate_stateless(&c->s) == COMP_OK && !c->s.avail_in ? c->s.total_out : R_FAIL;
}
/* With everything on the stack, as in the library's example. For small inputs, level 1 has enough room in the structure. */
static size_t c_once(int level, int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc c; c.level = level; c.fmt = fmt; c.lbs = level == 1 && n <= 8192 ? 0 : buffer_size(level, n);
	uint8_t lb[c.lbs + 1]; c.lb = c.lbs ? lb : NULL;
	return c_run(&c, in, n, out, cap);
}
static size_t cs_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t cap, size_t oc) {
	cc *c = p; size_t ip = 0, op = 0; setup(c, 0);
	c->s.avail_in = 0; c->s.avail_out = 0; c->s.next_out = out; c->s.flush = NO_FLUSH;
	if (!oc) { /* messages */
		c->s.avail_out = (uint32_t)cap; c->s.flush = SYNC_FLUSH; c->s.end_of_stream = 0;
		for (; ip < n; ip += ic) {
			c->s.next_in = (uint8_t *)(in + ip); c->s.avail_in = (uint32_t)R_MIN(ic, n - ip);
			if (isal_deflate(&c->s) != COMP_OK || c->s.avail_in) return R_FAIL;
		}
		c->s.end_of_stream = 1; c->s.flush = NO_FLUSH;
		return isal_deflate(&c->s) == COMP_OK && c->s.internal_state.state == ZSTATE_END ? cap - c->s.avail_out : R_FAIL;
	}
	do {
		if (!c->s.avail_in && ip < n) { size_t k = R_MIN(ic, n - ip); c->s.next_in = (uint8_t *)(in + ip); c->s.avail_in = (uint32_t)k; ip += k; }
		if (!c->s.avail_out) { size_t k = R_MIN(oc, cap - op); if (!k) return R_FAIL; c->s.next_out = out + op; c->s.avail_out = (uint32_t)k; op += k; }
		c->s.end_of_stream = ip == n;
		if (isal_deflate(&c->s) != COMP_OK) return R_FAIL;
	} while (c->s.internal_state.state != ZSTATE_END);
	return op - c->s.avail_out;
}
static void *d_new(int fmt) { dc *d = malloc(sizeof *d); d->fmt = fmt; return d; }
static void d_free(void *p) { free(p); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc *d = p; isal_inflate_init(&d->s); d->s.crc_flag = df[d->fmt];
	d->s.next_in = (uint8_t *)in; d->s.avail_in = (uint32_t)n; d->s.next_out = out; d->s.avail_out = (uint32_t)outlen;
	return isal_inflate_stateless(&d->s) == ISAL_DECOMP_OK ? d->s.total_out : R_FAIL;
}
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { dc d; d.fmt = fmt; return d_run(&d, in, n, out, outlen); }
static size_t ds_run(void *p, const uint8_t *in, size_t n, size_t ic, uint8_t *out, size_t outlen, size_t oc) {
	dc *d = p; size_t ip = 0, op = 0; isal_inflate_init(&d->s); d->s.crc_flag = df[d->fmt];
	d->s.avail_in = 0; d->s.avail_out = 0; d->s.next_out = out;
	do {
		if (!d->s.avail_in && ip < n) { size_t k = R_MIN(ic, n - ip); d->s.next_in = (uint8_t *)(in + ip); d->s.avail_in = (uint32_t)k; ip += k; }
		if (!d->s.avail_out && op < outlen) { size_t k = R_MIN(oc, outlen - op); d->s.next_out = out + op; d->s.avail_out = (uint32_t)k; op += k; }
		if (isal_inflate(&d->s) != ISAL_DECOMP_OK) return R_FAIL;
	} while (d->s.block_state != ISAL_BLOCK_FINISH && (d->s.avail_in || ip < n || !d->s.avail_out));
	return op - d->s.avail_out;
}
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return crc32_gzip_refl(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return isal_adler32(c, p, n); }
static const int lv[] = { 0, 1, 2, 3 };
static const library R = { RNAME, VER, lv, 4, R_ALLFMT, c_new, c_run, c_free, d_new, d_run, d_free, cs_run, ds_run, crc, adl, c_once, d_once };
const library *library_get(void) { return &R; }
