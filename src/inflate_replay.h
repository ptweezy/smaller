/*
 * Turns the records that the lanes leave (see inflate_lanes.h) into output.
 *
 * replay_scalar() goes through them one by one. It is for the first bytes of the output and
 * the last ones, where the others can't be used:
 *
 * replay_avx2() and replay_neon() (inflate_replay_groups.h) first work out what every record
 * of a group needs, in vectors, and then write their output. What goes from one record to the
 * next is only the output position, so there is nothing to wait for, and every record does
 * the same: it stores two literals and copies 32 bytes, needed or not. Only groups with longer
 * matches decide for each record. replay_avx2_wide() always copies 64 bytes, for blocks where
 * those are common.
 *
 * replay_avx512() (inflate_replay_chunks.h) goes one step further and works out all output
 * positions in vectors, too. Records that are only literals then disappear: they become part of
 * the literals in front of the next match.
 */

enum { REPLAY_DONE, REPLAY_EOB, REPLAY_INVALID, REPLAY_FULL };

#define RECORD_PARTS	(ARCH_ARM64 + 2)	/* see inflate_lanes.h */
#define CHUNK		64	/* records at a time */
#define REPLAY_MARGIN	320	/* writable bytes needed behind the output */

/* pattern[d][i] = i % d: repeats the first d bytes of a vector */
#define P1(d, i) (u8)((i) % ((d) + !(d)))
#define P8(d, i) P1(d, i), P1(d, i + 1), P1(d, i + 2), P1(d, i + 3), P1(d, i + 4), P1(d, i + 5), P1(d, i + 6), P1(d, i + 7)
#define P32(d) { P8(d, 0), P8(d, 8), P8(d, 16), P8(d, 24) }
#define P32x8(d) P32(d), P32(d + 1), P32(d + 2), P32(d + 3), P32(d + 4), P32(d + 5), P32(d + 6), P32(d + 7)
static const u8 pattern[32][32] ALIGNED(32) = { P32x8(0), P32x8(8), P32x8(16), P32x8(24) };
#undef P1
#undef P8
#undef P32
#undef P32x8

#if ARCH_X86
#  define TARGET_VEC32 TARGET_AVX2
typedef __m256i v32;
#  define LOAD32(p) _mm256_loadu_si256((const void *)(p))
#  define STORE32(p, v) _mm256_storeu_si256((void *)(p), v)
#else
#  define TARGET_VEC32
typedef uint8x16x2_t v32;
#  define LOAD32(p) vld1q_u8_x2(p)
#  define STORE32(p, v) vst1q_u8_x2(p, v)
#endif

/*
 * Copies a match of any kind. May write up to COPY_LONG_MAX bytes, however short the match is: with a
 * fixed number of steps, there is no loop whose end would be mispredicted.
 */
#define COPY_LONG_MAX	288
INLINE TARGET_VEC32 u8 *copy_long(u8 *out, u32 offset, u32 len)
{
	u8 *end = out + len;
	const u8 *src = out - offset;

	if (likely(offset >= 32)) {
		for (int i = 0; i < COPY_LONG_MAX; i += 32)
			STORE32(out + i, LOAD32(src + i));
		return end;
	}
	v32 v;
#if ARCH_X86
	if (offset <= 16) {
		v = _mm256_broadcastsi128_si256(_mm_loadu_si128((const void *)src));
		v = _mm256_shuffle_epi8(v, _mm256_load_si256((const void *)pattern[offset]));
	} else {
		__m128i a = _mm_loadu_si128((const void *)src), b = _mm_loadu_si128((const void *)(src + offset - 16));
		/* bytes 16 to 31 are src[16..offset) and then src[0..] again */
		__m128i idx = _mm_load_si128((const void *)(pattern[offset] + 16));
		__m128i from_b = _mm_shuffle_epi8(b, _mm_sub_epi8(idx, _mm_set1_epi8((char)(offset - 16))));
		__m128i from_a = _mm_shuffle_epi8(a, idx);
		__m128i wrapped = _mm_cmpgt_epi8(_mm_set1_epi8(16), idx);
		v = _mm256_set_m128i(_mm_blendv_epi8(from_b, from_a, wrapped), a);
	}
#else
	v32 s = LOAD32(src);
	v.val[0] = vqtbl2q_u8(s, vld1q_u8(pattern[offset]));
	v.val[1] = vqtbl2q_u8(s, vld1q_u8(pattern[offset] + 16));
#endif
	/* the largest multiple of the offset up to 32 */
	u32 step = pattern[offset][31] == offset - 1 ? 32 : 31 - pattern[offset][31];
	do {
		STORE32(out, v);
		out += step;
	} while (out < end);
	return end;
}

