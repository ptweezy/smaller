/*
 * Tests the C interface from C, see capi.sh: that the header fits the library, null pointers, and what happens when
 * there is no memory left. Everything else is tested in Rust, also through this interface (LIBRARY in tests/README.md).
 */
#include "zmash.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static int failed;
#define CHECK(x) ((x) ? (void)0 : (void)(failed = 1, printf("line %d: this is wrong: %s\n", __LINE__, #x)))

#ifdef LIMIT_MEMORY
/* The linker's option --wrap=calloc sends the library's calls here. */
void *__real_calloc(size_t n, size_t size);
void *__wrap_calloc(size_t n, size_t size);
static long left = -1;		/* so many allocations until there is no memory left, or -1 */
static long in_use;
void *__wrap_calloc(size_t n, size_t size)
{
	if (!left)
		return NULL;
	if (left > 0)
		left--;
	in_use++;
	return __real_calloc(n, size);
}
void __real_free(void *p);
void __wrap_free(void *p);
void __wrap_free(void *p)
{
	in_use -= p != NULL;
	__real_free(p);
}

static void test_memory(void)
{
	/* A static block with the letter a */
	const unsigned char packed[] = { 0x4b, 4, 0 };
	char out = 0, buffer[100];
	/* The tables that all contexts share come with the first one that needs them, and stay. */
	in_use = 0;
	zmash_compressor *first = zmash_compressor_new(1);
	CHECK(zmash_compress(first, ZMASH_RAW, "a", 1, buffer, 100) == 3 && !memcmp(buffer, packed, 3));
	zmash_compressor_free(first);
	zmash_decompressor *d = zmash_decompressor_new();
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK && out == 'a');
	zmash_decompressor_free(d);
	CHECK(in_use <= 2);
	in_use = 0;
	/* With fewer allocations than needed, the result is NULL, and nothing gets lost. */
	d = NULL;
	out = 0;
	long n;
	for (n = 0; !d; n++) {
		left = n;
		d = zmash_decompressor_new();
		left = -1;
		CHECK(d || !in_use);
	}
	CHECK(n > 1);
	/* It says when there is no memory for what it needs, and gets that when there is. */
	left = 0;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_NO_MEMORY);
	left = -1;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK && out == 'a');
	left = 0;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK);
	left = -1;
	zmash_decompressor_free(d);
	CHECK(!in_use);
	zmash_stream_decompressor *s = NULL;
	for (n = 0; !s; n++) {
		left = n;
		s = zmash_stream_decompressor_new(ZMASH_RAW);
		left = -1;
	}
	CHECK(n > 1);
	/* This one is the same, but after ZMASH_NO_MEMORY, the stream has to start again. */
	left = out = 0;
	CHECK(zmash_stream_decompress(s, NULL, 0, &out, 1, NULL, NULL) == ZMASH_NEEDS_INPUT);
	CHECK(zmash_stream_decompress(s, packed, 3, &out, 1, NULL, NULL) == ZMASH_NO_MEMORY);
	left = -1;
	CHECK(zmash_stream_decompress(s, packed, 3, &out, 1, NULL, NULL) == ZMASH_NO_MEMORY);
	zmash_stream_decompressor_reset(s, ZMASH_RAW, NULL, 0);
	CHECK(zmash_stream_decompress(s, packed, 2, &out, 1, NULL, NULL) == ZMASH_NEEDS_INPUT && out == 'a');
	CHECK(zmash_stream_decompress(s, packed + 2, 1, NULL, 0, NULL, NULL) == ZMASH_DONE);
	zmash_stream_decompressor_free(s);
	CHECK(!in_use);
	for (int level = ZMASH_MIN_LEVEL; level <= ZMASH_MAX_LEVEL; level++) {
		zmash_compressor *c = NULL;
		for (n = 0; !c; n++) {
			left = n;
			c = zmash_compressor_new(level);
			left = -1;
			CHECK(c || !in_use);
		}
		CHECK(n > 1);
		zmash_stream_compressor *s = NULL;
		for (n = 0; !s; n++) {
			left = n;
			s = zmash_stream_compressor_new(level, ZMASH_RAW);
			left = -1;
		}
		CHECK(n > 1);
		/* These say so, too, when there is no memory. A stream has to start again then. In one go, level 0 needs none. */
		const char in[] = "aaaa";
		size_t in_size = 4, out_size;
		const void *rest = in, *chunk;
		left = 0;
		CHECK(!zmash_compress(c, ZMASH_RAW, in, 4, buffer, 100) == (level != 0));
		CHECK(zmash_stream_compress(s, in, 4, buffer, 100, ZMASH_FINISH, NULL, NULL) == ZMASH_NO_MEMORY);
		left = -1;
		CHECK(zmash_compress(c, ZMASH_RAW, in, 4, buffer, 100));
		CHECK(zmash_stream_compress(s, in, 4, buffer, 100, ZMASH_FINISH, NULL, NULL) == ZMASH_NO_MEMORY);
		zmash_stream_compressor_reset(s, ZMASH_RAW, NULL, 0);
		left = 0;
		CHECK(zmash_stream_compress_chunk(s, &rest, &in_size, ZMASH_FINISH, &chunk, &out_size) == ZMASH_NO_MEMORY);
		left = -1;
		zmash_stream_compressor_reset(s, ZMASH_RAW, NULL, 0);
		CHECK(zmash_stream_compress(s, in, 4, buffer, 100, ZMASH_FINISH, NULL, NULL) == ZMASH_DONE);
		zmash_compressor_free(c);
		zmash_stream_compressor_free(s);
		CHECK(!in_use);
	}
}
#else
static void test_memory(void) {}
#endif

