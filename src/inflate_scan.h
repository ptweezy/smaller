/*
 * Finding the end of a block before decoding it.
 *
 * Lanes that start behind the end of a block work for nothing, so the lanes want to know
 * where it is. The end is marked by one symbol, whose code can come up at any bit position
 * by chance. But behind it, the next block begins, and that is easy to recognise: the
 * header of a dynamic block has to describe three complete codes, and a stored block
 * contains its size twice.
 *
 * So this looks for the code of the end of block symbol, followed by a type that isn't
 * static (one more known bit), at all bit positions, and checks what comes after it. The
 * search itself handles all 8 alignments of a byte at once: bit s of a table entry says
 * whether this half of a byte fits the pattern if the code starts at bit s. A wrong
 * result costs time, but does no harm.
 */

/* The header of the next block, if the search came across it */
struct next_header {
	u64 pos;			/* bit position in the original input, or ~0 */
	u64 end;			/* where its symbols start */
	unsigned num_litlen, num_offset;
	u8 lens[NUM_LITLEN + NUM_OFFSET + 8];
};

struct scan {
	u8 lo[3][16] ALIGNED(16), hi[3][16];	/* by byte of the pattern and value of 4 bits */
	unsigned eob_bits;
	u32 *pre;				/* scratch */
	struct next_header *next;
	size_t skipped;				/* as in struct input */
};

static void scan_init(struct scan *c, const struct tables *t, struct next_header *next, u32 *pre, size_t skipped)
{
	unsigned n = t->lens[EOB], before = 0;

	for (unsigned i = 0; i < EOB; i++)
		before += t->lens[i] == n;
	u32 code = (n > 1 ? t->lc.limit[n - 1] >> (16 - n) : 0) + before;
	/* the code, the next header's first bit (unknown), and a 0 */
	u32 value = 0, mask = ((1u << n) - 1) | 2u << n;
	for (unsigned i = 0; i < n; i++)
		value |= (code >> (n - 1 - i) & 1) << i;

	memset(c->lo, 0, sizeof(c->lo));
	memset(c->hi, 0, sizeof(c->hi));
	for (unsigned s = 0; s < 8; s++) {
		for (unsigned q = 0; q < 3; q++) {
			u8 m = (u8)(mask << s >> 8 * q), v = (u8)(value << s >> 8 * q);
			for (unsigned x = 0; x < 16; x++) {
				c->lo[q][x] |= (u8)((((x ^ v) & m & 15) == 0) << s);
				c->hi[q][x] |= (u8)((((x ^ v >> 4) & (m >> 4)) == 0) << s);
			}
		}
	}
	c->eob_bits = n;
	c->next = next;
	c->pre = pre;
	c->skipped = skipped;
}

/* Does another block follow if the end of block symbol is at 'pos'? */
static NOINLINE bool scan_check(const struct scan *c, const u8 *in, u64 pos)
{
	/* 64 >> (length - 1) for two code lengths of 3 bits, added up */
#define W(a) ((a) ? 128 >> (a) : 0)
#define W8(b) W(0) + W(b), W(1) + W(b), W(2) + W(b), W(3) + W(b), W(4) + W(b), W(5) + W(b), W(6) + W(b), W(7) + W(b)
	static const u8 weight[64] = { W8(0), W8(1), W8(2), W8(3), W8(4), W8(5), W8(6), W8(7) };
#undef W
#undef W8
	const u64 header = pos + c->eob_bits;
	u64 h = header, b = load64(in + (h >> 3)) >> (h & 7);

	if ((b >> 1 & 3) == BLOCK_STORED) {
		u32 v = load32(in + ((h + 3 + 7) >> 3));
		return (v >> 16) == (~v & 0xffff);
	}
	unsigned num_pre = 4 + (b >> 13 & 15), sum = 0;
	if ((b >> 1 & 3) != BLOCK_DYNAMIC || (b >> 3 & 31) > 29 || (b >> 8 & 31) > 29)
		return false;
	h += 17;
	b = load64(in + (h >> 3)) >> (h & 7) & (((u64)1 << 3 * num_pre) - 1);
	for (; b; b >>= 6)
		sum += weight[b & 63];
	if (sum != 128)
		return false;

	struct next_header *x = c->next;
	h = header + 3;
	x->pos = ~(u64)0;
	if (!zmash_read_lengths(x->lens, c->pre, in, &h, &x->num_litlen, &x->num_offset))
		return false;
	sum = 0;
	for (unsigned i = 0; i < x->num_litlen; i++)
		sum += (1u << 15 >> x->lens[i]) & (x->lens[i] ? ~0u : 0);
	if (sum != 1u << 15)
		return false;
	x->pos = header + 8 * (u64)c->skipped;
	x->end = h + 8 * (u64)c->skipped;
	return true;
}

