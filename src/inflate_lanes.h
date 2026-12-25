/*
 * Decoding one block in several places at once.
 *
 * A decoder has to finish one symbol to know where the next one starts, so it mostly
 * waits for its own table lookups. But a decoder that starts at a wrong bit position
 * soon falls into step with the right one, after 10 to 15 symbols on average. So here,
 * LANES decoders start at evenly spaced positions of the block and run side by side.
 *
 * A lane doesn't write any output, as it knows neither where that would go nor whether
 * its first symbols are right. It only leaves a record per step (see below). Then,
 * going from lane to lane, meet() finds the step at which a lane reached a position
 * that the next lane also came by; from there on, the next lane's records are right.
 * The records of the parts that belong together are turned into output by replay().
 *
 * One step is a litlen entry (up to two literals, a length, or both) and the offset
 * entry after it. There is no branch: without a length, the offset is a dummy that
 * uses no bits. Only codes longer than the tables' index make the lanes stop, and
 * fix_lane() finishes that step. (See inflate_tables.h for the entries.)
 *
 * A record has two parts of 32 bits:
 *	entry:	the litlen entry
 *	rest:	the input from the offset code on
 * or, for an offset code that is longer than the index:
 *	entry:	ENTRY_SPECIAL | ENTRY_LONG, literal, length - 3, the bits of the whole step
 *	rest:	bit 8 = 1 if there is a literal, bit 7-0 = 0, bit 31-16 = offset - 1
 * or RECORD_INVALID.
 */
#include <stddef.h>

#if ARCH_X86
#  define LANES 8
#  define LANES_TARGET __attribute__((target("avx2,bmi,bmi2,lzcnt")))
#else
#  define LANES 10
#  define LANES_TARGET
#endif
#define BATCH		64		/* the positions are noted every so many steps */
#define LANE_STEPS	2048		/* the most steps per lane before the output is written */
#define LANE_STRIDE	(LANE_STEPS + 72)	/* records per lane; not a multiple of 4 KB */
#define REST		(LANES * LANE_STRIDE)	/* a record's rest is this much further than its entry */
#define STEP_BITS_MAX	48		/* 15 + 5 + 15 + 13 */
#define SYNC_BITS	220		/* how far a lane runs into the next one's part */
#define MEET_BITS	1536		/* where meet() gives up */
#define RECORD_INVALID	ENTRY_INVALID	/* with rest = 4, so that it counts as one bit */

struct lanes {
	u32 pos[LANES];			/* next bit of each lane, from 'in' on */
	const u8 *in;
	const struct tables *t;
	u32 noted[LANE_STEPS / BATCH + 1][LANES];
	u32 records[2 * REST + 16] ALIGNED(64);	/* step i of lane k is at k * LANE_STRIDE + i */
};

