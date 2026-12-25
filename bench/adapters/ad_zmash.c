#include "../library.h"
#include "zmash.h"
#ifndef RNAME
#define RNAME "zmash"
#endif
typedef struct { zmash_compressor *c; int fmt; } cc;
typedef struct { zmash_decompressor *d; int fmt; } dc;
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->c = zmash_compressor_new(level); c->fmt = fmt; if (c->c) return c; free(c); return NULL; }
static void c_free(void *p) { cc *c = p; zmash_compressor_free(c->c); free(c); }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { cc *c = p; return zmash_compress(c->c, (zmash_format)c->fmt, in, n, out, cap); }
static void *d_new(int fmt) { dc *d = malloc(sizeof *d); d->d = zmash_decompressor_new(); d->fmt = fmt; return d; }
static void d_free(void *p) { dc *d = p; zmash_decompressor_free(d->d); free(d); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { dc *d = p; size_t m; return zmash_decompress(d->d, (zmash_format)d->fmt, in, n, out, outlen, NULL, &m) == ZMASH_OK ? m : R_FAIL; }
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return zmash_crc32(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return zmash_adler32(c, p, n); }
static const int lv[] = { 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15 };
_Static_assert(ZMASH_MAX_LEVEL < sizeof lv / sizeof *lv, "the list above is too short");
static const library R = { RNAME, ZMASH_VERSION, lv, ZMASH_MAX_LEVEL + 1, R_ALLFMT, c_new, c_run, c_free, d_new, d_run, d_free, 0, 0, crc, adl };
const library *library_get(void) { return &R; }