/* The common part: 'found' has the bits of all alignments that fit, for codes that start in the byte 2 before */
static NOINLINE u64 scan_candidates(const struct scan *c, const u8 *in, size_t at, const u8 *found, u64 bytes, u64 from)
{
	for (; bytes; bytes &= bytes - 1) {
		unsigned j = ctz64(bytes);
		for (u32 a = found[j]; a; a &= a - 1) {
			u64 pos = (u64)(at + j) * 8 - 16 + ctz32(a);
			if (pos >= from && scan_check(c, in, pos))
				return pos;
		}
	}
	return ~(u64)0;
}

/* Returns the position of the first end of block symbol with a valid header behind it in bits
 * from..to of 'in', or ~0. The input has to be readable for DYNAMIC_HEADER_MAX + 64 bytes behind that. */
#if ARCH_X86
static NOINLINE TARGET_AVX2 u64 scan_avx2(const struct scan *c, const u8 *in, u64 from, u64 to)
{
#define TABLE(t) _mm256_broadcastsi128_si256(_mm_load_si128((const void *)(t)))
	const __m256i lo0 = TABLE(c->lo[0]), lo1 = TABLE(c->lo[1]), lo2 = TABLE(c->lo[2]);
	const __m256i hi0 = TABLE(c->hi[0]), hi1 = TABLE(c->hi[1]), hi2 = TABLE(c->hi[2]);
	const __m256i m = _mm256_set1_epi8(15), zero = _mm256_setzero_si256();
	__m256i prev0 = zero, prev1 = zero;

	for (size_t at = (size_t)(from >> 3), end = (size_t)(to >> 3) + 2; at <= end; at += 32) {
		__m256i v = _mm256_loadu_si256((const void *)(in + at));
		__m256i l = _mm256_and_si256(v, m), h = _mm256_and_si256(_mm256_srli_epi16(v, 4), m);
		__m256i r0 = _mm256_and_si256(_mm256_shuffle_epi8(lo0, l), _mm256_shuffle_epi8(hi0, h));
		__m256i r1 = _mm256_and_si256(_mm256_shuffle_epi8(lo1, l), _mm256_shuffle_epi8(hi1, h));
		__m256i r2 = _mm256_and_si256(_mm256_shuffle_epi8(lo2, l), _mm256_shuffle_epi8(hi2, h));
		__m256i a0 = _mm256_alignr_epi8(r0, _mm256_permute2x128_si256(prev0, r0, 0x21), 14);
		__m256i a1 = _mm256_alignr_epi8(r1, _mm256_permute2x128_si256(prev1, r1, 0x21), 15);
		__m256i r = _mm256_and_si256(_mm256_and_si256(a0, a1), r2);
		prev0 = r0;
		prev1 = r1;
		if (unlikely(!_mm256_testz_si256(r, r))) {
			u8 found[32] ALIGNED(32);
			_mm256_store_si256((void *)found, r);
			u64 pos = scan_candidates(c, in, at, found,
						  (u32)~_mm256_movemask_epi8(_mm256_cmpeq_epi8(r, zero)), from);
			if (pos != ~(u64)0)
				return pos;
		}
	}
	return ~(u64)0;
#undef TABLE
}

