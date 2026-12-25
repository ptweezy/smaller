/*
 * Turns the records that the lanes leave (see inflate_lanes.h) into output.
 *
 * replay_scalar() goes through them one by one. The SIMD versions take 64 at a time and
 * work out all output positions first, so that the loop that copies has nothing left to
 * wait for or to decide: for every record it stores two literal bytes and copies one
 * vector, needed or not. Records for which that isn't enough, such as long matches, are
 * marked in a bit mask, and the loop only stops for those.
 */

enum { REPLAY_DONE, REPLAY_EOB, REPLAY_INVALID, REPLAY_SLOW, REPLAY_FULL };

#define CHUNK		64	/* records at a time */
#define REPLAY_MARGIN	128	/* writable bytes needed behind the output */
#define DUMMY_OFFSET	1024	/* where an entry without an offset copies from */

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
#  define TARGET_AVX2 __attribute__((target("avx2,bmi,bmi2,lzcnt")))
#  define TARGET_AVX512 __attribute__((target("avx2,bmi,bmi2,lzcnt,avx512f,avx512bw,avx512dq,avx512vl,avx512vbmi,avx512vbmi2,avx512vnni")))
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

/* Copies a match of any kind. May write up to REPLAY_MARGIN bytes too many. */
INLINE TARGET_VEC32 u8 *copy_long(u8 *out, u32 offset, u32 len)
{
	u8 *end = out + len;
	const u8 *src = out - offset;

	if (likely(offset >= 32)) {
		/* The first 128 bytes without a decision that could be mispredicted */
		for (int i = 0; i < 128; i += 32)
			STORE32(out + i, LOAD32(src + i));
		while (unlikely(len > 128)) {
			out += 32;
			len -= 32;
			STORE32(out + 96, LOAD32(out + 96 - offset));
		}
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

/* The offset that a record's rest stands for, minus 1 */
INLINE u32 record_offset(const struct tables *t, u32 rest)
{
	u32 info = t->offset_shape[t->offset_sym[(u8)rest]];
	u32 bits = info & 31, x = info >> 8 & 31;

	return (info >> 30) << x | (rest >> (bits - x) & ((1u << x) - 1));
}

/*
 * Output for records *recp to end, or as far as *why says. The record at *recp is then the one that
 * needs another treatment. 'rest' is how much further the second half of a record is.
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
	if (!(e & ENTRY_LONG) && (e >> 10 & 0xff)) {
		*why = REPLAY_SLOW;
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
			offset = (c >> 16) + 1;
		} else {
			offset = record_offset(t, c) + 1;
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

#if ARCH_X86
/* Output positions of a chunk's records, from 'base' on */
struct chunk {
	/* 16 more, because the copy loop may go a few records too far */
	u32 at[CHUNK + 16] ALIGNED(64);	/* where the record's output begins */
	u32 to[CHUNK + 16];		/* where its match goes */
	u32 from[CHUNK + 16];		/* where it comes from, plus 1 */
	u32 literals[CHUNK + 16];
	u64 special;			/* records that need more than two literals and 32 bytes */
	u64 special64;			/* records that need more than two literals and 64 bytes */
	u64 far;			/* offsets that reach behind the start of the output */
};

#define CHUNK_BIAS (WINDOW_SIZE + 1)	/* chunk positions start here, so that all matches begin above 0 */

INLINE TARGET_AVX512 void prepare_avx512(struct chunk *ch, const struct tables *t, const u32 *rec, size_t rest, long n,
					 u32 lowest)
{
	const __m512i sym0 = _mm512_load_si512(t->offset_sym), sym1 = _mm512_load_si512(t->offset_sym + 64);
	const __m512i sym2 = _mm512_load_si512(t->offset_sym + 128), sym3 = _mm512_load_si512(t->offset_sym + 192);
	const __m512i shape0 = _mm512_load_si512(t->offset_shape), shape1 = _mm512_load_si512(t->offset_shape + 16);
	/* byte 0 = bits 6 to 13 (literal count), byte 1 = bits 18 to 25 (length) of each entry */
	const __m512i fields = _mm512_set1_epi64(0x0000322600001206);
	const __m512i zero = _mm512_setzero_si512(), low = _mm512_set1_epi32((int)lowest);
	__m512i pos = _mm512_set1_epi32(CHUNK_BIAS);
	u64 special = 0, special64 = 0, far = 0;

	for (long i = 0; i < n; i += 16) {
		__m512i e = _mm512_loadu_si512(rec + i), c = _mm512_loadu_si512(rec + rest + i);

		/* offset - 1, from the symbol's two highest bits and the extra bits below them */
		__m512i sym = _mm512_mask_mov_epi8(_mm512_permutex2var_epi8(sym0, c, sym1), _mm512_movepi8_mask(c),
						   _mm512_permutex2var_epi8(sym2, c, sym3));
		__m512i shape = _mm512_permutex2var_epi32(shape0, sym, shape1);
		__m512i offset = _mm512_shldv_epi32(_mm512_srli_epi32(shape, 30), _mm512_rorv_epi32(c, shape),
						    _mm512_srli_epi32(shape, 8));
		__mmask16 none = _mm512_test_epi32_mask(e, _mm512_set1_epi32(ENTRY_NO_OFFSET));
		offset = _mm512_mask_mov_epi32(offset, none, _mm512_set1_epi32(DUMMY_OFFSET - 1));

		/* Literals and length. For a long match, that is 3 and length - 3. */
		__m512i f = _mm512_and_si512(_mm512_multishift_epi64_epi8(fields, e), _mm512_set1_epi32(0xff03));
		f = _mm512_mask_and_epi32(f, none, f, _mm512_set1_epi32(3));
		__m512i literals = _mm512_maskz_mov_epi8(0x1111111111111111, f);
		__m512i total = _mm512_add_epi32(literals, _mm512_srli_epi32(f, 8));

		__m512i sum = _mm512_add_epi32(total, _mm512_alignr_epi32(total, zero, 15));
		sum = _mm512_add_epi32(sum, _mm512_alignr_epi32(sum, zero, 14));
		sum = _mm512_add_epi32(sum, _mm512_alignr_epi32(sum, zero, 12));
		sum = _mm512_add_epi32(sum, _mm512_alignr_epi32(sum, zero, 8));
		sum = _mm512_add_epi32(sum, pos);
		pos = _mm512_permutexvar_epi32(_mm512_set1_epi32(15), sum);

		__mmask16 big = _mm512_cmpeq_epi32_mask(literals, _mm512_set1_epi32(3));
		__m512i at = _mm512_sub_epi32(sum, total);
		__m512i to = _mm512_mask_add_epi32(at, _mm512_knot(big), at, literals);
		__m512i from = _mm512_sub_epi32(to, offset);
		__mmask16 k_far = _mm512_cmplt_epu32_mask(from, low);
		__m512i len = _mm512_sub_epi32(sum, to);
		__mmask16 overlap = _mm512_cmpgt_epi32_mask(_mm512_sub_epi32(len, _mm512_set1_epi32(1)), offset);
		/* a match of up to 64 bytes, and nothing missing */
		__mmask16 is64 = _mm512_mask_cmple_epu32_mask(big, total, _mm512_set1_epi32(64));
		is64 = _mm512_mask_testn_epi32_mask(is64, e, _mm512_set1_epi32(0xff << 10 | ENTRY_NO_OFFSET | ENTRY_LONG));
		__mmask16 odd = overlap | k_far;

		_mm512_store_si512(ch->at + i, at);
		_mm512_store_si512(ch->to + i, to);
		_mm512_store_si512(ch->from + i, _mm512_max_epu32(from, low));
		_mm512_store_si512(ch->literals + i, _mm512_srli_epi32(e, 10));
		special |= (u64)(u16)(big | odd) << i;
		special64 |= (u64)(u16)((big & ~is64) | odd) << i;
		far |= (u64)(u16)k_far << i;
	}
	n = (n + 15) & ~15;
	_mm512_store_si512(ch->at + n, pos);
	_mm512_store_si512(ch->to + n, pos);
	_mm512_store_si512(ch->from + n, _mm512_sub_epi32(pos, _mm512_set1_epi32(DUMMY_OFFSET - 1)));
	ch->special = special;
	ch->special64 = special64;
	ch->far = far;
}

#define REPLAY_NAME	replay_avx512
#define REPLAY_TARGET	TARGET_AVX512
#define REPLAY_PREPARE	prepare_avx512
#define COPY64(d, s)	_mm512_storeu_si512(d, _mm512_loadu_si512(s))
#include "inflate_replay_chunks.h"

#endif