/* The offset that a record stands for */
INLINE u32 record_offset(const struct tables *t, const u32 *rec, size_t rest)
{
#if ARCH_ARM64
	u32 x = rec[2 * rest], extra = (x >> 8 & 0xff) - 224, shift = (x & 0xff) - extra;

	(void)t;
	return (x >> 16) + (rec[rest] >> shift & ((1u << extra) - 1));
#else
	u32 c = rec[rest], info = t->offset_shape[t->offset_sym[(u8)c]];
	u32 bits = info & 31, extra = info >> 8 & 31;

	return ((info >> 30) << extra | (c >> (bits - extra) & ((1u << extra) - 1))) + 1;
#endif
}

/*
 * Output for records *recp to end, or as far as *why says. The record at *recp is then the one that
 * needs another treatment. 'rest' is how much further a record's next part is.
 */
#define REPLAY_ARGS const struct tables *t, const u32 **recp, const u32 *end, size_t rest, const u8 *out_begin,	\
		    u8 *out, u8 *out_end, int *why

/* Records that end the replay or a chunk. Returns false if this isn't one. */
INLINE bool replay_stop(u32 e, int *why)
{
	if ((e & ENTRY_SPECIAL) != ENTRY_SPECIAL)
		return false;
	if (e & ENTRY_NO_OFFSET) {
		*why = e & ENTRY_LONG ? REPLAY_INVALID : REPLAY_EOB;
		return true;
	}
	return false;
}

static NOINLINE TARGET_VEC32 u8 *replay_scalar(REPLAY_ARGS)
{
	const u32 *rec = *recp;

	*why = REPLAY_DONE;
	for (; rec < end; rec++) {
		u32 e = rec[0], c = rec[rest];
		u32 literals = e >> 6 & 3, len = e >> 18 & 0xff, offset;

		if (unlikely(literals == 3)) {
			if (replay_stop(e, why))
				break;
			len += MIN_MATCH;
			literals = 0;
		}
		if (unlikely((size_t)(out_end - out) < 2 + len + REPLAY_MARGIN)) {
			*why = REPLAY_FULL;
			break;
		}
		store16(out, (u16)(e >> 10));
		if (e & ENTRY_NO_OFFSET) {
			out += literals;
			continue;
		}
		if (unlikely(e & ENTRY_LONG)) {
			literals = c >> 8 & 1;
			len -= literals;
			offset = (c >> 16) + 1;
		} else {
			offset = record_offset(t, rec, rest);
		}
		if (unlikely(offset > (size_t)(out - out_begin) + literals)) {
			*why = REPLAY_INVALID;
			break;
		}
		out += literals;
		if (likely(offset >= 32 && len <= 32)) {
			STORE32(out, LOAD32(out - offset));
			out += len;
		} else {
			out = copy_long(out, offset, len);
		}
	}
	*recp = rec;
	return out;
}

/*
 * A record in one of replay_avx2()'s or replay_neon()'s groups that isn't done after copying 64 bytes.
 * Returns the new output position, or NULL if the replay ends here for the reason in *why.
 */
static NOINLINE TARGET_VEC32 u8 *replay_odd(const struct tables *t, const u32 *rec, size_t rest, const u8 *out_begin,
					    u8 *out, u8 *out_end, int *why)
{
	const u32 e = *rec;
	u32 literals = e >> 6 & 3, len = e >> 18 & 0xff, offset;

	if (literals == 3) {
		if (replay_stop(e, why))
			return NULL;
		len += MIN_MATCH;
		literals = 0;
	}
#if RECORD_PARTS == 2
	if (e & ENTRY_LONG) {
		literals = rec[rest] >> 8 & 1;
		len -= literals;
		offset = (rec[rest] >> 16) + 1;
	} else
#endif
		offset = record_offset(t, rec, rest);
	store16(out, (u16)(e >> 10));
	out += literals;
	if (unlikely(offset > (size_t)(out - out_begin))) {
		*why = REPLAY_INVALID;
		return NULL;
	}
	if (unlikely(out_end - out < (ptrdiff_t)len + 1024)) {
		*why = REPLAY_FULL;
		return NULL;
	}
	return copy_long(out, offset, len);
}

