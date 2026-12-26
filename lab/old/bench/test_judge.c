/* test_judge.c - compares the benchmark's judge (judge.h) with zlib, on good streams and on damaged ones.
 *   cc -O2 test_judge.c -lz -o test_judge && ./test_judge [ROUNDS [SEED]] */
#include "judge.h"
#include <stdio.h>
#include <zlib.h>

enum { DAMAGED = 200 };	/* copies of each stream */
static uint8_t data[1 << 17], packed[1 << 18], back[1 << 18];
static uint64_t state = 88172645463325252;

static unsigned below(unsigned n)
{
	state ^= state << 13; state ^= state >> 7; state ^= state << 17;
	return (unsigned)(state >> 16 & 0xffffffff) % n;
}
static int window_bits(int fmt) { return fmt == R_RAW ? -15 : fmt == R_ZLIB ? 15 : 31; }

/* Noise, a few different bytes, zeros, short or long repeats, or something like text */
static void make_data(size_t size)
{
	unsigned kind = below(6), different = 1 + below(255);
	for (size_t i = 0; i < size; i++) {
		if (kind == 0) data[i] = (uint8_t)below(256);
		else if (kind == 1) data[i] = (uint8_t)below(different);
		else if (kind == 2) data[i] = 0;
		else if (kind == 3 && i > 40 && below(20)) data[i] = data[i - 1 - below(3)];
		else if (kind == 4 && i > 1000 && below(50)) data[i] = data[i - 1000 + below(2)];
		else data[i] = (uint8_t)(__builtin_ctz(below(1 << 20) | 1 << 20) * 7);
	}
}
/* With any level, memory and strategy of zlib, and with a flush behind each message, or sometimes one in the middle */
static size_t pack(int fmt, size_t size, size_t message)
{
	z_stream s = { 0 };
	deflateInit2(&s, (int)below(10), Z_DEFLATED, window_bits(fmt), 1 + (int)below(9), (int)below(5));
	s.next_in = data; s.next_out = packed; s.avail_out = sizeof packed;
	for (int flush = below(2) ? Z_SYNC_FLUSH : Z_PARTIAL_FLUSH; message && s.total_in + message < size;) {
		s.avail_in = (unsigned)message;
		if (deflate(&s, flush) != Z_OK) break;
	}
	if (!message && size > 10 && !below(3)) {
		s.avail_in = below((unsigned)size);
		deflate(&s, below(2) ? Z_SYNC_FLUSH : Z_PARTIAL_FLUSH);
	}
	s.avail_in = (unsigned)(size - s.total_in);
	int done = deflate(&s, Z_FINISH) == Z_STREAM_END;
	deflateEnd(&s);
	return done ? s.total_out : 0;
}
/* Whether zlib finds that a stream gives exactly the data and ends there */
static int zlib_says(int fmt, size_t n, size_t size)
{
	z_stream s = { 0 };
	inflateInit2(&s, window_bits(fmt));
	s.next_in = packed; s.avail_in = (unsigned)n; s.next_out = back; s.avail_out = (unsigned)size + 1000;
	int done = inflate(&s, Z_FINISH) == Z_STREAM_END && !s.avail_in && s.total_out == size && !memcmp(back, data, size);
	inflateEnd(&s);
	return done;
}

int main(int argc, char **argv)
{
	long rounds = argc > 1 ? atol(argv[1]) : 1000, right = 0, wrong = 0;
	if (argc > 2) state += strtoull(argv[2], NULL, 0) * 7919;
	for (long round = 0; round < rounds; round++) {
		size_t size = below(4) ? below(600) : below(sizeof data);
		int fmt = (int)below(3);
		make_data(size);

		size_t message = (size < 10000 ? 1 : 32) + below(5000); /* or the flushes would need too much room */
		judge_stats stats;
		size_t n = pack(fmt, size, message);
		const char *why = n ? judge(fmt, packed, n, data, size, message, NULL) : "zlib can't make it";
		if (why) { printf("round %ld: messages of %zu bytes were refused: %s\n", round, message, why); return 1; }
		n = pack(fmt, size, 0);
		why = n ? judge(fmt, packed, n, data, size, 0, &stats) : "zlib can't make it";
		if (why) { printf("round %ld: a good stream was refused: %s\n", round, why); return 1; }
		/* A few symbols end where a byte does, but not all that are the last ones of 30 messages. */
		if (size > message * 30 && !stats.stored && !judge(fmt, packed, n, data, size, message, NULL)) {
			printf("round %ld: nobody has missed the flushes behind messages of %zu bytes\n", round, message);
			return 1;
		}

		for (int i = 0; i < DAMAGED; i++) {
			int how = (int)below(4);
			size_t at = below((unsigned)(below(3) || n < 40 ? n : 40)), now = how == 0 ? at : how == 1 ? n + 1 : n;
			uint8_t old = packed[at];
			if (how == 1) packed[n] = 0;
			else if (how == 2) packed[at] ^= (uint8_t)(1 << below(8));
			else if (how == 3) packed[at] = (uint8_t)below(256);
			why = judge(fmt, packed, now, data, size, 0, NULL);
			/* The judge doesn't want to see anything in the gzip header that nobody needs, and zlib does. */
			if (zlib_says(fmt, now, size) != !why && !(fmt == R_GZIP && at < 10 && how > 1)) {
				printf("round %ld: zlib and the judge don't agree about byte %zu of %zu: %s\n", round, at, n, why ? why : "right");
				return 1;
			}
			if (why) wrong++; else right++;
			packed[at] = old;
		}
	}
	printf("%ld good streams are right, %ld damaged ones wrong, and %ld didn't mind the damage. zlib agrees.\n", rounds, wrong, right);
	return 0;
}
