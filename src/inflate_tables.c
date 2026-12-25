#include "inflate_tables.h"

static const u8 length_base[NUM_LITLEN - 257] = {	/* minus 3 */
	0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 20, 24, 28, 32, 40, 48, 56,
	64, 80, 96, 112, 128, 160, 192, 224, 255
};
static const u8 length_extra[NUM_LITLEN - 257] = {
	0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0
};
static const u16 offset_base[30] = {
	1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769,
	1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577
};
static const u8 offset_extra[30] = {
	0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13
};

static u32 reverse16(u32 v)
{
	v = (v & 0x5555) << 1 | (v >> 1 & 0x5555);
	v = (v & 0x3333) << 2 | (v >> 2 & 0x3333);
	v = (v & 0x0f0f) << 4 | (v >> 4 & 0x0f0f);
	return (v & 0xff) << 8 | v >> 8;
}

/* The next code of n bits after 'code', both with their bits reversed. (After the
 * last one, the result is meaningless.) */
INLINE u32 next_reversed(u32 code, unsigned n)
{
	u32 zeros = ~code & ((1u << n) - 1);
	u32 bit = 1u << bsr32(zeros | 1);
	return (code & (bit - 1)) | bit;
}

/*
 * Entries of the code length code:
 *	Bit 2-0:	bits of the code
 *	Bit 7-3:	bits including the extra ones
 *	Bit 14-8:	mask for the extra bits
 *	Bit 18-15:	repeat count without them
 *	Bit 27-24:	length to write, unless
 *	Bit 31:		it is the previous one
 */
static const u32 pre_entry[NUM_PRECODE] = {
#define P(v) 0u << 3 | 1u << 15 | (v) << 24
	P(0u), P(1u), P(2u), P(3u), P(4u), P(5u), P(6u), P(7u), P(8u), P(9u), P(10u), P(11u), P(12u), P(13u), P(14u), P(15u),
#undef P
	2u << 3 | 3u << 8 | 3u << 15 | 1u << 31,
	3u << 3 | 7u << 8 | 3u << 15,
	7u << 3 | 127u << 8 | 11u << 15
};

static bool build_pre(u32 *pre, const u8 *lens)
{
	unsigned count[8] = { 0 }, space = 0;

	for (int i = 0; i < NUM_PRECODE; i++)
		count[lens[i]]++;
	for (int n = 1; n <= 7; n++)
		space += count[n] << (7 - n);
	if (space != 128)
		return false;

	u32 code = 0;
	for (unsigned n = 1; n <= 7; n++) {
		if (!count[n])
			continue;
		for (unsigned s = 0; s < NUM_PRECODE; s++) {
			if (lens[s] != n)
				continue;
			u32 e = pre_entry[s] + n * 9;
			for (u32 i = code; i < 128; i += 1u << n)
				pre[i] = e;
			code = next_reversed(code, n);
		}
	}
	return true;
}

bool zmash_read_lengths(u8 *lens, u32 *pre, const u8 *in, u64 *pos, unsigned *num_litlen, unsigned *num_offset)
{
	static const u8 order[NUM_PRECODE] = { 16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15 };
	u8 pre_lens[NUM_PRECODE] = { 0 };
	u64 p = *pos;
	u64 b = load64(in + (p >> 3)) >> (p & 7);
	unsigned nl = 257 + (b & 31), no = 1 + (b >> 5 & 31), np = 4 + (b >> 10 & 15);

	p += 14;
	*pos = p;
	if (nl > 286 || no > 30)
		return false;
	b = load64(in + (p >> 3)) >> (p & 7);	/* 57 bits are enough for all 19 */
	for (unsigned i = 0; i < np; i++, b >>= 3)
		pre_lens[order[i]] = b & 7;
	p += 3 * np;
	*pos = p;
	if (!build_pre(pre, pre_lens))
		return false;

	/*
	 * Each step writes 8 lengths and moves on by as many as there are. A run
	 * of zeros can be longer than that, so the array starts out as zeros.
	 */
	u8 buf[NUM_LITLEN + NUM_OFFSET + 138 + 8];
	u8 *l = buf, *end = buf + nl + no;
	u64 prev = ~(u64)0;	/* marks a repeat without a previous length */

	memset(buf, 0, NUM_LITLEN + NUM_OFFSET);
	do {
		b = load64(in + (p >> 3)) >> (p & 7);
		for (int i = 0; i < 4; i++) {	/* at most 14 bits each */
			u32 e = pre[b & 127];
			u64 same = (u64)((s64)(int32_t)e >> 63);
			unsigned count = (e >> 15 & 15) + ((unsigned)(b >> (e & 7)) & (e >> 8 & 127));

			prev = (prev & same) | (e >> 24 & 15) * 0x0101010101010101u;
			store64(l, prev);
			l += count;
			p += e >> 3 & 31;
			b >>= e >> 3 & 31;
			if (l >= end)
				break;
		}
	} while (l < end);
	*pos = p;
	if (l != end || buf[0] > MAX_CODELEN)
		return false;

	memcpy(lens, buf, nl + no);
	*num_litlen = nl;
	*num_offset = no;
	return lens[EOB] != 0;
}