#if ARCH_X86
/*
 * A chunk of records, without those that are only literals. But the last of every 8 stays, so that there
 * are never more than 16 literals in a row. Positions are relative to 'base', WINDOW_SIZE before
 * the chunk's output, so that all of them are positive and fit in 16 bits.
 */
struct chunk {
	/* 16 more, because the copy loop may go a few too far */
	u32 run[1 + CHUNK + 16] ALIGNED(64);	/* bit 15-0: where the literals go (= where the last match ended),
						 * bit 31-16: where they are in 'literals' */
	u32 copy[CHUNK + 16] ALIGNED(64);	/* bit 15-0: where the match goes, bit 31-16: where it comes from */
	u8 literals[2 * CHUNK + 16] ALIGNED(64);
	u64 kept;			/* which records are in the lists */
	/* and by place in the lists: */
	u64 special;			/* they need more than 32 bytes, or something else */
	u64 special64;			/* the same for 64 bytes */
	u64 far;			/* offsets that reach behind the start of the output */
	int num;
};

/* Ends the lists with a few harmless records for the copy loop to run into. */
INLINE void finish_chunk(struct chunk *ch, int num)
{
	u32 end = ch->run[num] & 0xffff;

	for (int i = 0; i < 4; i++) {
		ch->run[num + 1 + i] = end;
		ch->copy[num + i] = end | (end - DUMMY_OFFSET) << 16;
	}
	ch->num = num;
}

