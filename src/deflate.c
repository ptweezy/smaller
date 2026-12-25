#include "checksum.h"

struct zmash_compressor {
	int level;
};

zmash_compressor *zmash_compressor_new(int level)
{
	zmash_compressor *c;

	if (level < ZMASH_MIN_LEVEL || level > ZMASH_MAX_LEVEL)
		return NULL;
	c = malloc(sizeof(*c));
	if (c)
		c->level = level;
	return c;
}

void zmash_compressor_free(zmash_compressor *c)
{
	free(c);
}

#define STORED_MAX 65535

static size_t stored_bound(size_t n)
{
	return n + 5 * (n / STORED_MAX + (n % STORED_MAX != 0 || !n));
}

static size_t compress_stored(const u8 *in, size_t n, u8 *out, size_t size)
{
	u8 *start = out;

	if (size < stored_bound(n))
		return 0;
	do {
		size_t len = MIN(n, STORED_MAX);
		n -= len;
		*out = !n;
		store16(out + 1, (u16)len);
		store16(out + 3, (u16)~len);
		if (len)
			memcpy(out + 5, in, len);
		in += len;
		out += 5 + len;
	} while (n);
	return (size_t)(out - start);
}

size_t zmash_compress_bound(zmash_format format, size_t in_size)
{
	return stored_bound(in_size) + (format == ZMASH_GZIP ? GZIP_OVERHEAD : format == ZMASH_ZLIB ? ZLIB_OVERHEAD : 0);
}

size_t zmash_compress(zmash_compressor *c, zmash_format format, const void *in, size_t in_size, void *out,
		      size_t out_size)
{
	u8 *p = out;
	size_t head = format == ZMASH_GZIP ? 10 : format == ZMASH_ZLIB ? 2 : 0;
	size_t tail = format == ZMASH_GZIP ? 8 : format == ZMASH_ZLIB ? 4 : 0;
	size_t n;

	if (out_size < head + tail)
		return 0;
	if (format == ZMASH_GZIP) {
		static const u8 header[10] = { 0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 255 };
		memcpy(p, header, 10);
	} else if (format == ZMASH_ZLIB) {
		p[0] = 0x78;
		p[1] = c->level < 2 ? 0x01 : c->level < 6 ? 0x5e : c->level == 6 ? 0x9c : 0xda;
	}
	n = compress_stored(in, in_size, p + head, out_size - head - tail);
	if (!n)
		return 0;
	p += head + n;
	if (format == ZMASH_GZIP) {
		store32(p, zmash_crc32(0, in, in_size));
		store32(p + 4, (u32)in_size);
	} else if (format == ZMASH_ZLIB) {
		store32be(p, zmash_adler32(1, in, in_size));
	}
	return head + n + tail;
}
