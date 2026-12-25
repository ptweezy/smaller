#include "../library.h"
#define WUFFS_IMPLEMENTATION
#define WUFFS_CONFIG__STATIC_FUNCTIONS
#define WUFFS_CONFIG__MODULES
#define WUFFS_CONFIG__MODULE__BASE
#define WUFFS_CONFIG__MODULE__DEFLATE
#define WUFFS_CONFIG__MODULE__CRC32
#define WUFFS_CONFIG__MODULE__ADLER32
#include "wuffs-v0.4.c"
static void *d_new(int fmt) { return fmt == R_RAW ? malloc(sizeof(wuffs_deflate__decoder)) : NULL; }
static size_t d_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) {
	wuffs_deflate__decoder *d = p; uint8_t work[WUFFS_DEFLATE__DECODER_WORKBUF_LEN_MAX_INCL_WORST_CASE + 1];
	wuffs_base__status s = wuffs_deflate__decoder__initialize(d, sizeof *d, WUFFS_VERSION, WUFFS_INITIALIZE__LEAVE_INTERNAL_BUFFERS_UNINITIALIZED);
	wuffs_base__io_buffer src = wuffs_base__ptr_u8__reader((uint8_t *)in, n, true), dst = wuffs_base__ptr_u8__writer(out, outlen);
	if (!wuffs_base__status__is_ok(&s)) return R_FAIL;
	s = wuffs_deflate__decoder__transform_io(d, &dst, &src, wuffs_base__make_slice_u8(work, WUFFS_DEFLATE__DECODER_WORKBUF_LEN_MAX_INCL_WORST_CASE));
	return wuffs_base__status__is_ok(&s) ? dst.meta.wi : R_FAIL;
}
static size_t d_once(int fmt, const uint8_t *in, size_t n, uint8_t *out, size_t outlen) { wuffs_deflate__decoder d; (void)fmt; return d_run(&d, in, n, out, outlen); }
static uint32_t crc(uint32_t c, const uint8_t *p, size_t n) { wuffs_crc32__ieee_hasher h; if (c) return 0; wuffs_crc32__ieee_hasher__initialize(&h, sizeof h, WUFFS_VERSION, 0); return wuffs_crc32__ieee_hasher__update_u32(&h, wuffs_base__make_slice_u8((uint8_t *)p, n)); }
static uint32_t adl(uint32_t c, const uint8_t *p, size_t n) { wuffs_adler32__hasher h; if (c != 1) return 0; wuffs_adler32__hasher__initialize(&h, sizeof h, WUFFS_VERSION, 0); return wuffs_adler32__hasher__update_u32(&h, wuffs_base__make_slice_u8((uint8_t *)p, n)); }
static const library R = { "wuffs", "0.4", 0, 0, 1u, 0, 0, 0, d_new, d_run, free, 0, 0, crc, adl, 0, d_once };
const library *library_get(void) { return &R; }