INLINE TARGET_AVX512 void prepare_avx512(struct chunk *ch, const struct tables *t, const u32 *rec, size_t rest, int n,
					 size_t done)
{
	const __m512i sym0 = _mm512_load_si512(t->offset_sym), sym1 = _mm512_load_si512(t->offset_sym + 64);
	const __m512i sym2 = _mm512_load_si512(t->offset_sym + 128), sym3 = _mm512_load_si512(t->offset_sym + 192);
	const __m512i shape0 = _mm512_load_si512(t->offset_shape), shape1 = _mm512_load_si512(t->offset_shape + 16);
	/* unaligned bytes of an entry: from bit 6 (number of literals), 18 (length), 6 and 6 */
	const __m512i fields = _mm512_set1_epi64(0x2626322606061206);
	const __m512i twice = _mm512_set1_epi32(0x01000100), zero = _mm512_setzero_si512();
	const __m512i dup = _mm512_or_si512(twice, _mm512_set4_epi32(0x0c0c0c0c, 0x08080808, 0x04040404, 0));
	/* words 0, 2, 4 ... and 1, 3, 5 ... of two vectors */
	const __m512i even = _mm512_set_epi16(62, 60, 58, 56, 54, 52, 50, 48, 46, 44, 42, 40, 38, 36, 34, 32, 30, 28, 26, 24,
					      22, 20, 18, 16, 14, 12, 10, 8, 6, 4, 2, 0);
	const __m512i odd = _mm512_or_si512(even, _mm512_set1_epi16(1));
	const u32 lowest = done < WINDOW_SIZE ? (u32)(WINDOW_SIZE - done) << 16 : 0;
	__m512i sum = _mm512_set1_epi32(WINDOW_SIZE);
	u64 kept = 0, special = 0, special64 = 0, far = 0;
	int num = 0;

	ch->run[0] = WINDOW_SIZE;
	for (int i = 0; i < n; i += 32) {
		__m512i counts[2], pairs[2];
		for (int j = 0; j < 2; j++) {
			const u32 *r = rec + i + 16 * j;
			const __m512i e = _mm512_loadu_si512(r), c = _mm512_loadu_si512(r + rest);

			/* offset - 1 is the symbol's two highest bits and then the extra bits */
			__m512i sym = _mm512_mask_mov_epi8(_mm512_permutex2var_epi8(sym0, c, sym1), _mm512_movepi8_mask(c),
							   _mm512_permutex2var_epi8(sym2, c, sym3));
			__m512i shape = _mm512_permutex2var_epi32(shape0, sym, shape1);
			__m512i offset = _mm512_shldv_epi32(_mm512_srli_epi32(shape, 30), _mm512_rorv_epi32(c, shape),
							    _mm512_srli_epi32(shape, 8));
			const __mmask16 match = _mm512_testn_epi32_mask(e, _mm512_set1_epi32(ENTRY_NO_OFFSET));
			offset = _mm512_mask_add_epi32(_mm512_set1_epi32(DUMMY_OFFSET), match, offset, _mm512_set1_epi32(1));

			/* byte 0, 2, 3 = number of literals, byte 1 = length. For a long match, byte 0 = 3, 1 = length - 3 */
			const __mmask16 big = _mm512_cmpeq_epi32_mask(_mm512_and_si512(e, _mm512_set1_epi32(ENTRY_SPECIAL)),
								      _mm512_set1_epi32(ENTRY_SPECIAL));
			__m512i f = _mm512_multishift_epi64_epi8(fields, e);
			f = _mm512_and_si512(f, _mm512_mask_mov_epi32(_mm512_set1_epi32(0x03030003), match,
								      _mm512_set1_epi32(0x0303ff03)));
			f = _mm512_mask_and_epi32(f, big, f, _mm512_set1_epi32(0xffff));

			/* word 0 = bytes of output, word 1 = number of literals, both added up over the records */
			__m512i s = _mm512_maddubs_epi16(f, _mm512_set1_epi32(0x00010101));
			s = _mm512_add_epi32(s, _mm512_alignr_epi32(s, zero, 15));
			s = _mm512_add_epi32(s, _mm512_alignr_epi32(s, zero, 14));
			s = _mm512_add_epi32(s, _mm512_alignr_epi32(s, zero, 12));
			s = _mm512_add_epi32(s, _mm512_alignr_epi32(s, zero, 8));
			s = _mm512_add_epi32(s, sum);
			sum = _mm512_permutexvar_epi32(_mm512_set1_epi32(15), s);

			__m512i len = _mm512_and_si512(_mm512_srli_epi32(f, 8), _mm512_set1_epi32(0xff));
			len = _mm512_mask_add_epi32(len, big, len, _mm512_set1_epi32(3));
			__m512i to = _mm512_shuffle_epi8(_mm512_sub_epi16(s, len), dup);
			__m512i copy = _mm512_sub_epi16(to, _mm512_slli_epi32(offset, 16));
			__mmask16 overlap = _mm512_cmpgt_epu32_mask(len, offset);
			__mmask16 over64 = _mm512_mask_cmpgt_epu32_mask(big, len, _mm512_set1_epi32(64)) |
					   _mm512_mask_test_epi32_mask(big, e, _mm512_set1_epi32(ENTRY_NO_OFFSET | ENTRY_LONG));
			__mmask16 k_far = 0;
			if (unlikely(lowest)) {
				k_far = _mm512_cmplt_epu32_mask(copy, _mm512_set1_epi32((int)lowest));
				copy = _mm512_mask_mov_epi32(copy, k_far, to);
			}

			u32 keep = (u32)(match | big) | 0x8080;
			int left = n - i - 16 * j;
			if (unlikely(left < 16))
				keep = left > 0 ? (keep & ((1u << left) - 1)) | 1u << (left - 1) : 0;
			_mm512_storeu_si512(ch->run + 1 + num, _mm512_maskz_compress_epi32((__mmask16)keep, s));
			_mm512_storeu_si512(ch->copy + num, _mm512_maskz_compress_epi32((__mmask16)keep, copy));
			special |= (u64)_pext_u32((u32)(big | overlap | k_far), keep) << num;
			special64 |= (u64)_pext_u32((u32)(over64 | overlap | k_far), keep) << num;
			far |= (u64)_pext_u32((u32)k_far, keep) << num;
			kept |= (u64)keep << (i + 16 * j);
			num += __builtin_popcount(keep);

			counts[j] = f;
			pairs[j] = _mm512_srli_epi32(e, 10);
		}
		/* Collect the literals: of the two bytes per record, take as many as there are. */
		__m512i two = _mm512_permutex2var_epi16(pairs[0], even, pairs[1]);
		__mmask64 real = _mm512_cmpge_epu8_mask(_mm512_permutex2var_epi16(counts[0], odd, counts[1]),
							_mm512_set1_epi16(0x0201));
		_mm512_storeu_si512(ch->literals + 2 * i, _mm512_maskz_compress_epi8(real, two));
		if (i + 32 < n) {
			/* the next record's literals are in the next 64 bytes */
			sum = _mm512_mask_mov_epi16(sum, 0xAAAAAAAA, _mm512_set1_epi16((short)(2 * i + 64)));
			ch->run[num] = (u32)_mm512_cvtsi512_si32(sum);
		}
	}
	ch->kept = kept;
	ch->special = special;
	ch->special64 = special64;
	ch->far = far;
	finish_chunk(ch, num);
}

