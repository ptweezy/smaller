/* Tests of the decompressor. Usage: test_decompress [SEED [ROUNDS]] */
#include "util.h"

extern uint32_t zmash_cpu_features;
extern uint32_t zmash_detect_cpu(void);

enum { MAX = 1 << 20 };
static guarded gin, gout, gref;
static zmash_decompressor *D;
static unsigned long checks;

/* Decompresses with every kind of CPU support and compares with zlib. Returns zlib's verdict. */
static int check(int format, const uint8_t *stream, size_t n, size_t cap)
{
	size_t zu, zm, u = 0, m = 0;
	uint8_t *ref = at_start(gref), *in = at_end(gin, n), *out = at_end(gout, cap);
	int z = zlib_inflate(format, stream, n, ref, cap, &zu, &zm);
	uint32_t all = zmash_detect_cpu();

	memcpy(in, stream, n);
	for (uint32_t f = all; f; f = fewer_features(f)) {
		zmash_cpu_features = f;
		zmash_status r = zmash_decompress(D, (zmash_format)format, in, n, out, cap, &u, &m);
		checks++;
		CHECK((r == ZMASH_OK) == (z == 0), "format %d, %zu bytes in, %zu out, cpu %x: status %d, zlib says %d", format, n, cap, f, r, z);
		if (z == 0) {
			CHECK(u == zu && m == zm, "used %zu, made %zu; zlib used %zu, made %zu", u, m, zu, zm);
			CHECK(!memcmp(out, ref, m), "wrong output");
		}
	}
	zmash_cpu_features = all;
	return z;
}
static zmash_status run(int format, const uint8_t *stream, size_t n, size_t cap)
{
	uint8_t *in = at_end(gin, n), *out = at_end(gout, cap);
	memcpy(in, stream, n);
	check(format, stream, n, cap);
	return zmash_decompress(D, (zmash_format)format, in, n, out, cap, NULL, NULL);
}

/* The same stream with every length, every output size, and every bit flipped */
static void torture(rng *r, int format, const uint8_t *stream, size_t n, size_t size)
{
	uint8_t copy[4096];
	CHECK(check(format, stream, n, size) == 0, "stream not valid");
	if (n > sizeof copy)
		return;
	for (size_t k = 0; k < n; k++)
		CHECK(run(format, stream, k, size) == ZMASH_TRUNCATED, "%zu of %zu bytes accepted", k, n);
	for (size_t k = 0; k < size; k += 1 + size / 64)
		CHECK(run(format, stream, n, k) == ZMASH_NO_SPACE, "output of %zu fits in %zu", size, k);
	if (size)
		CHECK(run(format, stream, n, size - 1) == ZMASH_NO_SPACE, "one byte less");
	check(format, stream, n, size + 1);
	check(format, stream, n, size + 100);
	for (size_t k = 0; k < 8 * n; k += 1 + (n > 300 ? below(r, (uint32_t)n / 50) : 0)) {
		memcpy(copy, stream, n);
		copy[k / 8] ^= (uint8_t)(1 << k % 8);
		check(format, copy, n, size + 1000);
	}
}

