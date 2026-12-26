/* A small compressor that nobody would use, for valid streams that the usual ones don't make. The "level" is the shape:
 *   1  one single block, however long the data is
 *   2  tiny blocks of 100 symbols
 *   3  Huffman codes only, without matches
 *   4  codes that are much longer than they have to be, up to 15 bits
 *   5  flushed every 1000 bytes: the block ends there, and an empty stored one follows */
#include "../library.h"

enum { ONE_BLOCK = 1, TINY_BLOCKS, NO_MATCHES, LONG_CODES, FLUSHED };
#define MATCH 0x80000000u	/* a token is a literal, or this | (length - 3) << 16 | (offset - 1) */
enum { WAYS = 4, HASH_BITS = 15 };

typedef struct { uint8_t *out; size_t at, cap; uint64_t buf; unsigned n; } writer;
typedef struct { int shape; uint32_t recent[1 << HASH_BITS][WAYS]; } cc;

static void put_bits(writer *w, unsigned v, unsigned n)
{
	w->buf |= (uint64_t)v << w->n;
	for (w->n += n; w->n >= 8; w->n -= 8, w->buf >>= 8, w->at++)
		if (w->at < w->cap) w->out[w->at] = (uint8_t)w->buf;
}

static unsigned len_symbol(unsigned len, unsigned *extra)
{
	unsigned s = 257, base = 3, n = 0;
	if (len == 258) { *extra = 0; return 285; }
	while (len >= base + (1u << n)) { base += 1u << n; s++; n = s < 265 ? 0 : (s - 261) / 4; }
	*extra = n;
	return s;
}
static unsigned offset_symbol(unsigned offset, unsigned *extra)
{
	unsigned o = offset - 1, top = 0;
	if (o < 4) { *extra = 0; return o; }
	while (o >> (top + 1)) top++;
	*extra = top - 1;
	return 2 * top + (o >> (top - 1) & 1);
}

/* Huffman code lengths of up to `max` bits. At least two symbols get one, which every decoder can read. */
static void make_lengths(const uint32_t *count, int n, int max, uint8_t *len)
{
	int order[288], parent[576], used = 0, last;
	uint64_t weight[576];
	memset(len, 0, (size_t)n);
	for (int i = 0; i < n; i++) if (count[i]) {
		int k = used++;
		for (; k && count[order[k - 1]] > count[i]; k--) order[k] = order[k - 1];
		order[k] = i;
	}
	for (int i = 0; used < 2; i++) if (!count[i]) { order[1] = order[0]; order[0] = i; used++; }
	for (int i = 0; i < used; i++) weight[i] = count[order[i]];
	last = used;
	for (int leaf = 0, node = used; last < 2 * used - 1; last++) {	/* join the two lightest again and again */
		weight[last] = 0;
		for (int k = 0; k < 2; k++) {
			int lighter = leaf < used && (node == last || weight[leaf] <= weight[node]) ? leaf++ : node++;
			weight[last] += weight[lighter];
			parent[lighter] = last;
		}
	}
	int depth[576], room = 1 << max; /* the code space that is left, in units of the longest code */
	depth[last - 1] = 0;
	for (int i = last - 2; i >= 0; i--) depth[i] = depth[parent[i]] + 1;
	for (int i = 0; i < used; i++) {
		len[order[i]] = (uint8_t)(depth[i] > max ? max : depth[i]);
		room -= 1 << (max - len[order[i]]);
	}
	while (room < 0) {	/* too much was cut off: make the longest one that isn't at the limit longer */
		int best = -1;
		for (int i = 0; i < used; i++) if (len[order[i]] < max && (best < 0 || len[order[i]] > len[best])) best = order[i];
		room += 1 << (max - ++len[best]);
	}
	for (int i = used - 1; room > 0; i = i ? i - 1 : used - 1)	/* and now the rest of the space can be used */
		if (1 << (max - len[order[i]]) <= room) room -= 1 << (max - len[order[i]]--);
}
static void make_codes(const uint8_t *len, int n, uint16_t *code)
{
	unsigned next = 0;
	for (unsigned l = 1; l <= 15; l++, next <<= 1) for (int i = 0; i < n; i++) if (len[i] == l) {
		unsigned r = 0;
		for (unsigned b = 0; b < l; b++) r |= (next >> b & 1) << (l - 1 - b);
		code[i] = (uint16_t)r; next++;
	}
}