static NOINLINE TARGET_AVX512 u64 scan_avx512(const struct scan *c, const u8 *in, u64 from, u64 to)
{
#define TABLE(t) _mm512_broadcast_i32x4(_mm_load_si128((const void *)(t)))
	const __m512i lo0 = TABLE(c->lo[0]), lo1 = TABLE(c->lo[1]), lo2 = TABLE(c->lo[2]);
	const __m512i hi0 = TABLE(c->hi[0]), hi1 = TABLE(c->hi[1]), hi2 = TABLE(c->hi[2]);
	const __m512i m = _mm512_set1_epi8(15), zero = _mm512_setzero_si512();
	const __m512i ramp = _mm512_set_epi8(63, 62, 61, 60, 59, 58, 57, 56, 55, 54, 53, 52, 51, 50, 49, 48, 47, 46, 45, 44, 43,
					     42, 41, 40, 39, 38, 37, 36, 35, 34, 33, 32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22,
					     21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1, 0);
	const __m512i by2 = _mm512_add_epi8(ramp, _mm512_set1_epi8(62)), by1 = _mm512_add_epi8(ramp, _mm512_set1_epi8(63));
	__m512i prev0 = zero, prev1 = zero;

	for (size_t at = (size_t)(from >> 3), end = (size_t)(to >> 3) + 2; at <= end; at += 64) {
		__m512i v = _mm512_loadu_si512(in + at);
		__m512i l = _mm512_and_si512(v, m), h = _mm512_and_si512(_mm512_srli_epi16(v, 4), m);
		__m512i r0 = _mm512_and_si512(_mm512_shuffle_epi8(lo0, l), _mm512_shuffle_epi8(hi0, h));
		__m512i r1 = _mm512_and_si512(_mm512_shuffle_epi8(lo1, l), _mm512_shuffle_epi8(hi1, h));
		__m512i r2 = _mm512_and_si512(_mm512_shuffle_epi8(lo2, l), _mm512_shuffle_epi8(hi2, h));
		__m512i a0 = _mm512_permutex2var_epi8(prev0, by2, r0), a1 = _mm512_permutex2var_epi8(prev1, by1, r1);
		__m512i r = _mm512_ternarylogic_epi64(a0, a1, r2, 0x80);
		__mmask64 k = _mm512_test_epi8_mask(r, r);
		prev0 = r0;
		prev1 = r1;
		if (unlikely(k)) {
			u8 found[64] ALIGNED(64);
			_mm512_store_si512(found, r);
			u64 pos = scan_candidates(c, in, at, found, k, from);
			if (pos != ~(u64)0)
				return pos;
		}
	}
	return ~(u64)0;
#undef TABLE
}
#else
static NOINLINE u64 scan_neon(const struct scan *c, const u8 *in, u64 from, u64 to)
{
	const uint8x16_t lo0 = vld1q_u8(c->lo[0]), lo1 = vld1q_u8(c->lo[1]), lo2 = vld1q_u8(c->lo[2]);
	const uint8x16_t hi0 = vld1q_u8(c->hi[0]), hi1 = vld1q_u8(c->hi[1]), hi2 = vld1q_u8(c->hi[2]);
	const uint8x16_t m = vdupq_n_u8(15), zero = vdupq_n_u8(0);
	uint8x16_t prev0 = zero, prev1 = zero;

	for (size_t at = (size_t)(from >> 3), end = (size_t)(to >> 3) + 2; at <= end; at += 32) {
		uint8x16_t r[2];
		for (int i = 0; i < 2; i++) {
			uint8x16_t v = vld1q_u8(in + at + 16 * i);
			uint8x16_t l = vandq_u8(v, m), h = vshrq_n_u8(v, 4);
			uint8x16_t r0 = vandq_u8(vqtbl1q_u8(lo0, l), vqtbl1q_u8(hi0, h));
			uint8x16_t r1 = vandq_u8(vqtbl1q_u8(lo1, l), vqtbl1q_u8(hi1, h));
			uint8x16_t r2 = vandq_u8(vqtbl1q_u8(lo2, l), vqtbl1q_u8(hi2, h));
			r[i] = vandq_u8(vandq_u8(vextq_u8(prev0, r0, 14), vextq_u8(prev1, r1, 15)), r2);
			prev0 = r0;
			prev1 = r1;
		}
		uint8x16_t any = vorrq_u8(r[0], r[1]);
		if (unlikely(vmaxvq_u32(vreinterpretq_u32_u8(any)))) {
			u8 found[32];
			u64 bytes = 0;
			vst1q_u8(found, r[0]);
			vst1q_u8(found + 16, r[1]);
			for (int j = 0; j < 32; j++)
				bytes |= (u64)(found[j] != 0) << j;
			u64 pos = scan_candidates(c, in, at, found, bytes, from);
			if (pos != ~(u64)0)
				return pos;
		}
	}
	return ~(u64)0;
}
#endif

static u64 scan_block_end(const struct scan *c, const u8 *in, u64 from, u64 to)
{
	if (from >= to)
		return ~(u64)0;
#if ARCH_X86
	return cpu() & CPU_AVX512 ? scan_avx512(c, in, from, to) : scan_avx2(c, in, from, to);
#else
	return scan_neon(c, in, from, to);
#endif
}
