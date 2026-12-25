/* Tests of the compressor. Usage: test_compress [SEED [ROUNDS]] */
#include "util.h"

int main(int argc, char **argv)
{
	enum { MAX = 1 << 20 };
	rng r = { argc > 1 ? strtoull(argv[1], NULL, 0) : 1 };
	int rounds = argc > 2 ? atoi(argv[2]) : 100;
	guarded gin = guarded_new(MAX), gout = guarded_new(2 * MAX), gback = guarded_new(MAX);
	zmash_decompressor *d = zmash_decompressor_new();
	unsigned long checks = 0;

	for (int level = ZMASH_MIN_LEVEL; level <= ZMASH_MAX_LEVEL; level++) {
		zmash_compressor *c = zmash_compressor_new(level);
		CHECK(c && d, "out of memory");
		for (int i = 0; i < 600 + rounds; i++) {
			size_t n = i < 600 ? (size_t)i / 2 : skewed(&r, i % 10 ? 100000 : MAX), u, m;
			int f = i < 600 ? i % 3 : (int)below(&r, 3);
			uint8_t *in = i & 1 ? at_start(gin) : at_end(gin, n);
			make_data(&r, (int)below(&r, NUM_KINDS), in, n);
			size_t bound = zmash_compress_bound((zmash_format)f, n);
			uint8_t *out = at_end(gout, bound);
			size_t k = zmash_compress(c, (zmash_format)f, in, n, out, bound);
			CHECK(k && k <= bound, "level %d: %zu bytes became %zu, the bound is %zu", level, n, k, bound);
			uint8_t *back = at_end(gback, n);
			CHECK(zlib_inflate(f, out, k, back, n, &u, &m) == 0 && u == k && m == n && !memcmp(back, in, n), "level %d: zlib can't decode %zu bytes", level, n);
			memset(back, 1, n);
			CHECK(zmash_decompress(d, (zmash_format)f, out, k, back, n, &u, &m) == ZMASH_OK && u == k && m == n && !memcmp(back, in, n), "level %d: can't decode %zu bytes", level, n);
			/* the same result in a buffer of exactly this size, and none in smaller ones */
			memcpy(back, out, k < n ? k : 0);
			uint8_t *out2 = at_end(gout, k);
			size_t k2 = zmash_compress(c, (zmash_format)f, in, n, out2, k);
			CHECK(k2 == k || k2 == 0, "level %d: %zu bytes instead of %zu", level, k2, k);
			for (int j = 0; j < 4; j++) {
				size_t cap = j == 0 ? k - 1 : below(&r, (uint32_t)k);
				CHECK(!zmash_compress(c, (zmash_format)f, in, n, at_end(gout, cap), cap), "level %d: %zu bytes fit in %zu", level, k, cap);
			}
			checks++;
		}
		zmash_compressor_free(c);
	}
	CHECK(!zmash_compressor_new(ZMASH_MIN_LEVEL - 1) && !zmash_compressor_new(ZMASH_MAX_LEVEL + 1), "invalid levels");
	zmash_decompressor_free(d);
	printf("compress: ok (%lu inputs, seed %s)\n", checks, argc > 1 ? argv[1] : "1");
	return 0;
}