void zmash_static_lengths(struct tables *t)
{
	memset(t->lens, 8, 144);
	memset(t->lens + 144, 9, 112);
	memset(t->lens + 256, 7, 24);
	memset(t->lens + 280, 8, 8);
	memset(t->lens + NUM_LITLEN, 5, NUM_OFFSET);
}

/* Counts and sorts the symbols of a code. Returns false if it is invalid. Like in
 * zlib, a code is allowed to be incomplete if it has no symbol, or one of one bit. */
static bool sort_code(struct canonical *c, const u8 *lens, unsigned num, u16 *count)
{
	u16 next[MAX_CODELEN + 1];
	unsigned total = 0, max = 0;
	u32 code = 0;

	memset(count, 0, (MAX_CODELEN + 1) * sizeof(count[0]));
	for (unsigned i = 0; i < num; i++)
		count[lens[i]]++;
	count[0] = 0;
	for (unsigned n = 1; n <= MAX_CODELEN; n++) {
		next[n] = (u16)total;
		total += count[n];
		c->first[n] = (int)next[n] - (int)code;
		code += count[n];
		if (code > 1u << n)
			return false;
		c->limit[n] = code << (16 - n);
		code <<= 1;
		if (count[n])
			max = n;
	}
	if (c->limit[MAX_CODELEN] != 1u << 16 && max > 1)
		return false;
	next[0] = NUM_LITLEN;	/* the unused symbols all go there */
	for (unsigned i = 0; i < num; i++) {
		unsigned n = lens[i];
		c->sorted[next[n]] = (u16)i;
		next[n] += n != 0;
	}
	return true;
}

u32 zmash_decode_long(const struct canonical *c, u32 bits)
{
	u32 v = reverse16(bits & 0xffff);

	for (unsigned n = 1; n <= MAX_CODELEN; n++)
		if (v < c->limit[n])
			return (u32)c->sorted[c->first[n] + (int)(v >> (16 - n))] << 4 | n;
	return 0;
}

u32 zmash_litlen_entry(unsigned sym, unsigned n, u32 bits, unsigned avail)
{
	if (sym < 256)
		return 63 | 1u << 6 | ENTRY_NO_OFFSET | sym << 10 | ENTRY_TOTAL(n);
	if (sym == EOB)
		return ENTRY_EOB(n);
	if (sym > 285)
		return ENTRY_INVALID;

	unsigned x = length_extra[sym - 257], len = length_base[sym - 257];
	u32 e = (n + x) * (1 + ENTRY_TOTAL(1));
	if (n + x <= avail) {
		len += bits >> n & ((1u << x) - 1);
		x = 0;
	}
	if (x || len + MIN_MATCH > SHORT_MATCH)
		return e | ENTRY_SPECIAL | (x ? ENTRY_LONG : 0) | x << 10 | len << 18;
	return e | (len + MIN_MATCH) << 18;
}

u64 zmash_offset_info(unsigned sym, unsigned n)
{
	unsigned x = offset_extra[sym];
	return (n + x) | n << 8 | (u32)offset_base[sym] << 16 | (u64)((1u << x) - 1) << 48;
}

