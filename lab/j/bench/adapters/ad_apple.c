/* Apple's libcompression: raw deflate at one fixed level. */
#include "../library.h"
#include <compression.h>
static void *c_new(int level, int fmt, size_t hint) { (void)level; (void)hint; return fmt == R_RAW ? malloc(compression_encode_scratch_buffer_size(COMPRESSION_ZLIB)) : NULL; }
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { size_t r = compression_encode_buffer(out, cap, in, n, p, COMPRESSION_ZLIB); return r ? r : R_FAIL; }
static void *d_new(int fmt) { return fmt == R_RAW ? malloc(compression_decode_scratch_buffer_size(COMPRESSION_ZLIB)) : NULL; }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { return compression_decode_buffer(out, outlen, in, n, p, COMPRESSION_ZLIB); }
static const int lv[] = { 5 };
static const library R = { "apple", "system", lv, 1, 1u, c_new, c_run, free, d_new, d_run, free, 0, 0, 0, 0 };
const library *library_get(void) { return &R; }
