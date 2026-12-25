#include "checksum.h"
#include "cpu.h"
#include "inflate_tables.h"

#if ARCH_X86
#  include <immintrin.h>
#elif ARCH_ARM64
#  include <arm_neon.h>
#endif

/* The last bytes of the input are decoded from a copy with zeros behind it, so that
 * nothing ever has to be read byte by byte. */
#define TAIL_MAX	(DYNAMIC_HEADER_MAX + 64)
#define TAIL_PAD	64
#ifndef NO_LANES
#  define NO_LANES 0
#endif

/* Where the decoder is in the input */
struct input {
	const u8 *in;
	u64 pos;		/* next bit */
	u64 end;		/* bits in the input */
	u64 readable;		/* 8 bytes can be loaded from every bit before this one */
	size_t skipped;		/* bytes of the original input before 'in' */
	bool is_tail;
	bool usual;		/* blocks so far had about the size that zlib's have */
	u8 lane_pause;		/* so many more blocks are decoded without lanes, */
	u8 next_pause;		/* and this many the next time */
};

enum { FAST_LIMIT, FAST_EOB, FAST_RARE };
#define FAST_IN_MARGIN	32
#define FAST_OUT_MARGIN	(MAX_MATCH + 8 + 128)

/* Copies a match and may write up to 64 bytes too many. */
INLINE u8 *copy_match(u8 *out, u32 offset, u32 len)
{
	u8 *end = out + len;
	const u8 *src = out - offset;

	if (likely(offset >= 16)) {
		do {
			memcpy(out, src, 16);
			memcpy(out + 16, src + 16, offset >= 32 ? 16 : 0);
			if (offset < 32)
				memcpy(out + 16, src + 16, 16);
			out += 32;
			src += 32;
		} while (out < end);
	} else if (offset >= 8) {
		do {
			memcpy(out, src, 8);
			memcpy(out + 8, src + 8, 8);
			out += 16;
			src += 16;
		} while (out < end);
	} else {
		/* Write the first 8 bytes one by one. From then on, the data repeats
		 * at a distance of the largest multiple of the offset up to 8. */
		static const u8 step[8] = { 0, 8, 8, 6, 8, 5, 6, 7 };
		for (int i = 0; i < 8; i++)
			out[i] = src[i];
		u32 s = step[offset];
		u64 v = load64(out);
		for (out += s; out < end; out += s)
			store64(out, v);
	}
	return end;
}

#if !ARCH_ARM64
#define FAST_NAME	fast_generic
#define FAST_TARGET
#define FAST_COPY	copy_match
#include "inflate_fast.h"
#endif

/* What decoding symbols can lead to, besides the errors in zmash_status */
enum { SYMBOL_OK = ZMASH_OK, SYMBOL_EOB = 100 };

/* Decodes one litlen entry, so one or two symbols, with all checks. s->pos has to be readable. */
static NOINLINE int decode_one(const struct tables *t, struct input *s, const u8 *out_begin, u8 **outp, u8 *out_end)
{
	u8 *out = *outp;
	u64 b = load64(s->in + (s->pos >> 3)) >> (s->pos & 7);
	u32 e = t->litlen[b & ((1u << t->litlen_bits) - 1)];

	if (unlikely(e & ENTRY_LONG)) {
		u32 r = zmash_decode_long(&t->lc, (u32)b);
		if (!r || r >> 4 > 285)
			return s->pos + MAX_CODELEN > s->end ? ZMASH_TRUNCATED : ZMASH_BAD_DATA;
		e = zmash_litlen_entry(r >> 4, r & 15, (u32)b, 32);
	}
	u32 literals = e >> 6 & 3;
	u64 pos = s->pos + (e >> 26);
	if (e & ENTRY_NO_OFFSET) {
		if (pos > s->end)
			return ZMASH_TRUNCATED;
		if (literals == 3) {
			s->pos = pos;
			return SYMBOL_EOB;
		}
		if ((size_t)(out_end - out) < literals)
			return ZMASH_NO_SPACE;
		*out++ = (u8)(e >> 10);
		if (literals == 2)
			*out++ = (u8)(e >> 18);
		goto done;
	}

	u32 len = e >> 18 & 0xff;
	if (literals == 3) {
		u32 x = e >> 10 & 0xff;
		len += MIN_MATCH + ((u32)(b >> ((e & 63) - x)) & ((1u << x) - 1));
		literals = 0;
	}
	b >>= e & 63;	/* 57 - 20 bits are left for up to 15 + 13 */
	u64 o = t->offset_info[(u8)b];
	if (unlikely(!o)) {
		u32 r = zmash_decode_long(&t->oc, (u32)b);
		if (!r || r >> 4 >= 30)
			return pos + MAX_CODELEN > s->end ? ZMASH_TRUNCATED : ZMASH_BAD_DATA;
		o = zmash_offset_info(r >> 4, r & 15);
	}
	pos += o & 63;
	if (pos > s->end)
		return ZMASH_TRUNCATED;
	u32 offset = ((u32)o >> 16) + ((u32)(b >> (o >> 8 & 63)) & (u32)(o >> 48));
	if (offset > (size_t)(out - out_begin) + literals)
		return ZMASH_BAD_DATA;
	if ((size_t)(out_end - out) < literals + len)
		return ZMASH_NO_SPACE;
	if (literals)
		*out++ = (u8)(e >> 10);
	if ((size_t)(out_end - out) >= len + 64) {
		out = copy_match(out, offset, len);
	} else {
		for (const u8 *src = out - offset; len; len--)
			*out++ = *src++;
	}
done:
	s->pos = pos;
	*outp = out;
	return SYMBOL_OK;
}

