/* The judge: a small and strict decoder that knows what has to come out. It belongs to the benchmark, so that no
 * library has to be trusted to check another one, and it is written to be obviously right instead of fast.
 *
 * It needs no output buffer: everything in front of the current position has already been found to be the same as the
 * expected data, so a match is right if the expected data repeats itself there. */
#ifndef JUDGE_H
#define JUDGE_H
#include "library.h"

static uint32_t judge_crc32(uint32_t crc, const uint8_t *p, size_t n)
{
	static uint32_t table[256];
	if (!table[1])
		for (uint32_t i = 0; i < 256; i++) {
			uint32_t c = i;
			for (int bit = 0; bit < 8; bit++) c = c >> 1 ^ (c & 1) * 0xedb88320;
			table[i] = c;
		}
	for (crc = ~crc; n; n--) crc = crc >> 8 ^ table[(crc ^ *p++) & 255];
	return ~crc;
}
static uint32_t judge_adler32(uint32_t adler, const uint8_t *p, size_t n)
{
	uint32_t a = adler & 0xffff, b = adler >> 16;
	while (n) {
		size_t now = R_MIN(n, 5552); /* the most bytes before the sums can overflow */
		for (n -= now; now; now--) b += a += *p++;
		a %= 65521; b %= 65521;
	}
	return b << 16 | a;
}

typedef struct { const uint8_t *in; size_t n, at; uint64_t buf; unsigned have; } judge_bits;

/* Behind the end of the input come zeros. Whether any of them were used is checked in the end. */
static void judge_refill(judge_bits *b)
{
	for (; b->have <= 56; b->have += 8, b->at++) b->buf |= (uint64_t)(b->at < b->n ? b->in[b->at] : 0) << b->have;
}
static unsigned judge_take(judge_bits *b, unsigned n)
{
	unsigned v = b->buf & ((1u << n) - 1);
	b->buf >>= n; b->have -= n;
	return v;
}
static size_t judge_place(const judge_bits *b) { return b->at * 8 - b->have; } /* how many bits have been taken */
static int judge_ran_out(const judge_bits *b) { return judge_place(b) > b->n * 8; }

/* A code as a table for its longest codeword: symbol * 16 + length. 0 means that no codeword starts like this. */
typedef struct { uint16_t t[1 << 15]; unsigned bits; } judge_code;

/* An incomplete code is only valid if it consists of a single codeword of one bit, or of nothing. */
static int judge_build(judge_code *c, const uint8_t *len, unsigned n, int may_be_incomplete)
{
	unsigned count[16] = { 0 }, next[16], code = 0, max = 0;
	for (unsigned i = 0; i < n; i++) { count[len[i]]++; max = len[i] > max ? len[i] : max; }
	count[0] = 0;
	for (unsigned l = 1; l < 16; l++) {
		next[l] = code = (code + count[l - 1]) << 1;
		if (code + count[l] > 1u << l) return 0; /* too many codewords */
	}
	if (code + count[15] != 1u << 15 && !(may_be_incomplete && max <= 1)) return 0;
	c->bits = max ? max : 1;
	memset(c->t, 0, sizeof *c->t << c->bits);
	for (unsigned i = 0; i < n; i++) if (len[i]) {
		unsigned w = next[len[i]]++, r = 0;
		for (unsigned bit = 0; bit < len[i]; bit++) r |= (w >> bit & 1) << (len[i] - 1 - bit);
		for (; r < 1u << c->bits; r += 1u << len[i]) c->t[r] = (uint16_t)(i << 4 | len[i]);
	}
	return 1;
}
/* Returns a symbol, or -1. Takes at most 15 bits. */
static int judge_symbol(judge_bits *b, const judge_code *c)
{
	unsigned e = c->t[b->buf & ((1u << c->bits) - 1)];
	judge_take(b, e & 15);
	return e ? (int)(e >> 4) : -1;
}

/* What a stream consists of */
typedef struct { size_t stored, fixed, dynamic, literals, matches; } judge_stats;

/* Whether `in` is a complete and valid stream for exactly these `size` bytes, with nothing behind it. If they are messages of
 * `message` bytes (0 if not), there also has to be a flush behind each: a compressor has to give away all of a message before
 * it knows the next one. So nothing may depend on both, neither a match nor a stored block nor a byte of the stream.
 * Returns NULL if everything is right, or what is wrong. */