#include "inflate_replay_chunks.h"


/*
 * What to do for the records of a group. 'offset', 'literals' (their number) and 'size' (all bytes) are
 * right for all records but those with ENTRY_LONG or the end of the block.
 */
#define GROUP		8
struct group {
	u32 offset[GROUP] ALIGNED(32), num[GROUP] ALIGNED(32), size[GROUP] ALIGNED(32), literals[GROUP] ALIGNED(32);
	u32 over32;	/* bit i: record i needs more than 32 bytes copied, or special treatment */
	u32 odd;	/* bit i: it needs more than 64 bytes, or special treatment */
};

/* 'done' is the output so far, but not more than WINDOW_SIZE. g->odd is only needed if 'wide' or g->over32. */
INLINE TARGET_AVX2 void prepare_avx2(struct group *g, const struct tables *t, const u32 *rec, size_t rest, u32 done,
				     bool wide)
{
#define SET(v) _mm256_set1_epi32((int)(v))
#define MASK(v) (u32)_mm256_movemask_ps(_mm256_castsi256_ps(v))
	const __m256i second = _mm256_setr_epi8(1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1,
						1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1);
	const __m256i e = _mm256_loadu_si256((const void *)rec), c = _mm256_loadu_si256((const void *)(rec + rest));
	const __m256i none = _mm256_srai_epi32(_mm256_slli_epi32(e, 23), 31);	/* no offset */

	__m256i x = _mm256_or_si256(_mm256_and_si256(e, SET(ENTRY_NO_OFFSET)), _mm256_and_si256(c, SET(0xff)));
	x = _mm256_i32gather_epi32((const int *)t->offset_x, x, 4);
	__m256i offset = _mm256_srlv_epi32(_mm256_sllv_epi32(c, _mm256_and_si256(x, SET(0xff))), _mm256_shuffle_epi8(x, second));
	offset = _mm256_add_epi32(offset, _mm256_srli_epi32(x, 16));

	/* Number of literals and length. For a long match, that is 3 and length - 3, */
	__m256i num = _mm256_and_si256(_mm256_srli_epi32(e, 6), SET(3));
	__m256i len = _mm256_andnot_si256(none, _mm256_and_si256(_mm256_srli_epi32(e, 18), SET(0xff)));
	__m256i big = _mm256_cmpeq_epi32(num, SET(3));
	_mm256_store_si256((void *)g->size, _mm256_add_epi32(num, len));
	/* which then become 0 and the length. */
	_mm256_store_si256((void *)g->num, _mm256_andnot_si256(big, num));
	len = _mm256_add_epi32(len, _mm256_and_si256(big, num));
	_mm256_store_si256((void *)g->offset, offset);
	_mm256_store_si256((void *)g->literals, _mm256_srli_epi32(e, 10));

	__m256i odd = _mm256_cmpgt_epi32(len, offset);
	if (done < WINDOW_SIZE)
		odd = _mm256_or_si256(odd, _mm256_cmpgt_epi32(offset, SET(done)));
	g->over32 = MASK(_mm256_or_si256(odd, big));
	if (unlikely(g->over32 || wide)) {
		__m256i flags = _mm256_and_si256(_mm256_and_si256(big, e), SET(ENTRY_NO_OFFSET | ENTRY_LONG));
		odd = _mm256_or_si256(odd, _mm256_cmpgt_epi32(_mm256_or_si256(len, flags), SET(64)));
		g->odd = MASK(odd);
		/* An offset can be invalid. What the odd ones copy at first doesn't matter, but it has to be readable. */
		_mm256_store_si256((void *)g->offset, _mm256_blendv_epi8(offset, SET(DUMMY_OFFSET), odd));
	}
#undef SET
#undef MASK
}

#define REPLAY_TARGET	TARGET_AVX2
#define REPLAY_PREPARE	prepare_avx2
#define RECORD_BIT(m, i) ((m) >> (i) & 1)
#define GET(v, i)	(v)[i]
#define PUT_LITERALS(out, v, i) store16(out, (u16)(v)[i])
#define REPLAY_NAME	replay_avx2
#define REPLAY_WIDE	false
#include "inflate_replay_groups.h"
/* For blocks with many longer matches */
#define REPLAY_NAME	replay_avx2_wide
#define REPLAY_WIDE	true
#include "inflate_replay_groups.h"