static void write_block(writer *w, const uint32_t *token, size_t n, int last, int shape)
{
	static const uint8_t order[] = { 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };
	uint32_t count[320] = { 0 }, pre_count[19] = { 0 };
	uint8_t len[320], pre_len[19], rle[320], rle_extra[320];
	uint16_t code[320], pre_code[19];
	unsigned x, nl = 286, no = 30, np = 19, runs = 0;

	for (size_t i = 0; i < n; i++) {
		if (!(token[i] & MATCH)) { count[token[i]]++; continue; }
		count[len_symbol((token[i] >> 16 & 255) + 3, &x)]++;
		count[288 + offset_symbol((token[i] & 0x7fff) + 1, &x)]++;
	}
	count[256] = 1;
	if (shape == LONG_CODES) for (int i = 0; i < 320; i++) if (count[i]) { /* exaggerate how different they are */
		uint64_t c = count[i];
		while (c >> 10) c >>= 1;
		count[i] = (uint32_t)(c * c * c) | 1;
	}
	make_lengths(count, 286, 15, len); make_lengths(count + 288, 30, 15, len + 288);
	make_codes(len, 286, code); make_codes(len + 288, 30, code + 288);
	while (!len[nl - 1]) nl--;
	while (no > 1 && !len[288 + no - 1]) no--;

	uint8_t all[320];
	memcpy(all, len, nl); memcpy(all + nl, len + 288, no);
	for (unsigned i = 0, k; i < nl + no; i += k) {
		for (k = 1; i + k < nl + no && all[i + k] == all[i] && k < (all[i] ? 7u : 138u); k++) {}
		if (all[i] ? k > 3 : k > 2) { rle[runs] = all[i] ? 16 : k > 10 ? 18 : 17; rle_extra[runs] = (uint8_t)(all[i] ? k - 4 : k > 10 ? k - 11 : k - 3); }
		else { rle[runs] = all[i]; k = 1; }
		if (rle[runs] == 16) { rle[runs + 1] = 16; rle_extra[runs + 1] = rle_extra[runs]; rle[runs++] = all[i]; }
		runs++;
	}
	for (unsigned i = 0; i < runs; i++) pre_count[rle[i]]++;
	make_lengths(pre_count, 19, 7, pre_len); make_codes(pre_len, 19, pre_code);
	while (np > 4 && !pre_len[order[np - 1]]) np--;

	put_bits(w, (unsigned)last | 2 << 1, 3); put_bits(w, nl - 257, 5); put_bits(w, no - 1, 5); put_bits(w, np - 4, 4);
	for (unsigned i = 0; i < np; i++) put_bits(w, pre_len[order[i]], 3);
	for (unsigned i = 0; i < runs; i++) {
		put_bits(w, pre_code[rle[i]], pre_len[rle[i]]);
		if (rle[i] > 15) put_bits(w, rle_extra[i], rle[i] == 16 ? 2 : rle[i] == 17 ? 3 : 7);
	}
	for (size_t i = 0; i < n; i++) {
		if (!(token[i] & MATCH)) { put_bits(w, code[token[i]], len[token[i]]); continue; }
		unsigned l = (token[i] >> 16 & 255), o = token[i] & 0x7fff, s = len_symbol(l + 3, &x);
		put_bits(w, code[s], len[s]);
		if (x) put_bits(w, l & ((1u << x) - 1), x);
		s = 288 + offset_symbol(o + 1, &x);
		put_bits(w, code[s], len[s]);
		if (x) put_bits(w, o & ((1u << x) - 1), x);
	}
	put_bits(w, code[256], len[256]);
}

static size_t c_run(void *p, const uint8_t *in, size_t n, uint8_t *out, size_t cap)
{
	cc *c = p;
	writer w = { out, 0, cap, 0, 0 };
	size_t tokens = 0, limit = c->shape == ONE_BLOCK ? n : c->shape == TINY_BLOCKS ? 100 : 20000, start = 0, at = 0;
	uint32_t *token = malloc((R_MIN(n, limit) + 1) * sizeof *token);
	if (!token) return R_FAIL;
	memset(c->recent, 0, sizeof c->recent);
	do {
		size_t best = 0, from = 0, step = 1, most = R_MIN(258, n - at);
		if (at < n && c->shape != NO_MATCHES && n - at >= 4) {
			uint32_t v; memcpy(&v, in + at, 4);
			uint32_t *r = c->recent[v * 0x9e3779b1u >> (32 - HASH_BITS)];
			for (int i = 0; i < WAYS; i++) { /* they are stored as position + 1 */
				size_t q = r[i], l = 0;
				if (!q || at - --q > 32768 || at == q) continue;
				while (l < most && in[q + l] == in[at + l]) l++;
				if (l > best) { best = l; from = q; }
			}
		}
		if (at < n) {
			if (best >= 4) { token[tokens++] = MATCH | (uint32_t)(best - 3) << 16 | (uint32_t)(at - from - 1); step = best; }
			else token[tokens++] = in[at];
			for (; step; step--, at++) if (n - at >= 4) {
				uint32_t v; memcpy(&v, in + at, 4);
				uint32_t *r = c->recent[v * 0x9e3779b1u >> (32 - HASH_BITS)];
				memmove(r + 1, r, (WAYS - 1) * sizeof *r);
				*r = (uint32_t)at + 1;
			}
		}
		int flush = c->shape == FLUSHED && at - start >= 1000;
		if (at == n || tokens == limit || flush) {
			write_block(&w, token, tokens, at == n && !flush, c->shape);
			tokens = 0; start = at;
			if (flush) { put_bits(&w, at == n, 3); put_bits(&w, 0, -w.n & 7); put_bits(&w, 0, 16); put_bits(&w, 0xffff, 16); }
		}
	} while (at < n);
	put_bits(&w, 0, -w.n & 7);
	free(token);
	return w.at <= cap ? w.at : R_FAIL;
}
static void *c_new(int level, int fmt, size_t hint)
{
	(void)hint;
	if (fmt != R_RAW || level < 1 || level > FLUSHED) return NULL;
	cc *c = malloc(sizeof *c);
	if (c) c->shape = level;
	return c;
}
static void c_free(void *p) { free(p); }
static const int lv[] = { 1, 2, 3, 4, 5 };
static const library R = { "shapes", "1", lv, 5, 1u, c_new, c_run, c_free, 0, 0, 0, 0, 0, 0, 0 };
const library *library_get(void) { return &R; }
