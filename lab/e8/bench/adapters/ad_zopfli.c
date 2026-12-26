#include "../library.h"
#include "deflate.h"
#include "zopfli.h"
/* The level is the number of iterations. */
typedef struct { ZopfliOptions o; int fmt; } cc;
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; ZopfliInitOptions(&c->o); c->o.numiterations = level; c->fmt = fmt; return c; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = p; unsigned char *o = NULL; size_t on = 0;
	ZopfliCompress(&c->o, c->fmt == R_RAW ? ZOPFLI_FORMAT_DEFLATE : c->fmt == R_ZLIB ? ZOPFLI_FORMAT_ZLIB : ZOPFLI_FORMAT_GZIP, in, n, &o, &on);
	if (on > cap) { free(o); return R_FAIL; }
	memcpy(out, o, on); free(o); return on;
}
static const int lv[] = { 5, 15, 50 };
static const library R = { "zopfli", "1.0.3+", lv, 3, R_ALLFMT, c_new, c_run, free, 0, 0, 0, 0, 0, 0, 0 };
const library *library_get(void) { return &R; }
