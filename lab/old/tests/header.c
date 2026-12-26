/*
 * header.c - uses everything in zmash.h with nothing but what C89 and C++98 have. So every compiler and every version of both
 * languages has to understand it, see ci/systems/compilers.sh. What the functions do is tested by the other programs.
 */
#include "zmash.h"
#include <stdio.h>
#include <string.h>

/* The names of all functions in the header, as ci/systems/functions.sh prints them: F(name). They have to be in the library. */
#ifdef ALL_FUNCTIONS
typedef void (*function)(void);
#  define F(name) (function)name,
static const function functions[] = {
#  include "functions.h"
	0
};
#  undef F
#endif

static const char text[] = "The same, the same, and the same again.";
static unsigned char packed[1000], out[1000];

/* The first 'size' bytes of 'packed' are the text. */
static int is_text(zmash_decompressor *d, zmash_format f, size_t size)
{
	size_t used, written;

	return zmash_decompress(d, f, packed, size, out, sizeof out, &used, &written) == ZMASH_OK
		&& used == size && written == sizeof text && memcmp(out, text, sizeof text) == 0;
}

/* The start of the text goes into our own memory, and the rest comes out of the compressor's. Returns how much that is. */
static size_t in_pieces(zmash_stream_compressor *c, zmash_flush flush)
{
	const void *in = text + 10, *chunk;
	size_t in_size = sizeof text - 10, chunk_size, used, size;
	zmash_status status = zmash_stream_compress(c, text, 10, packed, sizeof packed, flush, &used, &size);

	if (status != ZMASH_NEEDS_INPUT || used != 10 || size > zmash_stream_compress_bound(c, 10))
		return 0;
	while ((status = zmash_stream_compress_chunk(c, &in, &in_size, ZMASH_FINISH, &chunk, &chunk_size)) == ZMASH_NEEDS_OUTPUT) {
		memcpy(packed + size, chunk, chunk_size);
		size += chunk_size;
	}
	return status == ZMASH_DONE ? size : 0;
}

int main(void)
{
	zmash_decompressor *d = zmash_decompressor_new();
	size_t size;
	int level, format, failed = 0;

	for (level = ZMASH_MIN_LEVEL; level <= ZMASH_MAX_LEVEL; level++) {
		zmash_compressor *c = zmash_compressor_new(level);
		zmash_stream_compressor *s = zmash_stream_compressor_new(level, ZMASH_RAW);
		for (format = ZMASH_RAW; format <= ZMASH_GZIP; format++) {
			zmash_format f = (zmash_format)format;
			size = zmash_compress(c, f, text, sizeof text, packed, sizeof packed);
			if (!size || size > zmash_compress_bound(f, sizeof text) || !is_text(d, f, size))
				failed = 1;
			if (zmash_decompress(d, f, packed, size - 1, out, sizeof out, NULL, NULL) != ZMASH_TRUNCATED)
				failed = 1;
			if (zmash_decompress(d, f, packed, size, out, 5, NULL, NULL) != ZMASH_NO_SPACE)
				failed = 1;
			zmash_stream_compressor_reset(s, f, NULL, 0);
			if (!is_text(d, f, in_pieces(s, ZMASH_NO_FLUSH)))
				failed = 1;
			zmash_stream_compressor_reset(s, f, NULL, 0);
			if (!is_text(d, f, in_pieces(s, ZMASH_SYNC_FLUSH)))
				failed = 1;
		}
		zmash_compressor_free(c);
		zmash_stream_compressor_free(s);
	}
	if (zmash_decompress(d, ZMASH_ZLIB, "no", 2, out, sizeof out, NULL, NULL) != ZMASH_BAD_DATA)
		failed = 1;
	zmash_decompressor_free(d);
	zmash_free_unused_memory();

	/* The check values of these two checksums */
	if (zmash_crc32(0, "123456789", 9) != 0xcbf43926UL || zmash_adler32(1, "123456789", 9) != 0x091e01deUL)
		failed = 1;
#ifdef ALL_FUNCTIONS
	for (size = 0; functions[size]; size++)
		;
	if (size + 1 != sizeof functions / sizeof *functions)
		failed = 1;
#endif
	printf("header.c, for version %s: %s\n", ZMASH_VERSION, failed ? "FAILED" : "ok");
	return failed;
}