static const char text[] = "This is a test. This is only a test. This is a test.";
static const size_t size = sizeof(text);

/* The text in pieces has to become the same n bytes as in one go. */
static void test_stream(int level, zmash_format f, const unsigned char *packed, size_t n)
{
	unsigned char out[300];
	size_t used = 1, written = 1, at = 0, i;
	const void *in = text, *chunk;
	zmash_status status;
	zmash_stream_compressor *s = zmash_stream_compressor_new(level, f);
	CHECK(s);

	/* All at once, and then once more */
	CHECK(zmash_stream_compress_bound(s, size) <= sizeof(out));
	CHECK(zmash_stream_compress(s, text, size, out, sizeof(out), ZMASH_FINISH, &used, &written) == ZMASH_DONE);
	CHECK(used == size && written == n && !memcmp(out, packed, n));
	CHECK(zmash_stream_compress(s, text, size, out, sizeof(out), ZMASH_FINISH, &used, &written) == ZMASH_DONE);
	CHECK(!used && !written);
	used = size;
	CHECK(zmash_stream_compress_chunk(s, &in, &used, ZMASH_FINISH, &chunk, &written) == ZMASH_DONE && in == text && used == size);

	/* Byte by byte, on both sides. Whoever doesn't want to know the sizes passes null pointers. */
	zmash_stream_compressor_reset(s, f, NULL, 0);
	for (i = 0; i < size; i++)
		CHECK(zmash_stream_compress(s, text + i, 1, NULL, 0, ZMASH_NO_FLUSH, NULL, NULL) == ZMASH_NEEDS_INPUT);
	while (zmash_stream_compress(s, NULL, 0, out + at, 1, ZMASH_FINISH, NULL, &written) == ZMASH_NEEDS_OUTPUT)
		at += written;
	CHECK(at + written == n && !memcmp(out, packed, n));

	/* Without copies, and with a flush */
	zmash_stream_compressor_reset(s, f, NULL, 0);
	used = size;
	for (at = 0; (status = zmash_stream_compress_chunk(s, &in, &used, ZMASH_SYNC_FLUSH, &chunk, &written)) == ZMASH_NEEDS_OUTPUT; at += written)
		memcpy(out + at, chunk, written);
	CHECK(status == ZMASH_NEEDS_INPUT && !used && in == text + size && at > 4 && !memcmp(out + at - 4, "\0\0\377\377", 4));
	CHECK(zmash_stream_compress_chunk(s, &in, &used, ZMASH_SYNC_FLUSH, &chunk, &written) == ZMASH_NEEDS_INPUT);
	while ((status = zmash_stream_compress_chunk(s, &in, &used, ZMASH_FINISH, &chunk, &written)) == ZMASH_NEEDS_OUTPUT)
		at += written;
	CHECK(status == ZMASH_DONE);

	/* With the text as a dictionary, there is little left. */
	if (f != ZMASH_GZIP && level > 0) {
		zmash_stream_compressor_reset(s, f, text, size);
		CHECK(zmash_stream_compress(s, text, size, out, sizeof(out), ZMASH_FINISH, &used, &written) == ZMASH_DONE);
		CHECK(written < n && written < 24);
	}
	zmash_stream_compressor_free(s);
}

