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
/* The linker's option --wrap=malloc sends the library's calls here. */
void *__real_malloc(size_t n);
void *__wrap_malloc(size_t n);
static long left = -1;		/* so many allocations until there is no memory left, or -1 */
static long in_use;
void *__wrap_malloc(size_t n)
{
	if (!left)
		return NULL;
	if (left > 0)
		left--;
	in_use++;
	return __real_malloc(n);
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
	/* With fewer allocations than needed, the result is NULL, and nothing gets lost. */
	zmash_decompressor *d = NULL;
	long n;
	for (n = 0; !d; n++) {
		left = n;
		d = zmash_decompressor_new();
		left = -1;
		CHECK(d || !in_use);
	}
	CHECK(n > 1);
	/* The first few bytes need no memory (this is a static block with the letter a). Later, a decompressor says when there is
	 * none, and gets it when there is. */
	const unsigned char packed[] = { 0x4b, 4, 0 };
	char out = 0;
	left = 0;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK && out == 'a');
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_NO_MEMORY);
	left = -1;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK);
	left = 0;
	CHECK(zmash_decompress(d, ZMASH_RAW, packed, 3, &out, 1, NULL, NULL) == ZMASH_OK);
	left = -1;
	zmash_decompressor_free(d);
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
		zmash_compressor_free(c);
		CHECK(!in_use);
	}
}
#else
static void test_memory(void) {}
#endif

int main(void)
{
	static const char text[] = "This is a test. This is only a test. This is a test.";
	const size_t size = sizeof(text);
	const zmash_format formats[] = { ZMASH_RAW, ZMASH_ZLIB, ZMASH_GZIP };
	unsigned char packed[200], out[200];

	zmash_decompressor *d = zmash_decompressor_new();
	CHECK(d);
	CHECK(!zmash_compressor_new(ZMASH_MIN_LEVEL - 1) && !zmash_compressor_new(ZMASH_MAX_LEVEL + 1));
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
			if (f == ZMASH_RAW)
				packed[0] |= 6;	/* There is no such type of block. */
			else
				packed[1] ^= 1;	/* another check value or signature */
			CHECK(zmash_decompress(d, f, packed, n, out, size, NULL, NULL) == ZMASH_BAD_DATA);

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
	zmash_compressor_free(NULL);

	CHECK(zmash_crc32(0, "123456789", 9) == 0xcbf43926 && zmash_crc32(5, NULL, 0) == 5);
	CHECK(zmash_adler32(1, "Wikipedia", 9) == 0x11e60398 && zmash_adler32(5, NULL, 0) == 5);
	test_memory();
	puts(failed ? "failed" : "The C interface is fine.");
	return failed;
}
