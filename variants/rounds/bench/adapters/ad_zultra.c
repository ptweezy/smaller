#include "../library.h"
#include "libzultra.h"
#include "frame.h"
static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap) { size_t r = zultra_memory_compress(in, n, out, cap, (unsigned)*(int *)p, 0); return r ? r : R_FAIL; }
static void *c_new(int level, int fmt, size_t hint) { int *p = malloc(sizeof *p); (void)level; (void)hint; *p = fmt == R_RAW ? 0 : fmt == R_ZLIB ? ZULTRA_FLAG_ZLIB_FRAMING : ZULTRA_FLAG_GZIP_FRAMING; return p; }
static const int lv[] = { 1 };
static const library R = { "zultra", "1.x", lv, 1, R_ALLFMT, c_new, c_run, free, 0, 0, 0, 0, 0, 0, 0 };
const library *library_get(void) { return &R; }