/* Streams with one particular mistake or oddity */
static void special_cases(void)
{
	uint8_t s[2048]; bitw w; codes l, d; rng r = { 7 };
#define BEGIN(final, type) do { w = (bitw){ s, sizeof s, 0 }; put(&w, final, 1); put(&w, type, 2); } while (0)
#define EXPECT(status) do { size_t n_ = put_done(&w); zmash_status got_ = run(ZMASH_RAW, s, n_, 1000); CHECK(got_ == (status), "status %d instead of %d", got_, status); } while (0)
	BEGIN(1, 3); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 0); put(&w, 0, 5); put(&w, 1, 16); put(&w, 0xfffe, 16); put(&w, 65, 8); EXPECT(ZMASH_OK);
	BEGIN(1, 0); put(&w, 0, 5); put(&w, 1, 16); put(&w, 0xffff, 16); put(&w, 65, 8); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 0); put(&w, 0, 5); put(&w, 0, 16); put(&w, 0xffff, 16); EXPECT(ZMASH_OK);
	BEGIN(1, 0); put(&w, 0, 5); put(&w, 2, 16); put(&w, 0xfffd, 16); put(&w, 65, 8); EXPECT(ZMASH_TRUNCATED);
	/* static codes: the end alone; symbols 286 and 287; offset symbols 30 and 31; an offset before the start */
	l.n = 288; for (int i = 0; i < 288; i++) l.len[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8;
	d.n = 32; memset(d.len, 5, 32); assign(&l); assign(&d);
#define L(x) put_code(&w, l.code[x], l.len[x])
#define O(x) put_code(&w, d.code[x], d.len[x])
	BEGIN(1, 1); L(256); EXPECT(ZMASH_OK);
	BEGIN(1, 1); L(65); L(286); O(0); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(65); L(287); O(0); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(65); L(257); O(30); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(65); L(257); O(31); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(65); L(257); O(0); L(256); EXPECT(ZMASH_OK);
	BEGIN(1, 1); L(65); L(257); O(1); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(257); O(0); L(256); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	BEGIN(1, 1); L(65); L(284); put(&w, 31, 5); O(0); L(256); EXPECT(ZMASH_OK);	/* 258 written as 227 + 31 */
	BEGIN(1, 1); L(65); L(285); O(0); L(256); EXPECT(ZMASH_OK);
	/* headers: too many symbols, no code for the end, a repeat without a previous length, a repeat past the end */
	BEGIN(1, 2); put(&w, 30, 5); put(&w, 0, 5); put(&w, 15, 4); put(&w, 0, 64 - 32); put(&w, 0, 32); put(&w, 0, 32); EXPECT(ZMASH_BAD_DATA);
	for (int bad = 0; bad < 9; bad++) {
		/* code length code: 0, 1, 16 and 18 with 2 bits each (in this order: 00, 01, 10, 11) */
		BEGIN(1, 2); put(&w, 0, 5); put(&w, bad == 5 ? 30 : 1, 5); put(&w, 14, 4);
		static const uint8_t order[] = { 16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1 };
		for (int i = 0; i < 18; i++) { int o = order[i]; put(&w, o == 0 || o == 1 || o == 16 || o == 18 ? (bad == 6 && o == 18 ? 3 : bad == 7 && o == 18 ? 1 : 2) : 0, 3); }
#define ZERO put_code(&w, 0, 2)
#define ONE put_code(&w, 1, 2)
#define REP(k) (put_code(&w, 2, 2), put(&w, (k) - 3, 2))
#define ZEROS(k) (put_code(&w, 3, 2), put(&w, (k) - 11, 7))
		if (bad == 1) { REP(3); ZEROS(138); ZEROS(118); }			/* repeat first */
		else if (bad == 2) { ZEROS(138); ZEROS(121); }				/* only zeros */
		else if (bad == 3) { ONE; ZEROS(138); ZEROS(117); ONE; ONE; ZEROS(20); }	/* a run past the end */
		else if (bad == 4) { ONE; ONE; ZEROS(138); ZEROS(116); ONE; ONE; ONE; }	/* oversubscribed */
		else { ONE; ZEROS(138); ZEROS(117); ONE; ONE; ONE; }			/* fine: literal 0 and the end, two offsets */
		put_code(&w, 0, 1); put_code(&w, 1, 1); put(&w, 0, 32);
		EXPECT(bad == 0 || bad == 8 ? ZMASH_OK : ZMASH_BAD_DATA);
	}
	/* an incomplete code of one bit: only the end, 0; 1 is invalid */
	for (int bit = 0; bit < 2; bit++) {
		static const uint8_t order[] = { 16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1 };
		BEGIN(1, 2); put(&w, 0, 5); put(&w, 0, 5); put(&w, 14, 4);
		for (int i = 0; i < 18; i++) { int o = order[i]; put(&w, o == 0 || o == 1 || o == 16 || o == 18 ? 2 : 0, 3); }
		ZEROS(138); ZEROS(118); ONE; ZERO; put_code(&w, (uint32_t)bit, 1); put(&w, 0, 32);
		EXPECT(bit ? ZMASH_BAD_DATA : ZMASH_OK);
	}
	(void)r;
	/* wrappers */
	uint8_t z[256], data[100]; size_t n;
	for (int i = 0; i < 100; i++) data[i] = (uint8_t)(i * i);
	for (int f = 1; f <= 2; f++) {
		n = zlib_deflate(f, 6, 0, 8, 15, data, 100, z, sizeof z);
		CHECK(run(f, z, n, 100) == ZMASH_OK, "wrapper");
		for (size_t i = 0; i < n * 8; i++) { z[i / 8] ^= (uint8_t)(1 << i % 8); check(f, z, n, 300); z[i / 8] ^= (uint8_t)(1 << i % 8); }
	}
	for (int flags = 0; flags < 256; flags++) {	/* optional gzip fields */
		uint8_t g[400], *p = g; size_t k = zlib_deflate(2, 6, 0, 8, 15, data, 100, z, sizeof z);
		memcpy(p, z, 10); p[3] = (uint8_t)flags; p += 10;
		if (flags & 4) { *p++ = 5; *p++ = 0; memcpy(p, "extra", 5); p += 5; }
		if (flags & 8) { memcpy(p, "name", 5); p += 5; }
		if (flags & 16) { memcpy(p, "comment", 8); p += 8; }
		if (flags & 2) { uint32_t c = (uint32_t)crc32(0, g, (uInt)(p - g)); *p++ = (uint8_t)c; *p++ = (uint8_t)(c >> 8); }
		memcpy(p, z + 10, k - 10); p += k - 10;
		CHECK((run(2, g, (size_t)(p - g), 100) == ZMASH_OK) == (flags < 32), "gzip flags %d", flags);
		if (flags < 32) for (size_t i = 0; i < (size_t)(p - g); i++) CHECK(run(2, g, i, 100) == ZMASH_TRUNCATED, "gzip cut at %zu", i);
	}
}

