/*
 * zmash - DEFLATE (RFC 1951), zlib (RFC 1950) and gzip (RFC 1952)
 */
#ifndef ZMASH_H
#define ZMASH_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define ZMASH_VERSION "0.1.0"

#ifndef ZMASH_API
#  if defined(__GNUC__)
#    define ZMASH_API __attribute__((visibility("default")))
#  else
#    define ZMASH_API
#  endif
#endif

typedef enum {
	ZMASH_RAW = 0,	/* bare DEFLATE data */
	ZMASH_ZLIB = 1,
	ZMASH_GZIP = 2
} zmash_format;

typedef enum {
	ZMASH_OK = 0,
	ZMASH_BAD_DATA = 1,	/* the input is invalid, its checksum is wrong, or it
				   needs a preset dictionary, which isn't supported */
	ZMASH_TRUNCATED = 2,	/* the input ends before the stream does */
	ZMASH_NO_SPACE = 3,	/* the output buffer is too small */
	ZMASH_NO_MEMORY = 4	/* a decompressor gets what it needs when it first needs it */
} zmash_status;

/*
 * Compression. A compressor can be used for any number of buffers, by one
 * thread at a time.
 */
typedef struct zmash_compressor zmash_compressor;

#define ZMASH_MIN_LEVEL 0
#define ZMASH_MAX_LEVEL 1

/* Returns NULL if the level doesn't exist or memory runs out. */
ZMASH_API zmash_compressor *zmash_compressor_new(int level);
ZMASH_API void zmash_compressor_free(zmash_compressor *c);

/* Returns the compressed size, or 0 if it would be more than out_size. That
 * can't happen if out_size is at least zmash_compress_bound(format, in_size).
 * 'in' and 'out' must not overlap. */
ZMASH_API size_t zmash_compress(zmash_compressor *c, zmash_format format,
				const void *in, size_t in_size, void *out, size_t out_size);
ZMASH_API size_t zmash_compress_bound(zmash_format format, size_t in_size);

/*
 * Decompression. A decompressor can be used for any number of buffers, by one
 * thread at a time.
 */
typedef struct zmash_decompressor zmash_decompressor;

/* Returns NULL if memory runs out. A new one is small and costs next to nothing.
 * It gets about 60 KB when it first needs them. */
ZMASH_API zmash_decompressor *zmash_decompressor_new(void);
ZMASH_API void zmash_decompressor_free(zmash_decompressor *d);

/*
 * Decompresses one stream (for gzip: one member) from the start of 'in'.
 * 'in' and 'out' must not overlap.
 *
 * in_used and out_used may be NULL. On success they are set to the number of
 * bytes read, which can be less than in_size, and written. What is in 'out'
 * behind those can change, too, and after an error, all of it.
 */
ZMASH_API zmash_status zmash_decompress(zmash_decompressor *d, zmash_format format,
					const void *in, size_t in_size, void *out, size_t out_size,
					size_t *in_used, size_t *out_used);

/* Checksums. Start with crc = 0 or adler = 1, and pass the result back in to continue. */
ZMASH_API uint32_t zmash_crc32(uint32_t crc, const void *buf, size_t size);
ZMASH_API uint32_t zmash_adler32(uint32_t adler, const void *buf, size_t size);

#ifdef __cplusplus
}
#endif
#endif