static const char *judge(int fmt, const uint8_t *in, size_t n, const uint8_t *want, size_t size, size_t message, judge_stats *stats)
{
	static const uint16_t len_base[] = { 3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258 };
	static const uint8_t len_extra[] = { 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0 };
	static const uint8_t order[] = { 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };
	static judge_code fixed[2], own[2], pre; /* 0 for literals and lengths, 1 for offsets */
	judge_stats s = { 0 };
	size_t head = fmt == R_RAW ? 0 : fmt == R_ZLIB ? 2 : 10, tail = fmt == R_RAW ? 0 : fmt == R_ZLIB ? 4 : 8, at = 0;
	size_t needed = 0; /* how many bits of the stream it takes to know everything up to `at` */
#define JUDGE_MESSAGES(OUTPUT) /* before so many bytes come out */ \
	if (message && at && at % message == 0 && place < (needed + 7) / 8 * 8) return "no flush behind a message"; \
	if (message && at % message + (OUTPUT) > message) return "a message isn't complete without the next one"

	if (n < head + tail) return "too short";
	if (fmt == R_ZLIB && ((in[0] << 8 | in[1]) % 31 || (in[0] & 15) != 8 || in[0] >> 4 > 7 || in[1] & 32)) return "bad zlib header";
	if (fmt == R_GZIP && (in[0] != 31 || in[1] != 139 || in[2] != 8 || in[3])) return "bad or unusual gzip header";
	const uint8_t *end = in + n - tail;
	const size_t window = fmt == R_ZLIB ? (size_t)256 << (in[0] >> 4) : 32768;
	judge_bits b = { .in = in + head, .n = n - head - tail };

	for (int last = 0; !last;) {
		uint8_t len[320] = { 0 };
		size_t place = judge_place(&b); /* where the next thing begins: this block, or later a symbol in it */
		judge_refill(&b);
		last = (int)judge_take(&b, 1);
		unsigned type = judge_take(&b, 2);
		if (type == 0) {
			judge_take(&b, b.have & 7);
			judge_refill(&b);
			unsigned k = judge_take(&b, 16);
			if (k != (judge_take(&b, 16) ^ 0xffff)) return "bad stored block";
			b.at -= b.have / 8; b.have = 0; b.buf = 0;
			if (b.at > b.n || k > b.n - b.at) return "ends too early";
			if (k > size - at || memcmp(b.in + b.at, want + at, k)) return "wrong stored bytes";
			if (k) { JUDGE_MESSAGES(k); needed = judge_place(&b) + k * 8; }
			b.at += k; at += k; s.stored++;
			continue;
		}
		if (type == 3) return "bad block type";
		const judge_code *code = type == 1 ? fixed : own;
		if (type == 1) {
			for (int i = 0; i < 288; i++) len[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8;
			memset(len + 288, 5, 32);
			if (!fixed[1].bits) { judge_build(&fixed[0], len, 288, 0); judge_build(&fixed[1], len + 288, 32, 0); }
			s.fixed++;
		} else {
			unsigned nl = judge_take(&b, 5) + 257, no = judge_take(&b, 5) + 1, np = judge_take(&b, 4) + 4, i, k;
			uint8_t pl[19] = { 0 };
			for (i = 0; i < np; i++) { judge_refill(&b); pl[order[i]] = (uint8_t)judge_take(&b, 3); }
			if (nl > 286 || no > 30 || !judge_build(&pre, pl, 19, 0)) return "bad block header";
			for (i = 0; i < nl + no; i += k) {
				judge_refill(&b);
				int sym = judge_symbol(&b, &pre);
				if (sym < 0 || (sym == 16 && !i)) return "bad code lengths";
				k = sym < 16 ? 1 : sym == 18 ? 11 + judge_take(&b, 7) : 3 + judge_take(&b, sym == 16 ? 2 : 3);
				if (k > nl + no - i) return "too many code lengths";
				memset(len + i, sym < 16 ? sym : sym == 16 ? len[i - 1] : 0, k);
			}
			if (!len[256]) return "no end-of-block code";
			if (!judge_build(&own[0], len, nl, 1) || !judge_build(&own[1], len + nl, no, 1)) return "bad code";
			s.dynamic++;
		}
		for (;;) {
			judge_refill(&b);
			int sym = judge_symbol(&b, &code[0]);
			if (sym < 0 || sym > 285) return "bad symbol";
			if (sym == 256) break;
			if (sym < 256) {
				if (at == size || want[at] != sym) return "wrong literal";
				JUDGE_MESSAGES(1);
				at++; s.literals++;
				needed = place = judge_place(&b);
				continue;
			}
			unsigned l = len_base[sym - 257] + judge_take(&b, len_extra[sym - 257]);
			if ((sym = judge_symbol(&b, &code[1])) < 0 || sym > 29) return "bad offset symbol";
			unsigned extra = sym < 4 ? 0 : (unsigned)sym / 2 - 1;
			unsigned d = (sym < 4 ? (unsigned)sym : (2u + (sym & 1)) << extra) + 1 + judge_take(&b, extra);
			if (d > at || d > window) return "offset too far back";
			if (l > size - at || memcmp(want + at, want + at - d, l)) return "wrong match";
			JUDGE_MESSAGES(l);
			at += l; s.matches++;
			needed = place = judge_place(&b);
		}
		if (judge_ran_out(&b)) return "ends too early";
	}
	if (judge_ran_out(&b)) return "ends too early";
	if (at != size) return "too little data";
	if (b.at - b.have / 8 != b.n) return "bytes behind the end";
	if (fmt == R_ZLIB && ((uint32_t)end[0] << 24 | end[1] << 16 | end[2] << 8 | end[3]) != judge_adler32(1, want, size)) return "wrong Adler-32";
	if (fmt == R_GZIP && ((uint32_t)end[3] << 24 | end[2] << 16 | end[1] << 8 | end[0]) != judge_crc32(0, want, size)) return "wrong CRC-32";
	if (fmt == R_GZIP && ((uint32_t)end[7] << 24 | end[6] << 16 | end[5] << 8 | end[4]) != (uint32_t)size) return "wrong size";
	if (stats) *stats = s;
	return NULL;
}
#endif