/* A stream of n bytes that stands for the text, in pieces */
static void test_pieces(zmash_stream_decompressor *s, zmash_format f, const unsigned char *packed, size_t n)
{
	unsigned char out[200];
	size_t used = 1, written = 1, left = n + 7, i;
	const void *in = packed, *chunk;
	zmash_status r;

	/* All at once, with other bytes behind it, and then once more */
	zmash_stream_decompressor_reset(s, f, NULL, 0);
	CHECK(zmash_stream_decompress(s, packed, n + 7, out, sizeof(out), &used, &written) == ZMASH_DONE);
	CHECK(used == n && written == size && !memcmp(out, text, size));
	CHECK(zmash_stream_decompress(s, packed, n, out, sizeof(out), &used, &written) == ZMASH_DONE);
	CHECK(!used && !written);
	CHECK(zmash_stream_decompress_chunk(s, &in, &left, &chunk, &written) == ZMASH_DONE);
	CHECK(in == packed && left == n + 7);

	/* Byte by byte, on both sides. Whoever doesn't want to know the sizes passes null pointers. */
	zmash_stream_decompressor_reset(s, f, NULL, 0);
	written = 0;
	for (i = 0; i < n; i++) {
		r = zmash_stream_decompress(s, packed + i, 1, NULL, 0, NULL, NULL);
		while (r == ZMASH_NEEDS_OUTPUT)
			r = zmash_stream_decompress(s, NULL, 0, out + written++, 1, NULL, NULL);
		CHECK(r == (i + 1 < n ? ZMASH_NEEDS_INPUT : ZMASH_DONE));
	}
	CHECK(written == size && !memcmp(out, text, size));

	/* Without copies */
	zmash_stream_decompressor_reset(s, f, NULL, 0);
	written = 0;
	while ((r = zmash_stream_decompress_chunk(s, &in, &left, &chunk, &used)) == ZMASH_NEEDS_OUTPUT) {
		CHECK(used && written + used <= size && !memcmp(chunk, text + written, used));
		written += used;
	}
	CHECK(r == ZMASH_DONE && written == size);
	CHECK(in == packed + n && left == 7);

	/* The text is its own dictionary here, and for a raw stream, it doesn't matter if nobody uses that. */
	if (f == ZMASH_RAW) {
		zmash_stream_decompressor_reset(s, f, text, size);
		CHECK(zmash_stream_decompress(s, packed, n, out, size, &used, &written) == ZMASH_DONE);
		CHECK(used == n && written == size && !memcmp(out, text, size));
	}
}

