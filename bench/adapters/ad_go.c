#include "../library.h"
#include "libkp.h"
static void *c_new(int l, int f, size_t h) { int *p; (void)h; if (f != R_RAW) return NULL; p = malloc(sizeof *p); *p = l; return p; }
static size_t c_run(void *p, const uint8_t *i, size_t n, uint8_t *o, size_t cap) { return KpCompress(*(int *)p, (void *)i, n, o, cap); }
static size_t c_once(int l, int f, const uint8_t *i, size_t n, uint8_t *o, size_t cap) { (void)f; return KpCompressOnce(l, (void *)i, n, o, cap); }
static void *d_new(int f) { return f == R_RAW ? malloc(1) : NULL; }
static size_t d_run(void *p, const uint8_t *i, size_t n, uint8_t *o, size_t ol) { (void)p; return KpDecompress((void *)i, n, o, ol); }
static size_t d_once(int f, const uint8_t *i, size_t n, uint8_t *o, size_t ol) { (void)f; return KpDecompressOnce((void *)i, n, o, ol); }
static const int lv[] = { 1, 2, 3, 4, 5, 6, 7, 8, 9, 10 };
static const library R = { "klauspost", VER, lv, 10, 1u, c_new, c_run, free, d_new, d_run, free, 0, 0, 0, 0, c_once, d_once };
const library *library_get(void) { return &R; }