#else /* NEON */

#define GROUP		8
struct group {
	uint16x8_t offset, num, size, literals;
	u64 over32, odd;	/* as above, but 8 bits per record */
};

INLINE void prepare_neon(struct group *g, const struct tables *t, const u32 *rec, size_t rest, u32 done, bool wide)
{
	const uint32x4_t e0 = vld1q_u32(rec), e1 = vld1q_u32(rec + 4);
	const uint32x4_t x0 = vld1q_u32(rec + 2 * rest), x1 = vld1q_u32(rec + 2 * rest + 4);
	uint32x4_t c0 = vld1q_u32(rec + rest), c1 = vld1q_u32(rec + rest + 4);
#define HALF1(a, b) vuzp1q_u16(vreinterpretq_u16_u32(a), vreinterpretq_u16_u32(b))
#define HALF2(a, b) vuzp2q_u16(vreinterpretq_u16_u32(a), vreinterpretq_u16_u32(b))
#define MASK(v) vget_lane_u64(vreinterpret_u64_u8(vmovn_u16(v)), 0)

	(void)t;
	/* The shifts only look at the lowest byte of the count. */
	c0 = vshlq_u32(c0, vreinterpretq_s32_u32(vsubq_u32(vdupq_n_u32(32), x0)));
	c1 = vshlq_u32(c1, vreinterpretq_s32_u32(vsubq_u32(vdupq_n_u32(32), x1)));
	c0 = vshlq_u32(c0, vreinterpretq_s32_u32(vshrq_n_u32(x0, 8)));
	c1 = vshlq_u32(c1, vreinterpretq_s32_u32(vshrq_n_u32(x1, 8)));
	const uint16x8_t offset = vaddq_u16(HALF1(c0, c1), HALF2(x0, x1));

	/* Number of literals and length. For a long match, that is 3 and length - 3, */
	const uint16x8_t lo = HALF1(e0, e1), hi = HALF2(e0, e1);
	const uint16x8_t none = vtstq_u16(lo, vdupq_n_u16(ENTRY_NO_OFFSET));
	const uint16x8_t num = vandq_u16(vshrq_n_u16(lo, 6), vdupq_n_u16(3));
	uint16x8_t len = vbicq_u16(vshrq_n_u16(vshlq_n_u16(hi, 6), 8), none);
	const uint16x8_t big = vceqq_u16(num, vdupq_n_u16(3));
	g->size = vaddq_u16(num, len);
	/* which then become 0 and the length. */
	g->num = vbicq_u16(num, big);
	len = vsraq_n_u16(len, big, 14);
	g->offset = offset;
	g->literals = vshrn_high_n_u32(vshrn_n_u32(e0, 10), e1, 10);

	uint16x8_t odd = vcgtq_u16(len, offset);
	if (done < WINDOW_SIZE)
		odd = vorrq_u16(odd, vcgtq_u16(offset, vdupq_n_u16((u16)done)));
	g->over32 = MASK(vorrq_u16(odd, big));
	if (unlikely(g->over32 || wide)) {
		odd = vorrq_u16(odd, vorrq_u16(vcgtq_u16(len, vdupq_n_u16(64)), vandq_u16(big, none)));
		g->odd = MASK(odd);
		/* An offset can be invalid. What the odd ones copy at first doesn't matter, but it has to be readable. */
		g->offset = vbslq_u16(odd, vdupq_n_u16(DUMMY_OFFSET), offset);
	}
#undef HALF1
#undef HALF2
#undef MASK
}

#define REPLAY_TARGET
#define REPLAY_PREPARE	prepare_neon
#define RECORD_BIT(m, i) ((m) >> 8 * (i) & 1)
/* Straight from the register: reading parts of a vector that was just written to memory is slow on Apple's cores. */
#define GET(v, i)	vgetq_lane_u16(v, i)
/* Next to the match's 32-byte store, one of 16 bytes costs less than one of 2 there. */
#define PUT_LITERALS(out, v, i) vst1q_u8(out, vextq_u8(vreinterpretq_u8_u16(v), vreinterpretq_u8_u16(v), 2 * (i)))
/* There is no wide version: 64 bytes for every record take longer there than a mispredicted branch now and then. */
#define REPLAY_NAME	replay_neon
#define REPLAY_WIDE	false
#include "inflate_replay_groups.h"

#endif
