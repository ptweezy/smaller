/* Shared by the tests and fuzzers: random numbers, buffers next to unreadable
 * memory, test data, a generator of unusual DEFLATE streams, and zlib as the judge. */
#ifndef UTIL_H
#define UTIL_H
#include "../include/zmash.h"
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <unistd.h>
#include <zlib.h>

#define CHECK(cond, ...) do { if (!(cond)) { fprintf(stderr, "%s:%d: ", __FILE__, __LINE__); fprintf(stderr, __VA_ARGS__); fputc('\n', stderr); abort(); } } while (0)

/* CPU features to pretend: all, then without the best one, and so on until only the plain C code is left (0 ends it) */
static inline uint32_t fewer_features(uint32_t f) { return f & ~(1u << (31 - __builtin_clz(f))); }

typedef struct { uint64_t s; } rng;
static inline uint64_t rnd(rng *r) { uint64_t z = (r->s += 0x9E3779B97F4A7C15u); z = (z ^ z >> 30) * 0xBF58476D1CE4E5B9u; z = (z ^ z >> 27) * 0x94D049BB133111EBu; return z ^ z >> 31; }
static inline uint32_t below(rng *r, uint32_t n) { return n ? (uint32_t)((rnd(r) >> 32) * n >> 32) : 0; }
/* small numbers more often than large ones */
static inline uint32_t skewed(rng *r, uint32_t n) { uint32_t bits = below(r, 33); return below(r, n) >> (n > 1 ? below(r, 32 - (uint32_t)__builtin_clz(n) + 1) : 0) & (bits ? ~0u : 0); }

/* Memory with an unreadable page on both sides. at_end(b, n) is n bytes right
 * before the second one, at_start(b) starts right behind the first. */
typedef struct { uint8_t *p; size_t size; } guarded;
static inline guarded guarded_new(size_t max)
{
	size_t page = (size_t)sysconf(_SC_PAGESIZE), size = (max + page - 1) / page * page;
	uint8_t *p = mmap(NULL, size + 2 * page, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANON, -1, 0);
	CHECK(p != MAP_FAILED, "mmap failed");
	CHECK(!mprotect(p, page, PROT_NONE) && !mprotect(p + page + size, page, PROT_NONE), "mprotect failed");
	return (guarded){ p + page, size };
}
static inline uint8_t *at_end(guarded b, size_t n) { CHECK(n <= b.size, "buffer too small: %zu", n); return b.p + b.size - n; }
static inline uint8_t *at_start(guarded b) { return b.p; }

/* Test data of many kinds */
enum { NUM_KINDS = 12 };
static inline void make_data(rng *r, int kind, uint8_t *p, size_t n)
{
	static const char *const words[] = { "the ", "of ", "and ", "compression ", "a ", "in ", "speed", "ing ", "is ", "data", "block ", "\n", "Huffman ", "table ", ", ", ". " };
	size_t i = 0;
	switch (kind) {
	case 0: memset(p, 0, n); return;
	case 1: for (; i < n; i++) p[i] = (uint8_t)rnd(r); return;
	case 2: for (; i < n; i++) p[i] = (uint8_t)"ACGT"[below(r, 4)]; return;
	case 3: while (i < n) { const char *w = words[below(r, 16)]; while (*w && i < n) p[i++] = (uint8_t)*w++; } return;
	case 4: { uint32_t d = 1 + below(r, 40); for (; i < n; i++) p[i] = i < d ? (uint8_t)rnd(r) : p[i - d]; return; }
	case 5: while (i < n) { size_t k = 1 + skewed(r, 1000); uint8_t c = (uint8_t)rnd(r); while (k-- && i < n) p[i++] = c; } return;
	case 6: for (; i < n; i++) p[i] = (uint8_t)skewed(r, 256); return;
	case 7: for (; i < n; i++) p[i] = (uint8_t)(i % 4 == 3 ? i >> 10 : i % 4 == 0 ? i / 4 : below(r, 3)); return;
	case 8: for (; i < n; i++) p[i] = (uint8_t)('0' + below(r, 10)); return;
	case 9: /* copies from far away with changes */
		while (i < n) { if (i < 64 || !below(r, 8)) { p[i++] = (uint8_t)rnd(r); continue; }
			size_t k = 3 + skewed(r, 300), d = 1 + skewed(r, (uint32_t)(i < 32768 ? i : 32768)); while (k-- && i < n) { p[i] = p[i - d]; i++; } }
		return;
	case 10: for (; i < n; i++) p[i] = (uint8_t)(rnd(r) % 97 ? 'a' : rnd(r)); return;
	default: /* a mix of the others */
		while (i < n) { size_t k = 1 + skewed(r, 20000); if (k > n - i) k = n - i; make_data(r, (int)below(r, NUM_KINDS - 1), p + i, k); i += k; }
	}
}

