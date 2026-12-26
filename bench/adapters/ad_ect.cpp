#include "../library.h"
#include "zopfli/zopfli.h"
#include "zopfli/deflate.h"
/* ECT's own Zopfli fork, called the way ECT calls it for gzip and zip files.
 * Level 1 is just zlib there, so it starts at 2. Above 9, the last four digits
 * are the iterations, and those before them say how often it splits the blocks
 * again: 10060 = 60 iterations and a second round of splitting. From 61 and 91
 * iterations on, it also tries harder in other ways. 20100 is the strongest one
 * here: 30250 takes twice as long for 0.02% less, and there is no end to it. */
struct cc { ZopfliOptions o; };
static void *c_new(int level, int fmt, size_t) { if (fmt != R_RAW) return NULL; cc *c = (cc *)calloc(1, sizeof *c); ZopfliInitOptions(&c->o, (unsigned)level, 0, 0); return c; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = (cc *)p; unsigned char bp = 0, *o = NULL; size_t on = 0;
	ZopfliDeflate(&c->o, 1, in, n, &bp, &o, &on);
	if (on > cap) { free(o); return R_FAIL; }
	memcpy(out, o, on); free(o); return on;
}
static const int lv[] = { 2, 3, 4, 5, 6, 7, 8, 9, 10060, 20100 };
static const library R = { "ect", "0.9.5+", lv, 10, 1u, c_new, c_run, free, 0, 0, 0, 0, 0, 0, 0 };
R_EXPORT const library *library_get(void) { return &R; }
