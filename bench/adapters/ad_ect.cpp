#include "../library.h"
#include "zopfli/zopfli.h"
#include "zopfli/deflate.h"
/* ECT's own Zopfli fork, called the way ECT calls it for gzip and zip files.
 * Level 1 is just zlib there, so it starts at 2. 10060 = 60 iterations with
 * a second round of block splitting. */
struct cc { ZopfliOptions o; };
static void *c_new(int level, int fmt, size_t) { if (fmt != R_RAW) return NULL; cc *c = (cc *)calloc(1, sizeof *c); ZopfliInitOptions(&c->o, (unsigned)level, 0, 0); return c; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = (cc *)p; unsigned char bp = 0, *o = NULL; size_t on = 0;
	ZopfliDeflate(&c->o, 1, in, n, &bp, &o, &on);
	if (on > cap) { free(o); return R_FAIL; }
	memcpy(out, o, on); free(o); return on;
}
static const int lv[] = { 2, 3, 4, 5, 6, 7, 8, 9, 10060 };
static const library R = { "ect", "0.9.5+", lv, 9, 1u, c_new, c_run, free, 0, 0, 0, 0, 0, 0, 0 };
extern "C" const library *library_get(void) { return &R; }