/* zlib's opinion of a stream. Returns 0 if it is valid (then *used and *made are set), 1 if it is bad, 2 if it is cut off, 3 if the output doesn't fit. */
static inline int zlib_inflate(int format, const uint8_t *in, size_t n, uint8_t *out, size_t cap, size_t *used, size_t *made)
{
	z_stream z = { 0 };
	uint8_t none;
	CHECK(inflateInit2(&z, format == ZMASH_RAW ? -15 : format == ZMASH_ZLIB ? 15 : 31) == Z_OK, "inflateInit2");
	z.next_in = (Bytef *)(uintptr_t)in; z.avail_in = (uInt)n; z.next_out = cap ? out : &none; z.avail_out = (uInt)cap;
	int r = inflate(&z, Z_FINISH);
	*used = n - z.avail_in; *made = cap - z.avail_out;
	bool full = !z.avail_out;
	inflateEnd(&z);
	return r == Z_STREAM_END ? 0 : r == Z_DATA_ERROR || r == Z_NEED_DICT ? 1 : r == Z_BUF_ERROR || r == Z_OK ? (full ? 3 : 2) : (abort(), 1);
}
static inline size_t zlib_deflate(int format, int level, int strategy, int mem, int wbits, const uint8_t *in, size_t n, uint8_t *out, size_t cap)
{
	z_stream z = { 0 };
	CHECK(deflateInit2(&z, level, 8, format == ZMASH_RAW ? -wbits : format == ZMASH_ZLIB ? wbits : wbits + 16, mem, strategy) == Z_OK, "deflateInit2");
	z.next_in = (Bytef *)(uintptr_t)in; z.avail_in = (uInt)n; z.next_out = out; z.avail_out = (uInt)cap;
	CHECK(deflate(&z, Z_FINISH) == Z_STREAM_END, "deflate");
	n = cap - z.avail_out; deflateEnd(&z);
	return n;
}

/* Writes a stream bit by bit */
typedef struct { uint8_t *p; size_t cap; uint64_t bits; } bitw;
static inline void put(bitw *w, uint32_t v, int n) { for (int i = 0; i < n; i++, w->bits++) { CHECK(w->bits / 8 < w->cap, "stream too long"); if (w->bits % 8 == 0) w->p[w->bits / 8] = 0; w->p[w->bits / 8] |= (uint8_t)((v >> i & 1) << (w->bits % 8)); } }
static inline void put_code(bitw *w, uint32_t code, int n) { for (int i = n - 1; i >= 0; i--) put(w, code >> i & 1, 1); }
static inline size_t put_done(bitw *w) { return (size_t)((w->bits + 7) / 8); }
typedef struct { uint8_t len[320]; uint32_t code[320]; int n; } codes;
static inline void assign(codes *c)
{
	uint32_t count[16] = { 0 }, next[17] = { 0 };
	for (int i = 0; i < c->n; i++) count[c->len[i]]++;
	count[0] = 0;
	for (int i = 1; i <= 15; i++) next[i + 1] = (next[i] + count[i]) << 1;
	for (int i = 0; i < c->n; i++) if (c->len[i]) c->code[i] = next[c->len[i]]++;
}
/* Gives k random symbols of n, always including 'must' (if not negative), a random complete code. */
static inline void random_code(rng *r, codes *c, int n, int k, int must, int max_len)
{
	uint8_t leaf[320]; int m = 1, shape = (int)below(r, 4);
	leaf[0] = 0; c->n = n; memset(c->len, 0, sizeof c->len);
	if (k < 2) k = 2;
	while (m < k) { int i = shape == 0 ? (int)below(r, (uint32_t)m) : shape == 1 ? m - 1 - (int)below(r, m < 4 ? (uint32_t)m : 4) : shape == 2 ? (int)skewed(r, (uint32_t)m) : 0;
		if (shape == 3) for (int j = 1; j < m; j++) if (leaf[j] < leaf[i]) i = j;	/* all about the same length */
		 if (leaf[i] >= max_len) { i = 0; while (leaf[i] >= max_len) i++; } leaf[m++] = ++leaf[i]; }
	if (must >= 0) c->len[must] = leaf[--m];
	while (m) { int s = (int)below(r, (uint32_t)n); while (c->len[s]) s = (s + 1) % n; c->len[s] = leaf[--m]; }
	assign(c);
}
static const uint16_t G_lbase[] = { 3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258 };
static const uint8_t G_lext[] = { 0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0 };
static const uint16_t G_dbase[] = { 1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577 };
static const uint8_t G_dext[] = { 0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13 };

