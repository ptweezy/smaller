#include "../library.h"
#include "libdeflate.h"
#ifndef RNAME
#define RNAME "libdeflate"
#endif
typedef struct { struct libdeflate_compressor *c; int fmt; } cc;
typedef struct { struct libdeflate_decompressor *d; int fmt; } dc;
static void *c_new(int level, int fmt, size_t hint) { cc *c = malloc(sizeof *c); (void)hint; c->c = libdeflate_alloc_compressor(level); c->fmt = fmt; if (c->c) return c; free(c); return NULL; }
static void c_free(void *p) { cc *c = p; libdeflate_free_compressor(c->c); free(c); }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc *c = p;
	if (c->fmt == R_RAW) return libdeflate_deflate_compress(c->c, in, n, out, cap);
	if (c->fmt == R_ZLIB) return libdeflate_zlib_compress(c->c, in, n, out, cap);
	return libdeflate_gzip_compress(c->c, in, n, out, cap);
}
static size_t c_once(int level, int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t cap) {
	cc c = { libdeflate_alloc_compressor(level), fmt }; size_t r = c.c ? c_run(&c, in, n, out, cap) : R_FAIL;
	libdeflate_free_compressor(c.c); return r;
}
static void *d_new(int fmt) { dc *d = malloc(sizeof *d); d->d = libdeflate_alloc_decompressor(); d->fmt = fmt; return d; }
static void d_free(void *p) { dc *d = p; libdeflate_free_decompressor(d->d); free(d); }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc *d = p; enum libdeflate_result r;
	if (d->fmt == R_RAW) r = libdeflate_deflate_decompress(d->d, in, n, out, outlen, NULL);
	else if (d->fmt == R_ZLIB) r = libdeflate_zlib_decompress(d->d, in, n, out, outlen, NULL);
	else r = libdeflate_gzip_decompress(d->d, in, n, out, outlen, NULL);
	return r == LIBDEFLATE_SUCCESS ? outlen : R_FAIL;
}
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	dc d = { libdeflate_alloc_decompressor(), fmt }; size_t r = d.d ? d_run(&d, in, n, out, outlen) : R_FAIL;
	libdeflate_free_decompressor(d.d); return r;
}
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { return libdeflate_crc32(c, p, n); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { return libdeflate_adler32(c, p, n); }
static const int lv[] = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12 };
static const library R = { RNAME, LIBDEFLATE_VERSION_STRING, lv, 12, R_ALLFMT, c_new, c_run, c_free, d_new, d_run, d_free, 0, 0, crc, adl, c_once, d_once };
const library *library_get(void) { return &R; }