static void build_offset(struct tables *t, const u16 *count)
{
	const u16 *sym = t->oc.sorted;
	u32 code = 0;

	/* Codes that are too long, invalid or missing */
	for (unsigned i = 0; i < 1u << OFFSET_BITS; i++) {
		t->offset_bits[i] = OFFSET_BITS_LONG;
		t->offset_info[i] = 0;
		t->offset_sym[i] = 0;
		t->offset_x[i] = OFFSET_BITS_LONG;
	}
	for (unsigned n = 1; n <= OFFSET_BITS; n++) {
		for (unsigned k = count[n]; k; k--, sym++) {
			if (*sym < 30) {
				u64 info = zmash_offset_info(*sym, n);
				unsigned x = offset_extra[*sym];
				u8 bits = (u8)(n + x);
				u32 ox = offset_x(offset_base[*sym], bits, x);
				t->offset_shape[*sym] = bits | x << 8 | (*sym < 4 ? *sym : 2u | (*sym & 1)) << 30;
				for (u32 i = code; i < 1u << OFFSET_BITS; i += 1u << n) {
					t->offset_sym[i] = (u8)*sym;
					t->offset_bits[i] = bits;
					t->offset_info[i] = info;
					t->offset_x[i] = ox;
				}
			}
			code = next_reversed(code, n);
		}
	}
	/* What entries without an offset find there (bit 8), and those that make the lanes stop (bit 9) */
	memset(t->offset_bits + OFFSET_DUMMY, 0, 1 << OFFSET_BITS);
	memset(t->offset_bits + OFFSET_DUMMY * 2, OFFSET_BITS_LONG, 2 << OFFSET_BITS);
	for (unsigned i = 0; i < 1u << OFFSET_BITS; i++) {
		t->offset_x[OFFSET_DUMMY + i] = offset_x(DUMMY_OFFSET, 0, 0);
		t->offset_x[OFFSET_DUMMY * 2 + i] = OFFSET_BITS_LONG;
		t->offset_x[OFFSET_DUMMY * 3 + i] = OFFSET_BITS_LONG;
	}
}

/*
 * Builds the litlen table with 'bits' index bits.
 *
 * A literal of n bits leaves bits - n for a second symbol. The entries for all
 * literals of that length need the same table of second symbols, just with their
 * own literal added. That table has bits - n index bits, so going through the
 * literals from long to short, it doubles with every step.
 */
static void build_litlen(struct tables *t, const u16 *count, unsigned bits)
{
	const struct canonical *c = &t->lc;
	const u32 size = 1u << bits;
	u32 *table = t->litlen, *second = t->second;
	const u32 none = 63 | 1u << 6 | ENTRY_NO_OFFSET;
	u32 code[MAX_CODELEN + 2];	/* first code of each length, reversed */
	u16 start[MAX_CODELEN + 2];	/* its place in c->sorted */
	struct { u32 code; u8 n, sym; } resolved[LITLEN_BITS_MAX + 1][8];
	u8 num_resolved[LITLEN_BITS_MAX + 1] = { 0 };

	/* The codes that don't fit in the index are the last ones. */
	u32 first_long = c->limit[bits] >> (16 - bits);
	if (first_long < size) {
		u32 i = reverse16(first_long) >> (16 - bits);
		for (u32 k = first_long; k < size; k++) {
			table[i] = ENTRY_INVALID;
			i = next_reversed(i, bits);
		}
	}

	start[1] = 0;
	code[1] = 0;
	for (unsigned n = 1; n <= bits; n++) {
		u32 first = n > 1 ? c->limit[n - 1] >> (16 - n) : 0;
		code[n] = reverse16(first) >> (16 - n);
		start[n + 1] = start[n] + count[n];
	}

	/* The end of the block and the lengths, which come last within each code length */
	for (unsigned n = 1; n <= bits; n++) {
		u32 i = 0;
		unsigned k = start[n + 1];
		while (k > start[n] && c->sorted[k - 1] >= EOB)
			k--;
		if (k == start[n + 1])
			continue;
		i = reverse16((c->limit[n] >> (16 - n)) - (start[n + 1] - k)) >> (16 - n);
		for (; k < start[n + 1]; k++) {
			unsigned sym = c->sorted[k], x = sym == EOB ? 0 : length_extra[sym - 257];
			if (n + x <= bits) {
				for (u32 v = 0; v < 1u << x; v++) {
					u32 e = zmash_litlen_entry(sym, n, v << n, n + x);
					for (u32 j = i | v << n; j < size; j += 1u << (n + x))
						table[j] = e;
				}
				if (sym != EOB && sym < 286) {
					unsigned at = n + x, m = num_resolved[at];
					if (m < 8) {
						resolved[at][m].code = i;
						resolved[at][m].n = (u8)n;
						resolved[at][m].sym = (u8)(sym - 257);
						num_resolved[at]++;
					}
				}
			} else {
				u32 e = zmash_litlen_entry(sym, n, 0, n);
				for (u32 j = i; j < size; j += 1u << n)
					table[j] = e;
			}
			i = next_reversed(i, n);
		}
	}

	/* The literals. 'second' has 'left' index bits. */
	second[0] = none;
	for (unsigned left = 0; left < bits; left++) {
		unsigned n = bits - left;
		if (left) {
			/* Double it. The bits up to the offset code include the
			 * literal's, which has one bit less than in the last round. */
			u32 half = 1u << (left - 1);
			for (u32 j = 0; j < half; j++) {
				u32 e = second[j];
				e -= ~e >> 8 & 1;
				second[j] = second[j + half] = e;
			}
			u32 i = code[left];
			for (unsigned k = start[left]; k < start[left + 1] && c->sorted[k] < 256; k++) {
				second[i] = 63 | 2u << 6 | ENTRY_NO_OFFSET | (u32)c->sorted[k] << 18 | ENTRY_TOTAL(left);
				i = next_reversed(i, left);
			}
			for (unsigned m = 0; m < num_resolved[left]; m++) {
				unsigned s = resolved[left][m].sym, n2 = resolved[left][m].n;
				for (u32 v = 0; v < 1u << (left - n2); v++) {
					u32 len = length_base[s] + v + MIN_MATCH;
					if (len <= SHORT_MATCH)
						second[resolved[left][m].code | v << n2] =
							(n + left) | 1u << 6 | len << 18 | ENTRY_TOTAL(left);
				}
			}
		}
		u32 i = code[n];
		for (unsigned k = start[n]; k < start[n + 1] && c->sorted[k] < 256; k++) {
			u32 add = (u32)c->sorted[k] << 10 | ENTRY_TOTAL(n);
			for (u32 j = 0; j < 1u << left; j++)
				table[i + (j << n)] = second[j] + add;
			i = next_reversed(i, n);
		}
	}
	t->litlen_bits = bits;
}