int main(void)
{
	const zmash_format formats[] = { ZMASH_RAW, ZMASH_ZLIB, ZMASH_GZIP };
	unsigned char packed[200], out[200];

	zmash_decompressor *d = zmash_decompressor_new();
	zmash_stream_decompressor *s = zmash_stream_decompressor_new(ZMASH_RAW);
	CHECK(d && s);
	CHECK(!zmash_compressor_new(ZMASH_MIN_LEVEL - 1) && !zmash_compressor_new(ZMASH_MAX_LEVEL + 1));
	CHECK(!zmash_stream_compressor_new(-1, ZMASH_RAW) && !zmash_stream_compressor_new(ZMASH_MAX_LEVEL + 1, ZMASH_RAW));
	for (int level = ZMASH_MIN_LEVEL; level <= ZMASH_MAX_LEVEL; level++) {
		zmash_compressor *c = zmash_compressor_new(level);
		CHECK(c);
		for (int i = 0; i < 3; i++) {
			const zmash_format f = formats[i];
			size_t used = 1, written = 1;

			CHECK(zmash_compress_bound(f, size) <= sizeof(packed));
			size_t n = zmash_compress(c, f, text, size, packed, sizeof(packed));
			CHECK(n > 0 && n <= zmash_compress_bound(f, size));
			CHECK(!zmash_compress(c, f, text, size, packed, n - 1));
			CHECK(!zmash_compress(c, f, text, size, NULL, 0));
			CHECK(zmash_compress(c, f, text, size, packed, n) == n);
			test_stream(level, f, packed, n);

			CHECK(zmash_decompress(d, f, packed, sizeof(packed), out, size, &used, &written) == ZMASH_OK);
			CHECK(used == n && written == size && !memcmp(out, text, size));
			/* Whoever doesn't want to know the sizes passes null pointers. */
			CHECK(zmash_decompress(d, f, packed, n, out, size, NULL, &written) == ZMASH_OK);
			CHECK(zmash_decompress(d, f, packed, n, out, size, &used, NULL) == ZMASH_OK);
			CHECK(zmash_decompress(d, f, packed, n, out, size, NULL, NULL) == ZMASH_OK);
			CHECK(zmash_decompress(d, f, packed, n - 1, out, size, NULL, NULL) == ZMASH_TRUNCATED);
			CHECK(zmash_decompress(d, f, packed, n, out, size - 1, NULL, NULL) == ZMASH_NO_SPACE);
			CHECK(zmash_decompress(d, f, packed, n, NULL, 0, NULL, NULL) == ZMASH_NO_SPACE);
			CHECK(zmash_decompress(d, f, NULL, 0, out, size, NULL, NULL) == ZMASH_TRUNCATED);
			test_pieces(s, f, packed, n);
			if (f == ZMASH_RAW)
				packed[0] |= 6;	/* There is no such type of block. */
			else
				packed[1] ^= 1;	/* another check value or signature */
			CHECK(zmash_decompress(d, f, packed, n, out, size, NULL, NULL) == ZMASH_BAD_DATA);
			zmash_stream_decompressor_reset(s, f, NULL, 0);
			CHECK(zmash_stream_decompress(s, packed, n, out, size, &used, &written) == ZMASH_BAD_DATA);
			CHECK(!used && !written);
			CHECK(zmash_stream_decompress(s, packed, n, out, size, NULL, NULL) == ZMASH_BAD_DATA);

			/* nothing */
			n = zmash_compress(c, f, NULL, 0, packed, sizeof(packed));
			CHECK(n > 0 && n <= zmash_compress_bound(f, 0));
			CHECK(zmash_decompress(d, f, packed, n, NULL, 0, &used, &written) == ZMASH_OK);
			CHECK(used == n && written == 0);
		}
		zmash_compressor_free(c);
	}
	zmash_decompressor_free(d);
	zmash_decompressor_free(NULL);
	zmash_stream_decompressor_free(s);
	zmash_stream_decompressor_free(NULL);
	zmash_compressor_free(NULL);
	zmash_stream_compressor_free(NULL);

	CHECK(zmash_crc32(0, "123456789", 9) == 0xcbf43926 && zmash_crc32(5, NULL, 0) == 5);
	CHECK(zmash_adler32(1, "Wikipedia", 9) == 0x11e60398 && zmash_adler32(5, NULL, 0) == 5);
	test_memory();
	puts(failed ? "failed" : "The C interface is fine.");
	return failed;
}