#if ARCH_X86 || ARCH_ARM64
#  define HAVE_LANES 1
#  include "inflate_scan.h"
#  include "inflate_replay.h"
#  include "inflate_lanes.h"

/* Copies a match and may write up to 32 bytes too many, or REPLAY_MARGIN for long ones. */
INLINE TARGET_VEC32 u8 *copy_match32(u8 *out, u32 offset, u32 len)
{
	if (likely(len <= MIN(offset, 32))) {
		STORE32(out, LOAD32(out - offset));
		return out + len;
	}
	return copy_long(out, offset, len);
}
#  if ARCH_X86
#    define FAST_NAME	fast_avx2
#  else
#    define FAST_NAME	fast_neon
#  endif
#  define FAST_TARGET	TARGET_VEC32
#  define FAST_COPY	copy_match32
#  include "inflate_fast.h"
#else
struct next_header { u64 pos; };
#endif

INLINE u8 *fast_loop(const struct tables *t, const u8 *in, u64 *pos, const u8 *in_limit, const u8 *out_begin, u8 *out,
		     const u8 *out_limit, int *why)
{
#if ARCH_X86
	return (cpu() & CPU_AVX2 ? fast_avx2 : fast_generic)(t, in, pos, in_limit, out_begin, out, out_limit, why);
#elif ARCH_ARM64
	return fast_neon(t, in, pos, in_limit, out_begin, out, out_limit, why);
#else
	return fast_generic(t, in, pos, in_limit, out_begin, out, out_limit, why);
#endif
}

struct zmash_decompressor {
	struct tables t;
	u8 tail[TAIL_MAX + TAIL_PAD];
	struct next_header next;
	u32 pre[1 << MAX_PRE_CODELEN];
	struct lanes *lanes;	/* NULL until needed */
};

static bool to_tail(struct zmash_decompressor *d, struct input *s)
{
	size_t at = (size_t)(s->pos >> 3), left = (size_t)(s->end >> 3) - at;

	if (s->is_tail || left > TAIL_MAX)
		return false;
	memcpy(d->tail, s->in + at, left);
	memset(d->tail + left, 0, TAIL_PAD);
	s->in = d->tail;
	s->pos &= 7;
	s->end = (u64)left * 8;
	s->readable = (u64)(left + TAIL_PAD - 7) * 8;
	s->skipped += at;
	s->is_tail = true;
	return true;
}

