/*
 * Fuzzes the decompressor against zlib. The first byte picks the format, the size of
 * the output buffer, and whether the rest is a stream as it is or a recipe for one.
 *
 * With clang: a libFuzzer target. With -DSTANDALONE: fuzz_decompress SECONDS [SEED]
 * makes up its own inputs.
 */
#include "../tests/util.h"

extern uint32_t zmash_cpu_features;
extern uint32_t zmash_detect_cpu(void);

enum { OUT = 1 << 18, STREAM = 1 << 18 };

static void compare(int format, const uint8_t *in, size_t n, size_t cap)
{
	static zmash_decompressor *d;
	static uint8_t *ref;
	size_t zu, zm, u = 0, m = 0;
	if (!d) { d = zmash_decompressor_new(); ref = malloc(OUT); }
	uint8_t *out = malloc(cap ? cap : 1), *copy = malloc(n ? n : 1);	/* exact sizes, for the address sanitizer */
	memcpy(copy, in, n);
	int z = zlib_inflate(format, copy, n, ref, cap, &zu, &zm);
	uint32_t all = zmash_detect_cpu();
	for (uint32_t f = all;; f &= f - 1) {
		zmash_cpu_features = f | 1;
		zmash_status r = zmash_decompress(d, (zmash_format)format, copy, n, out, cap, &u, &m);
		CHECK((r == ZMASH_OK) == (z == 0), "status %d, zlib says %d (cpu %x)", r, z, f);
		if (z == 0)
			CHECK(u == zu && m == zm && !memcmp(out, ref, m), "different output (cpu %x)", f);
		if (f <= 1)
			break;
	}
	zmash_cpu_features = all;
	free(out); free(copy);
}

int LLVMFuzzerTestOneInput(const uint8_t *data, size_t size)
{
	static uint8_t *stream, *plain;
	if (!stream) { stream = malloc(STREAM); plain = malloc(OUT); }
	if (size < 10)
		return 0;
	int format = data[0] % 3, mode = data[0] / 3 % 3;
	size_t cap = data[0] & 0x80 ? OUT : (size_t)(data[1] | data[2] << 8);
	if (mode == 0) {
		compare(format, data + 3, size - 3, cap);
		return 0;
	}
	/* a random stream, or data compressed by zlib, damaged in the places that the input says */
	rng r; memcpy(&r.s, data + 1, 8);
	size_t n, k;
	if (mode == 1) {
		bitw w = { stream, STREAM, 0 };
		n = random_stream(&r, &w, plain, 20000);
		k = put_done(&w); format = 0;
	} else {
		n = skewed(&r, 60000);
		make_data(&r, (int)below(&r, NUM_KINDS), plain, n);
		k = zlib_deflate(format, (int)below(&r, 10), (int)below(&r, 5), 1 + (int)below(&r, 9), 9 + (int)below(&r, 7), plain, n, stream, STREAM);
	}
	if (size == 10)
		compare(format, stream, k, n);
	for (size_t i = 10; i + 2 < size && k; i += 3)
		stream[(size_t)(data[i] | data[i + 1] << 8) * k >> 16] ^= data[i + 2];
	compare(format, stream, data[9] & 1 ? k : k * data[9] / 255, data[9] & 2 ? n : n + data[9] * 16u);
	return 0;
}

#ifdef STANDALONE
#include <time.h>
int main(int argc, char **argv)
{
	time_t end = time(NULL) + (argc > 1 ? atoi(argv[1]) : 10);
	rng r = { argc > 2 ? strtoull(argv[2], NULL, 0) : (uint64_t)time(NULL) };
	uint8_t in[600]; unsigned long runs = 0;
	uint64_t seed = r.s;
	for (; time(NULL) < end; runs++) {
		size_t n = 10 + skewed(&r, runs % 4 ? 30 : 500);
		for (size_t i = 0; i < n; i++) in[i] = (uint8_t)rnd(&r);
		LLVMFuzzerTestOneInput(in, n);
	}
	printf("fuzz_decompress: ok (%lu inputs, seed %llu)\n", runs, (unsigned long long)seed);
	return 0;
}
#endif