static void checksums(rng *r)
{
	static uint8_t b[70000];
	make_data(r, 1, b, sizeof b);
	for (int i = 0; i < 3000; i++) {
		size_t n = i < 600 ? (size_t)i : skewed(r, 60000), at = below(r, 100), cut = n ? below(r, (uint32_t)n) : 0;
		uint32_t s = (uint32_t)rnd(r), a = below(r, 65521) << 16 | below(r, 65521);
		if (i % 7 == 0) memset(b + at, 255, n);
		CHECK(zmash_crc32(s, b + at, n) == (uint32_t)crc32(s, b + at, (uInt)n), "crc32 of %zu bytes", n);
		CHECK(zmash_adler32(a, b + at, n) == (uint32_t)adler32(a, b + at, (uInt)n), "adler32 of %zu bytes", n);
		CHECK(zmash_crc32(zmash_crc32(s, b + at, cut), b + at + cut, n - cut) == zmash_crc32(s, b + at, n), "crc32 in two parts");
		CHECK(zmash_adler32(zmash_adler32(a, b + at, cut), b + at + cut, n - cut) == zmash_adler32(a, b + at, n), "adler32 in two parts");
	}
}

int main(int argc, char **argv)
{
	rng r = { argc > 1 ? strtoull(argv[1], NULL, 0) : 1 };
	int rounds = argc > 2 ? atoi(argv[2]) : 300;
	uint8_t *data = malloc(MAX), *z = malloc(2 * MAX);

	gin = guarded_new(2 * MAX); gout = guarded_new(MAX + 4096); gref = guarded_new(MAX + 4096);
	D = zmash_decompressor_new();
	CHECK(D && data && z, "out of memory");
	special_cases();
	checksums(&r);

	/* every size up to 300, all formats, all kinds of data */
	for (size_t n = 0; n <= 300; n++) {
		int f = (int)below(&r, 3);
		make_data(&r, (int)(n % NUM_KINDS), data, n);
		size_t k = zlib_deflate(f, (int)below(&r, 10), (int)below(&r, 5), 1 + (int)below(&r, 9), 9 + (int)below(&r, 7), data, n, z, 2 * MAX);
		torture(&r, f, z, k, n);
	}
	for (int i = 0; i < rounds; i++) {
		/* zlib's streams */
		size_t n = skewed(&r, i % 8 ? 100000 : MAX);
		int f = (int)below(&r, 3);
		make_data(&r, (int)below(&r, NUM_KINDS), data, n);
		size_t k = zlib_deflate(f, (int)below(&r, 10), (int)below(&r, 5), 1 + (int)below(&r, 9), 9 + (int)below(&r, 7), data, n, z, 2 * MAX);
		CHECK(check(f, z, k, n) == 0, "zlib stream");
		for (int j = 0; j < 10 && k; j++) {	/* damaged, cut, or too little space */
			size_t at = below(&r, (uint32_t)k); uint8_t old = z[at];
			z[at] = (uint8_t)rnd(&r);
			check(f, z, k, n + below(&r, 2000));
			z[at] = old;
			check(f, z, below(&r, (uint32_t)k), n);
			check(f, z, k, below(&r, (uint32_t)n + 1));
		}
		/* streams with unusual codes */
		bitw w = { z, 2 * MAX, 0 };
		n = random_stream(&r, &w, data, 200000);
		k = put_done(&w);
		CHECK(check(0, z, k, n) == 0, "random stream: zlib rejects it");
		CHECK(!memcmp(at_end(gout, n), data, n), "random stream: wrong output");
		for (int j = 0; j < 10; j++) {
			size_t at = below(&r, (uint32_t)k); uint8_t old = z[at];
			z[at] ^= (uint8_t)(1 << below(&r, 8));
			check(0, z, k, n + below(&r, 2000));
			z[at] = old;
			check(0, z, below(&r, (uint32_t)k), n);
			check(0, z, k, below(&r, (uint32_t)n + 1));
		}
		if (i % 20 == 0 && k < 1500)
			torture(&r, 0, z, k, n);
		if (i % 10 == 0) {
			w = (bitw){ z, 2 * MAX, 0 };
			n = fake_ends_stream(&r, &w, data, 200000, (int)below(&r, 5));
			CHECK(check(0, z, put_done(&w), n) == 0, "fake block ends: zlib rejects it");
			CHECK(!memcmp(at_end(gout, n), data, n), "fake block ends: wrong output");
		}
	}
	zmash_decompressor_free(D);
	free(data);
	free(z);
	printf("decompress: ok (%lu checks, seed %s)\n", checks, argc > 1 ? argv[1] : "1");
	return 0;
}