/* Decodes the symbols of a block up to its end. */
static zmash_status decode_symbols(struct zmash_decompressor *d, struct input *s, bool final, const u8 *out_begin,
				   u8 **outp, u8 *out_end)
{
	const struct tables *t = &d->t;
	int r;

#if HAVE_LANES
	if (s->lane_pause)
		s->lane_pause--;
	else if (!NO_LANES && lanes_usable() && t->lanes_fit && MIN(s->end, s->readable) - MIN(s->pos, s->end) > LANES_MIN_INPUT &&
	    out_end - *outp > LANES_MIN_OUTPUT) {
		if (!d->lanes && posix_memalign((void **)&d->lanes, 64, sizeof(*d->lanes)))
			d->lanes = NULL;
		if (d->lanes) {
			r = decode_lanes(d->lanes, t, s, final, &d->next, d->pre, out_begin, outp, out_end);
			if (r != SYMBOL_OK)
				return r == SYMBOL_EOB ? ZMASH_OK : (zmash_status)r;
		}
	}
#endif
	do {
		/* The fast loop, if there is enough room */
		s64 in_left = (s64)(MIN(s->end, s->readable) >> 3) - (s64)(s->pos >> 3);
		if (in_left > FAST_IN_MARGIN && out_end - *outp > FAST_OUT_MARGIN) {
			int why;
			PROF_ADD(single_out, -(*outp - out_begin));
			PROF(single, *outp = fast_loop(t, s->in, &s->pos, s->in + (s->pos >> 3) + in_left - FAST_IN_MARGIN,
						       out_begin, *outp, out_end - FAST_OUT_MARGIN, &why));
			PROF_ADD(single_out, *outp - out_begin);
			if (why == FAST_EOB)
				return ZMASH_OK;
		}
		if (s->pos >= s->readable && !to_tail(d, s))
			return ZMASH_TRUNCATED;
		r = decode_one(t, s, out_begin, outp, out_end);
	} while (r == SYMBOL_OK);
	return r == SYMBOL_EOB ? ZMASH_OK : (zmash_status)r;
}

static zmash_status decode_stored(struct zmash_decompressor *d, struct input *s, u8 **outp, u8 *out_end)
{
	size_t at = (size_t)((s->pos + 7) >> 3), left = (size_t)(s->end >> 3) - MIN(at, (size_t)(s->end >> 3));

	(void)d;
	if (left < 4)
		return ZMASH_TRUNCATED;
	u32 len = load16(s->in + at), nlen = load16(s->in + at + 2);
	if (len != (~nlen & 0xffff))
		return ZMASH_BAD_DATA;
	if (len > left - 4)
		return ZMASH_TRUNCATED;
	if (len > (size_t)(out_end - *outp))
		return ZMASH_NO_SPACE;
	if (len)
		memcpy(*outp, s->in + at + 4, len);
	*outp += len;
	s->pos = (u64)(at + 4 + len) * 8;
	return ZMASH_OK;
}

static zmash_status inflate(struct zmash_decompressor *d, const u8 *in, size_t in_size, u8 *out, size_t out_size,
			    size_t *in_used, size_t *out_used)
{
	struct input s = { .in = in, .end = (u64)in_size * 8, .usual = true };
	u8 *next = out, *const out_end = out + out_size;
	bool final;

	s.readable = in_size >= 8 ? (u64)(in_size - 7) * 8 : 0;
	d->next.pos = ~(u64)0;
	do {
		/* A block header has to be readable without checks. */
		if ((s.end >> 3) - (s.pos >> 3) < DYNAMIC_HEADER_MAX + 8)
			to_tail(d, &s);
		if (s.pos + 3 > s.end)
			return ZMASH_TRUNCATED;

		u32 b = (u32)(load64(s.in + (s.pos >> 3)) >> (s.pos & 7));
		zmash_status r;
		final = b & 1;
		s.pos += 3;
		if ((b >> 1 & 3) == BLOCK_STORED) {
			r = decode_stored(d, &s, &next, out_end);
		} else {
			unsigned num_litlen = NUM_LITLEN, num_offset = NUM_OFFSET;
			if ((b >> 1 & 3) == BLOCK_DYNAMIC) {
#if HAVE_LANES
				if (s.skipped * 8 + s.pos - 3 == d->next.pos) {
					num_litlen = d->next.num_litlen;
					num_offset = d->next.num_offset;
					memcpy(d->t.lens, d->next.lens, num_litlen + num_offset);
					s.pos = d->next.end - s.skipped * 8;
				} else
#endif
				if (!zmash_read_lengths(d->t.lens, d->pre, s.in, &s.pos, &num_litlen, &num_offset))
					return s.pos > s.end ? ZMASH_TRUNCATED : ZMASH_BAD_DATA;
				if (s.pos > s.end)
					return ZMASH_TRUNCATED;
			} else if ((b >> 1 & 3) == BLOCK_STATIC) {
				zmash_static_lengths(&d->t);
			} else {
				return ZMASH_BAD_DATA;
			}
			bool ok;
			PROF(tables, ok = zmash_build_tables(&d->t, num_litlen, num_offset, LITLEN_BITS_MAX));
			PROF_ADD(blocks, 1);
			if (!ok)
				return ZMASH_BAD_DATA;
			r = decode_symbols(d, &s, final, out, &next, out_end);
		}
		if (r != ZMASH_OK)
			return r;
	} while (!final);

	*in_used = s.skipped + (size_t)((s.pos + 7) >> 3);
	*out_used = (size_t)(next - out);
	return ZMASH_OK;
}