#if ARCH_X86
/* Runs all lanes from step i to 'end', or until one of them finds a code that is too long. */
static NOINLINE LANES_TARGET long run_lanes(struct lanes *s, long i, long end)
{
	u32 *rec = s->records + i;
	const u32 *rec_end = s->records + end;
	const void *args[5] = { s->in, s->t, rec, rec_end, s->pos };

	_Static_assert(offsetof(struct tables, litlen) == 0, "the assembly expects this");
/*
 * rdi = in, rsi = tables, rdx = record, ebp = all offset_bits seen; rax, rbx, rcx are temporary.
 * In assembly, because compilers run out of registers here and slow the loop down by up to a half.
 */
#define STEP(P, K)								\
	"mov %%" P "d, %%eax\n"							\
	"mov %%" P "d, %%ecx\n"							\
	"shr $3, %%eax\n"							\
	"and $7, %%ecx\n"							\
	"shrx %%rcx, (%%rdi,%%rax), %%rax\n"	/* the next 57 bits */		\
	"mov %%eax, %%ecx\n"							\
	"and $%c[mask], %%ecx\n"						\
	"mov (%%rsi,%%rcx,4), %%ebx\n"		/* litlen entry */		\
	"shrx %%rbx, %%rax, %%rax\n"						\
	"mov %%ebx, " K "*%c[stride](%%rdx)\n"					\
	"mov %%eax, " K "*%c[stride]+%c[rest](%%rdx)\n"				\
	"mov %%ebx, %%ecx\n"							\
	"and $0x300, %%ecx\n"							\
	"mov %%al, %%cl\n"							\
	"shr $26, %%ebx\n"							\
	"add %%ebx, %%" P "d\n"							\
	"movzbl %c[bits](%%rsi,%%rcx), %%ecx\n"	/* offset code and extra bits */ \
	"add %%ecx, %%" P "d\n"							\
	"or %%ecx, %%ebp\n"
	__asm__ volatile(
		"lea -128(%%rsp), %%rsp\n"	/* keep out of the red zone */
		"push %%rbp\n"
		"push 32(%[a])\n"
		"push 24(%[a])\n"
		"mov (%[a]), %%rdi\n"
		"mov 8(%[a]), %%rsi\n"
		"mov 16(%[a]), %%rdx\n"
		"mov 32(%[a]), %%rax\n"
		"mov (%%rax), %%r8d\n"
		"mov 4(%%rax), %%r9d\n"
		"mov 8(%%rax), %%r10d\n"
		"mov 12(%%rax), %%r11d\n"
		"mov 16(%%rax), %%r12d\n"
		"mov 20(%%rax), %%r13d\n"
		"mov 24(%%rax), %%r14d\n"
		"mov 28(%%rax), %%r15d\n"
		"xor %%ebp, %%ebp\n"
		".p2align 6\n"
		"1:\n"
		STEP("r8", "0") STEP("r9", "1") STEP("r10", "2") STEP("r11", "3")
		STEP("r12", "4") STEP("r13", "5") STEP("r14", "6") STEP("r15", "7")
		"add $4, %%rdx\n"
		"test %%bpl, %%bpl\n"
		"js 2f\n"
		"cmp (%%rsp), %%rdx\n"
		"jb 1b\n"
		"2:\n"
		"pop %%rax\n"
		"pop %%rax\n"
		"mov %%r8d, (%%rax)\n"
		"mov %%r9d, 4(%%rax)\n"
		"mov %%r10d, 8(%%rax)\n"
		"mov %%r11d, 12(%%rax)\n"
		"mov %%r12d, 16(%%rax)\n"
		"mov %%r13d, 20(%%rax)\n"
		"mov %%r14d, 24(%%rax)\n"
		"mov %%r15d, 28(%%rax)\n"
		"pop %%rbp\n"
		"lea 128(%%rsp), %%rsp\n"
		: "=&d"(rec)
		: [a] "a"(args), [mask] "i"((1 << LITLEN_BITS_MAX) - 1), [stride] "i"(LANE_STRIDE * 4),
		  [rest] "i"(REST * 4), [bits] "i"(offsetof(struct tables, offset_bits))
		: "rbx", "rcx", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13", "r14", "r15", "memory", "cc");
#undef STEP
	return rec - s->records;
}
#else
static NOINLINE long run_lanes(struct lanes *s, long i, long end)
{
	const u8 *in = s->in, *bits = s->t->offset_bits;
	const u32 *litlen = s->t->litlen;
	u32 *rec = s->records + i;
	const u32 *rec_end = s->records + end;
	u32 seen = 0;

#define EACH(X) X(0) X(1) X(2) X(3) X(4) X(5) X(6) X(7) X(8) X(9)
#define LOAD(k) u64 p##k = s->pos[k];
#define SAVE(k) s->pos[k] = (u32)p##k;
#define STEP(k) {								\
	u64 b = load64(in + (p##k >> 3)) >> (p##k & 7);				\
	u32 e = litlen[b & ((1 << LITLEN_BITS_MAX) - 1)];			\
	b >>= e & 63;								\
	rec[(k) * LANE_STRIDE] = e;						\
	rec[(k) * LANE_STRIDE + REST] = (u32)b;					\
	u32 n = bits[(e & 0x300) | (u8)b];					\
	p##k += e >> 26;							\
	p##k += n;								\
	seen |= n;								\
}
	EACH(LOAD)
	do {
		EACH(STEP)
		rec++;
	} while (likely(!(seen & OFFSET_BITS_LONG)) && rec < rec_end);
	EACH(SAVE)
	return rec - s->records;
#undef EACH
#undef LOAD
#undef SAVE
#undef STEP
}
#endif

/* The number of input bits that a step used */
INLINE u32 record_bits(const struct tables *t, const u32 *rec)
{
	return (rec[0] >> 26) + t->offset_bits[(rec[0] & 0x300) | (u8)rec[REST]];
}

/* Finishes a step with a code that is longer than the tables' index. 'pos' is where it began. */
static NOINLINE u32 fix_lane(const struct lanes *s, u32 pos, u32 *rec)
{
	const struct tables *t = s->t;
	u64 b = load64(s->in + (pos >> 3)) >> (pos & 7);
	u32 e = t->litlen[b & ((1 << LITLEN_BITS_MAX) - 1)];

	if (e & ENTRY_LONG) {
		u32 r = zmash_decode_long(&t->lc, (u32)b);
		if (!r || r >> 4 > 285)
			goto invalid;
		e = zmash_litlen_entry(r >> 4, r & 15, (u32)b, 32);
	}
	u64 c = b >> (e & 63);
	if (e & ENTRY_NO_OFFSET || !(t->offset_bits[(u8)c] & OFFSET_BITS_LONG)) {
		rec[0] = e;
		rec[REST] = e & ENTRY_NO_OFFSET ? 0 : (u32)c;
		return pos + record_bits(t, rec);
	}

	u32 r = zmash_decode_long(&t->oc, (u32)c);
	if (!r || r >> 4 >= 30)
		goto invalid;
	u64 o = zmash_offset_info(r >> 4, r & 15);
	u32 offset = ((u32)o >> 16) + ((u32)(c >> (o >> 8 & 63)) & (u32)(o >> 48));
	u32 literals = e >> 6 & 3, len = (e >> 18 & 0xff) - MIN_MATCH, bits = (e >> 26) + (o & 63);
	if (literals == 3) {
		u32 x = e >> 10 & 0xff;
		len += MIN_MATCH + ((u32)(b >> ((e & 63) - x)) & ((1u << x) - 1));
		literals = 0;
	}
	rec[0] = ENTRY_SPECIAL | ENTRY_LONG | (e & 0xff << 10) | len << 18 | ENTRY_TOTAL(bits);
	rec[REST] = literals << 8 | (offset - 1) << 16;
	return pos + bits;
invalid:
	rec[0] = RECORD_INVALID;
	rec[REST] = 4;
	return pos + 1;
}

/* The bit position at which step i of lane k began, from s->in on */
static u32 record_pos(const struct lanes *s, unsigned k, long i)
{
	const u32 *r = s->records + k * LANE_STRIDE;
	u32 pos = s->noted[i / BATCH][k];

	for (long j = i - i % BATCH; j < i; j++)
		pos += record_bits(s->t, r + j);
	return pos;
}

/*
 * Finds a position where both lane k, from its step 'from' on, and the next lane, which
 * began at 'start', started a step. Returns lane k's step (*next is the other one's),
 * or -1 if there is none before step 'end'.
 */
static long meet(const struct lanes *s, unsigned k, long from, long end, u32 start, long *next)
{
	const u32 *r = s->records + k * LANE_STRIDE, *r2 = r + LANE_STRIDE;
	u64 seen[MEET_BITS / 64] = { 0 };
	u8 step[MEET_BITS];
	long i;

	/* the first steps of the next lane */
	for (u32 p = 0, j = 0; j < BATCH && p < MEET_BITS; j++) {
		seen[p >> 6] |= (u64)1 << (p & 63);
		step[p] = (u8)j;
		p += record_bits(s->t, r2 + j);
	}
	/* the last noted position before them */
	for (i = (end - 1) / BATCH; i > from / BATCH && s->noted[i][k] > start; i--)
		;
	u32 pos;
	if (i * BATCH <= from) {
		i = from;
		pos = record_pos(s, k, from);
	} else {
		pos = s->noted[i][k];
		i *= BATCH;
	}
	for (; i < end; i++) {
		u32 p = pos - start;
		if (pos >= start) {
			if (p >= MEET_BITS)
				break;
			if (seen[p >> 6] >> (p & 63) & 1) {
				*next = step[p];
				return i;
			}
		}
		pos += record_bits(s->t, r + i);
	}
	return -1;
}

/* What the decoder expects of a block before it has seen its end: zlib's blocks have this many symbols */
#define DEFAULT_SYMBOLS 16383
#define LANES_MIN_BITS	(LANES * 100 * 12)
#define LANES_MIN_INPUT	(LANES_MIN_BITS + BATCH * STEP_BITS_MAX)	/* in bits */
#define LANES_MIN_OUTPUT 1024

INLINE bool lanes_usable(void)
{
#if ARCH_X86
	return cpu() & CPU_AVX2;
#else
	return true;
#endif
}

/*
 * Decodes the symbols of a block for as long as lanes are worth it. Returns SYMBOL_EOB at
 * the end of the block, SYMBOL_OK if the rest has to be decoded in another way, or an error.
 * 'expected' is the likely number of bits up to the end of the block.
 */
static int decode_lanes(struct lanes *s, const struct tables *t, struct input *in, u64 expected, const u8 *out_begin,
			u8 **outp, u8 *out_end)
{
	const u64 end_of_input = MIN(in->end, in->readable);
	const u64 block_start = in->pos;
	u8 *out = *outp;
	int result = SYMBOL_OK;
	u8 *(*replay)(REPLAY_ARGS) = replay_scalar;

#if ARCH_X86
	if (cpu() & CPU_AVX512)
		replay = replay_avx512;
#endif
	s->t = t;
	for (;;) {
		u64 done = in->pos - block_start;
		/* past the expected end, go on in steps of a quarter */
		u64 span = done < expected ? expected - done : expected / 4;
		u32 start[LANES + 1], stopped_pos[LANES];
		long stopped[LANES], i = 0;

		if (end_of_input < in->pos + LANES_MIN_INPUT || out_end - out < LANES_MIN_OUTPUT)
			break;
		span = MIN(MAX(span, LANES_MIN_BITS), end_of_input - in->pos - BATCH * STEP_BITS_MAX);
		/* at most as long as the records have room for, at a cautious guess */
		span = MIN(span, (u64)LANES * (LANE_STEPS - 2 * BATCH) * MAX(t->symbol_bits, 4096) >> 10);

		const u64 base = in->pos & ~(u64)7;
		const u32 limit = (u32)MIN(end_of_input - base - BATCH * STEP_BITS_MAX, 1u << 31);
		s->in = in->in + (base >> 3);
		for (unsigned k = 0; k < LANES; k++) {
			s->pos[k] = start[k] = (u32)(in->pos - base + span * k / LANES);
			stopped[k] = -1;
		}
		start[LANES] = (u32)(in->pos - base + span) - SYNC_BITS;

		bool all;
		do {
			for (unsigned k = 0; k < LANES; k++) {
				if (unlikely(s->pos[k] > limit) && stopped[k] < 0) {
					stopped[k] = i;
					stopped_pos[k] = s->pos[k];
				}
				if (unlikely(stopped[k] >= 0))	/* keep it busy at a place that is safe to read */
					s->pos[k] = start[0];
			}
			memcpy(s->noted[i / BATCH], s->pos, sizeof(s->pos));
			for (long n = i + BATCH; i < n;) {
				i = run_lanes(s, i, n);
				for (unsigned k = 0; k < LANES; k++) {
					u32 *r = &s->records[k * LANE_STRIDE + i - 1];
					u32 bits = record_bits(t, r);
					if (unlikely(bits & OFFSET_BITS_LONG))
						s->pos[k] = fix_lane(s, s->pos[k] - bits, r);
				}
			}
			all = true;
			for (unsigned k = 0; k < LANES; k++)
				all &= stopped[k] >= 0 || s->pos[k] >= start[k + 1] + SYNC_BITS;
		} while (!all && i < LANE_STEPS);

		/* Follow the right track from lane to lane. */
		long from = 0;
		u32 pos = start[0];
		for (unsigned k = 0; k < LANES; k++) {
			long end = stopped[k] >= 0 ? stopped[k] : i, next = -1, upto = end;
			const u32 *first = &s->records[k * LANE_STRIDE], *rec = first + from;
			if (k + 1 < LANES) {
				upto = meet(s, k, from, end, start[k + 1], &next);
				if (upto < 0)
					upto = end;
			}
			for (;;) {
				int why;
				out = replay(t, &rec, first + upto, REST, out_begin, out, out_end, &why);
				if (why == REPLAY_DONE)
					break;
				pos = record_pos(s, k, rec - first);
				in->pos = base + pos;
				if (why == REPLAY_EOB) {
					in->pos += record_bits(t, rec);
					result = SYMBOL_EOB;
				} else if (why == REPLAY_INVALID) {
					result = ZMASH_BAD_DATA;
				} else if (why == REPLAY_SLOW) {
					result = decode_one(t, in, out_begin, &out, out_end);
					rec++;
					if (result == SYMBOL_OK)
						continue;
				}
				goto out;
			}
			if (next < 0) {
				pos = end == stopped[k] ? stopped_pos[k] : s->pos[k];
				break;
			}
			from = next;
		}
		in->pos = base + pos;
	}
out:
	*outp = out;
	return result;
}