static inline void put_dynamic_header(rng *r, bitw *w, const codes *l, const codes *d)
{
	static const uint8_t order[] = { 16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15 };
	uint8_t all[640], sym[640], ext[640]; int n = 0, m = 0, nl = l->n, nd = d->n;
	while (nl > 257 && !l->len[nl - 1] && below(r, 50)) nl--;
	while (nd > 1 && !d->len[nd - 1] && below(r, 50)) nd--;
	memcpy(all, l->len, (size_t)nl); memcpy(all + nl, d->len, (size_t)nd); n = nl + nd;
	for (int i = 0; i < n;) {
		int run = 1; while (i + run < n && all[i + run] == all[i]) run++;
		if (all[i] == 0 && run >= 3 && below(r, 20)) { int k = run > 138 ? 138 : run; if (!below(r, 4)) k = 3 + (int)below(r, (uint32_t)k - 2); if (k > 10) { sym[m] = 18; ext[m++] = (uint8_t)(k - 11); } else { sym[m] = 17; ext[m++] = (uint8_t)(k - 3); } i += k; }
		else if (i && all[i] == all[i - 1] && run >= 3 && below(r, 20)) { int k = 3 + (int)below(r, run >= 6 ? 4 : (uint32_t)run - 2); sym[m] = 16; ext[m++] = (uint8_t)(k - 3); i += k; }
		else { sym[m] = all[i++]; ext[m++] = 0; }
	}
	bool used[19] = { 0 }; int k = 0; for (int i = 0; i < m; i++) if (!used[sym[i]]) { used[sym[i]] = true; k++; }
	codes p = { .n = 19 }, q; int ids[19], j = 0;
	if (k < 2) { used[used[0] ? 1 : 0] = true; k++; }
	random_code(r, &q, 19, k, -1, 7);
	for (int i = 0; i < 19; i++) if (used[i]) ids[j++] = i;
	j = 0; for (int i = 0; i < 19; i++) if (q.len[i]) p.len[ids[j++]] = q.len[i];
	assign(&p);
	int np = 19; while (np > 4 && !p.len[order[np - 1]]) np--;
	put(w, (uint32_t)(nl - 257), 5); put(w, (uint32_t)(nd - 1), 5); put(w, (uint32_t)(np - 4), 4);
	for (int i = 0; i < np; i++) put(w, p.len[order[i]], 3);
	for (int i = 0; i < m; i++) { put_code(w, p.code[sym[i]], p.len[sym[i]]); if (sym[i] >= 16) put(w, ext[i], sym[i] == 16 ? 2 : sym[i] == 17 ? 3 : 7); }
}
/* A random valid stream with codes that no compressor would choose. Returns the size of the output, which is in 'out'. */
static inline size_t random_stream(rng *r, bitw *w, uint8_t *out, size_t cap)
{
	size_t n = 0; int blocks = 1 + (int)skewed(r, 6);
	while (blocks--) {
		int type = (int)below(r, 8); codes l, d; type = type == 0 ? 0 : type == 1 ? 1 : 2;
		put(w, blocks == 0, 1); put(w, (uint32_t)type, 2);
		if (type == 0) {
			size_t k = skewed(r, 3000); if (k > cap - n) k = cap - n;
			while (w->bits % 8) put(w, (uint32_t)below(r, 2), 1);
			put(w, (uint32_t)k, 16); put(w, (uint32_t)k ^ 0xffff, 16);
			while (k--) { out[n] = (uint8_t)rnd(r); put(w, out[n++], 8); }
			continue;
		}
		if (type == 1) { l.n = 288; for (int i = 0; i < 288; i++) l.len[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8; d.n = 32; memset(d.len, 5, 32); assign(&l); assign(&d); }
		else {
			int k = (int)below(r, 10); random_code(r, &l, 286, 2 + (int)skewed(r, 285), 256, 15);
			if (k == 0) { memset(&d, 0, sizeof d); d.n = 30; } else if (k == 1) { memset(&d, 0, sizeof d); d.n = 30; d.len[below(r, 30)] = 1; assign(&d); } else random_code(r, &d, 30, 2 + (int)skewed(r, 29), -1, 15);
			put_dynamic_header(r, w, &l, &d);
		}
		int ls[288], nls = 0, ds[32], nds = 0; for (int i = 0; i < 286; i++) if (l.len[i] && i != 256) ls[nls++] = i;
		for (int i = 0; i < 30; i++) if (d.len[i]) ds[nds++] = i;
		/* Now and then a very large block, and half of the time symbols as often as their codes are made for */
		bool fitting = below(r, 2); int shortest = 15; for (int i = 0; i < nls; i++) if (l.len[ls[i]] < shortest) shortest = l.len[ls[i]];
		for (int k = below(r, 20) ? (int)skewed(r, 6000) : 5000 + (int)below(r, 65000); nls && k-- > 0;) {
			int s = ls[below(r, (uint32_t)nls)];
			for (int tries = 0; fitting && tries < 100 && below(r, 1u << (l.len[s] - shortest)); tries++) s = ls[below(r, (uint32_t)nls)];
			if (s < 256) { if (n == cap) break; out[n++] = (uint8_t)s; put_code(w, l.code[s], l.len[s]); continue; }
			if (!nds) continue;
			int x = s - 257, y = ds[below(r, (uint32_t)nds)]; uint32_t xe = below(r, 1u << G_lext[x]), ye = below(r, 1u << G_dext[y]); size_t len = G_lbase[x] + xe, dist = G_dbase[y] + ye;
			if (dist > n) { dist = G_dbase[y]; ye = 0; } if (dist > n || len > cap - n) continue;
			put_code(w, l.code[s], l.len[s]); put(w, xe, G_lext[x]); put_code(w, d.code[y], d.len[y]); put(w, ye, G_dext[y]);
			while (len--) { out[n] = out[n - dist]; n++; }
		}
		put_code(w, l.code[256], l.len[256]);
	}
	return n;
}
/* A valid stream with a block that contains the end of that block and the header of another one, but not where a symbol
 * starts: 'fakes' times among random literals. Returns the size of the output. */
static inline size_t fake_ends_stream(rng *r, bitw *w, uint8_t *out, size_t cap, int fakes)
{
	size_t n = 0; codes l, d, l2, d2; uint8_t bits[8 * 600], buf[600];
	do random_code(r, &l, 257, 257, 256, 14); while (l.len[256] < 8);
	random_code(r, &d, 30, 2 + (int)below(r, 28), -1, 9);
	put(w, 0, 1); put(w, 2, 2); put_dynamic_header(r, w, &l, &d);
	for (int k = 0; k <= fakes; k++) {
		for (int i = 3000 + (int)below(r, 30000); i-- && n < cap;) { uint8_t c = (uint8_t)rnd(r); out[n++] = c; put_code(w, l.code[c], l.len[c]); }
		if (k == fakes) break;
		for (bool done = false; !done;) {
			/* some bits, the code of the end, and a header; then decode all that as literals */
			bitw f = { buf, sizeof buf, 0 }; int skip = 1 + (int)below(r, 7), m = 0; size_t at = 0; uint8_t lit[8 * 600];
			put(&f, (uint32_t)rnd(r) & 127, skip); put_code(&f, l.code[256], l.len[256]); put(&f, 0, 1); put(&f, 2, 2);
			random_code(r, &l2, 286, 2 + (int)below(r, 100), 256, 12); random_code(r, &d2, 30, 2 + (int)below(r, 28), -1, 12); put_dynamic_header(r, &f, &l2, &d2);
			put(&f, (uint32_t)rnd(r), 16);
			for (size_t i = 0; i < f.bits; i++) bits[i] = buf[i / 8] >> i % 8 & 1;
			while (at + 14 < f.bits) {
				uint32_t c = 0; int s = -1, len = 0;
				while (s < 0) { c = c << 1 | bits[at++]; len++; for (int i = 0; i < 257; i++) if (l.len[i] == len && l.code[i] == c) s = i; }
				if (s == 256) break;
				lit[m++] = (uint8_t)s;
			}
			if (at + 14 < f.bits || n + (size_t)m > cap) { if (n + sizeof lit > cap) break; continue; }
			for (int i = 0; i < m; i++) { out[n++] = lit[i]; put_code(w, l.code[lit[i]], l.len[lit[i]]); }
			done = true;
		}
	}
	put_code(w, l.code[256], l.len[256]);
	put(w, 1, 1); put(w, 1, 2); put(w, 0, 7);	/* an empty last block, because the search for the end isn't used in that one */
	return n;
}
#endif