/* Checks a zlib or gzip header. Returns its size, or 0 with *status set. */
static size_t read_header(zmash_format format, const u8 *in, size_t size, zmash_status *status)
{
	size_t p;

	*status = ZMASH_TRUNCATED;
	if (format == ZMASH_ZLIB) {
		if (size < 2)
			return 0;
		*status = ZMASH_BAD_DATA;
		if ((in[0] << 8 | in[1]) % 31 || (in[0] & 15) != 8 || in[0] >> 4 > 7 || (in[1] & 0x20))
			return 0;	/* bit 5 = needs a preset dictionary */
		return 2;
	}

	if (size < 10)
		return 0;
	*status = ZMASH_BAD_DATA;
	if (in[0] != 0x1f || in[1] != 0x8b || in[2] != 8 || (in[3] & 0xe0))
		return 0;
	*status = ZMASH_TRUNCATED;
	p = 10;
	if (in[3] & 4) {	/* extra field */
		if (size - p < 2)
			return 0;
		size_t n = load16(in + p);
		p += 2;
		if (size - p < n)
			return 0;
		p += n;
	}
	for (int i = 3; i <= 4; i++) {	/* name and comment */
		if (!(in[3] >> i & 1))
			continue;
		const u8 *zero = memchr(in + p, 0, size - p);
		if (!zero)
			return 0;
		p = (size_t)(zero - in) + 1;
	}
	if (in[3] & 2) {	/* CRC-16 of the header */
		if (size - p < 2)
			return 0;
		if (load16(in + p) != (zmash_crc32(0, in, p) & 0xffff)) {
			*status = ZMASH_BAD_DATA;
			return 0;
		}
		p += 2;
	}
	return p;
}

zmash_status zmash_decompress(zmash_decompressor *d, zmash_format format, const void *in, size_t in_size,
			      void *out, size_t out_size, size_t *in_used, size_t *out_used)
{
	static u8 dummy[1];
	const u8 *src = in;
	size_t header = 0, n = 0, m = 0;
	zmash_status r;

	if (!out)	/* only allowed with out_size 0 */
		out = dummy;
	if (format != ZMASH_RAW) {
		header = read_header(format, src, in_size, &r);
		if (!header)
			return r;
	}
	r = inflate(d, src + header, in_size - header, out, out_size, &n, &m);
	if (r != ZMASH_OK)
		return r;
	n += header;
	if (format != ZMASH_RAW) {
		size_t trailer = format == ZMASH_ZLIB ? 4 : 8;
		u32 sum = checksum(format, CHECKSUM_INIT(format), out, m);
		if (in_size - n < trailer)
			return ZMASH_TRUNCATED;
		if (format == ZMASH_ZLIB ? load32be(src + n) != sum :
		    load32(src + n) != sum || load32(src + n + 4) != (u32)m)
			return ZMASH_BAD_DATA;
		n += trailer;
	}
	if (in_used)
		*in_used = n;
	if (out_used)
		*out_used = m;
	return ZMASH_OK;
}

zmash_decompressor *zmash_decompressor_new(void)
{
	zmash_decompressor *d = NULL;

	if (posix_memalign((void **)&d, 64, sizeof(*d)))
		return NULL;
	d->lanes = NULL;
	return d;
}

void zmash_decompressor_free(zmash_decompressor *d)
{
	if (d)
		free(d->lanes);
	free(d);
}