/* Finds out whether at least 3/4 of the entries are literals with the same number of bits. */
static u32 find_flat(const struct canonical *c, const u16 *count, unsigned bits)
{
	unsigned at = 0;

	for (unsigned n = 1; n <= bits; at += count[n++]) {
		if (count[n] < 3u << n >> 2)
			continue;
		unsigned literals = count[n];	/* They come first. */
		while (literals && c->sorted[at + literals - 1] >= EOB)
			literals--;
		/* An entry has two of them if there is room. */
		unsigned k = 2 * n <= bits ? 2 : 1;
		u32 share = literals << (16 - n);
		if (k == 2)
			share = (u32)((u64)share * share >> 16);
		return share < 3u << 14 ? 0 : ENTRY_TOTAL(k * n) | k << 6 | ENTRY_NO_OFFSET;
	}
	return 0;
}

/* Works out what to expect if every code of n bits comes up once in 2^n symbols. */
static void set_expectations(struct tables *t, unsigned num_litlen, unsigned num_offset)
{
	const u8 *l = t->lens, *o = t->lens + num_litlen;
	u32 bits = 0, matches = 0, long_ones = 0, offset_bits = 0;	/* times 2^15 */

	for (unsigned i = 0; i < num_litlen; i++) {
		u32 share = (1u << 15 >> l[i]) & (l[i] ? ~0u : 0);
		bits += share * l[i];
		if (i > EOB) {
			bits += share * length_extra[i - 257];
			matches += share;
			if (length_base[i - 257] + MIN_MATCH > SHORT_MATCH)
				long_ones += share;
		}
	}
	for (unsigned i = 0; i < MIN(num_offset, 30); i++)
		offset_bits += ((1u << 15 >> o[i]) & (o[i] ? ~0u : 0)) * (o[i] + offset_extra[i]);
	t->symbol_bits = (bits >> 5) + (u32)((u64)matches * offset_bits >> 20);
	t->long_matches = long_ones * 20 > matches;
}

bool zmash_build_tables(struct tables *t, unsigned num_litlen, unsigned num_offset, unsigned litlen_bits)
{
	u16 count[MAX_CODELEN + 1];

	if (!sort_code(&t->oc, t->lens + num_litlen, num_offset, count))
		return false;
	const bool one_offset = count[1];
	build_offset(t, count);
	if (!sort_code(&t->lc, t->lens, num_litlen, count))
		return false;
	build_litlen(t, count, litlen_bits);
	set_expectations(t, num_litlen, num_offset);
	t->flat = find_flat(&t->lc, count, litlen_bits);
	/* If a length and an offset have codes of one bit, most tokens are probably the same. */
	t->lanes_fit = !t->flat && !(count[1] && one_offset);
	return true;
}
