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
 * one_step() finishes that step. (See inflate_tables.h for the entries.)
 *
 * A record has two or three parts of 32 bits:
 *	entry:	the litlen entry
 *	rest:	the input from the offset code on
 *	x:	(only on ARM, where it costs nothing) the entry from offset_x
 *
 * For an offset code that is longer than the index, 'entry' has the bits of the whole step. On
 * ARM, x then holds the offset. Otherwise, the record is
 *	entry:	ENTRY_SPECIAL | ENTRY_LONG, literal, bytes of output - 3, the bits of the whole step
 *	rest:	bit 8 = 1 if there is a literal, bit 7-0 = 0, bit 31-16 = offset - 1
 * And if there is no valid code, it is RECORD_INVALID.
 */
#include <stddef.h>

#if ARCH_X86
#  define LANES 8
#  define LANES_TARGET __attribute__((target("avx2,bmi,bmi2,lzcnt")))
#else
#  define LANES 10
#  define LANES_TARGET
#endif
#define BATCH		128		/* the most steps before looking at the lanes again */
#define BATCH_MIN	16
#define LANE_STEPS	2048		/* the most steps per lane before the output is written */
#define LANE_STRIDE	(LANE_STEPS + 72)	/* records per lane; not a multiple of 4 KB */
#define REST		(LANES * LANE_STRIDE)	/* a record's next part is this much further on */
#define STEP_BITS_MAX	48		/* 15 + 5 + 15 + 13 */
#define SYNC_BITS	220		/* how far a lane runs into the next one's part */
#define MEET_STEPS	64		/* where to give up if two lanes don't meet: steps of the second one */
#define MEET_BITS	1536		/* and bits */
#define EXTRA_REST	(MEET_STEPS + CHUNK + 16)
#define SPLIT_BITS	2000		/* the shortest rest of a part that is worth sharing */
#define MAX_SEGMENTS	64
#define NOTES		(LANE_STEPS / BATCH_MIN + 8)
#define RECORD_INVALID	ENTRY_INVALID	/* counts as one bit */

/* A part of the block that one lane decodes */
struct segment {
	u32 start;			/* bit position where the lane began */
	u32 goal;			/* where the next segment starts */
	u32 end;			/* position after its last step */
	int lane, first, last;		/* it took steps first to last - 1 of that lane */
	int next;			/* the segment behind it, or -1 */
};

struct lanes {
	u32 pos[LANES];			/* next bit of each lane, from 'in' on */
	const u8 *in;
	const struct tables *t;
	struct segment segments[MAX_SEGMENTS];
	int num_notes;			/* now and then, the positions of all lanes are noted */
	int note_step[NOTES];
	u32 noted[NOTES][LANES];
	u32 extra[RECORD_PARTS * EXTRA_REST];	/* records that close the gap between two segments */
	u32 records[RECORD_PARTS * REST + 16] ALIGNED(64);	/* step i of lane k is at k * LANE_STRIDE + i */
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
	const u8 *in = s->in;
	const u32 *litlen = s->t->litlen, *offsets = s->t->offset_x;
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
	u32 x = offsets[(e & 0x300) | (u8)b];					\
	rec[(k) * LANE_STRIDE + 2 * REST] = x;					\
	p##k += e >> 26;							\
	p##k += (u8)x;								\
	seen |= x;								\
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

/* The number of input bits that a step used after the litlen entry's, or OFFSET_BITS_LONG if it isn't finished */
INLINE u32 record_offset_bits(const struct tables *t, const u32 *rec, size_t rest)
{
#if RECORD_PARTS == 3
	(void)t;
	return (u8)rec[2 * rest];
#else
	return t->offset_bits[(rec[0] & 0x300) | (u8)rec[rest]];
#endif
}

/* The number of input bits that a finished step used */
INLINE u32 record_bits(const struct tables *t, const u32 *rec, size_t rest)
{
	return (rec[0] >> 26) + (record_offset_bits(t, rec, rest) & (OFFSET_BITS_LONG - 1));
}

/* Takes one step from 'pos' on, also with codes that are longer than the tables' index. */
static NOINLINE u32 one_step(const struct lanes *s, u32 pos, u32 *rec, size_t rest)
{
	const struct tables *t = s->t;
	u64 b = load64(s->in + (pos >> 3)) >> (pos & 7);
	u32 e = t->litlen[b & ((1 << LITLEN_BITS_MAX) - 1)], x = 0;
	u64 c = 0;

	if (e & ENTRY_LONG) {
		u32 r = zmash_decode_long(&t->lc, (u32)b);
		e = !r || r >> 4 > 285 ? RECORD_INVALID : zmash_litlen_entry(r >> 4, r & 15, (u32)b, 32);
	}
	if (e & ENTRY_NO_OFFSET) {
		x = offset_x(DUMMY_OFFSET, 0, 0);
		pos += e >> 26;
	} else {
		c = b >> (e & 63);
		pos += (e >> 26) + t->offset_bits[(u8)c];
		x = t->offset_x[(u8)c];
		if (t->offset_bits[(u8)c] & OFFSET_BITS_LONG) {
			u32 r = zmash_decode_long(&t->oc, (u32)c);
			pos -= OFFSET_BITS_LONG;
			if (!r || r >> 4 >= 30) {
				pos += 1 - (e >> 26);
				e = RECORD_INVALID;
			} else {
				u64 o = zmash_offset_info(r >> 4, r & 15);
				u32 offset = ((u32)o >> 16) + ((u32)(c >> (o >> 8 & 63)) & (u32)(o >> 48));
				u32 n = o & 63;
				pos += n;
				e += ENTRY_TOTAL(n);
				x = offset_x(offset, 0, 0);
#if RECORD_PARTS == 2
				u32 literals = e >> 6 & 3, len = e >> 18 & 0xff;
				if (literals == 3)
					literals = 0;
				else
					len += literals - MIN_MATCH;
				e = ENTRY_SPECIAL | ENTRY_LONG | (e & (0xffu << 10 | 63u << 26)) | len << 18;
				c = literals << 8 | (offset - 1) << 16;
#endif
			}
		}
	}
	rec[0] = e;
	rec[rest] = (u32)c;
#if RECORD_PARTS == 3
	rec[2 * rest] = x;
#endif
	(void)x;
	return pos;
}

/* The bit position at which step i of lane k began */
static u32 record_pos(const struct lanes *s, int k, int i)
{
	const u32 *r = s->records + k * LANE_STRIDE;
	int n = s->num_notes - 1;

	while (s->note_step[n] > i)
		n--;
	u32 pos = s->noted[n][k];
	for (int j = s->note_step[n]; j < i; j++)
		pos += record_bits(s->t, r + j, REST);
	return pos;
}

/* The positions of a segment's first steps */
struct beginning {
	u64 seen[MEET_BITS / 64];
	u8 step[MEET_BITS];
};

static void note_beginning(const struct lanes *s, const struct segment *g, struct beginning *b)
{
	const u32 *r = s->records + g->lane * LANE_STRIDE + g->first;
	int n = MIN(g->last - g->first, MEET_STEPS);

	memset(b->seen, 0, sizeof(b->seen));
	for (int i = 0, p = 0; i < n && p < MEET_BITS; i++) {
		b->seen[p >> 6] |= (u64)1 << (p & 63);
		b->step[p] = (u8)i;
		p += (int)record_bits(s->t, r + i, REST);
	}
}

/*
 * Finds a position where both segment g, from its lane's step 'from' on (at from_pos), and
 * the next segment started a step. Returns g's step (*next is the other one's), or -1.
 */
static int meet(const struct lanes *s, const struct segment *g, int from, u32 from_pos, const struct beginning *b, int *next)
{
	const struct segment *h = &s->segments[g->next];
	const u32 *r = s->records + g->lane * LANE_STRIDE;
	int n = s->num_notes - 1, i = from;
	u32 pos = from_pos;

	/* the last noted position before the next segment */
	while (n >= 0 && s->note_step[n] > from && (s->note_step[n] >= g->last || s->noted[n][g->lane] > h->start))
		n--;
	if (n >= 0 && s->note_step[n] > from) {
		i = s->note_step[n];
		pos = s->noted[n][g->lane];
	}
	for (; i < g->last; i++) {
		u32 p = pos - h->start;
		if (pos >= h->start) {
			if (p >= MEET_BITS)
				break;
			if (b->seen[p >> 6] >> (p & 63) & 1) {
				*next = h->first + b->step[p];
				return i;
			}
		}
		pos += record_bits(s->t, r + i, REST);
	}
	return -1;
}

/* What the decoder expects of a block before it has seen its end: zlib's blocks have this many symbols */
#define USUAL_SYMBOLS	16384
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
 * Runs the lanes from bit 'begin' of s->in to at least 'end', and leaves the segments in order,
 * starting with segment 0. No lane starts a step behind 'limit'.
 */
static void run_round(struct lanes *s, u32 begin, u32 end, u32 limit, u32 bits_per_step)
{
	const struct tables *t = s->t;
	u32 stop[LANES];		/* where each lane has done enough */
	int current[LANES];		/* its segment, or -1 */
	int num = LANES, active = LANES, i = 0;

	for (int k = 0; k < LANES; k++) {
		struct segment *g = &s->segments[k];
		g->start = s->pos[k] = begin + (u32)((u64)(end - begin) * (u32)k / LANES);
		g->goal = begin + (u32)((u64)(end - begin) * (u32)(k + 1) / LANES);
		g->lane = k;
		g->first = 0;
		g->next = k + 1 < LANES ? k + 1 : -1;
		stop[k] = MIN(g->goal + (g->next >= 0 ? SYNC_BITS : 0), limit);
		current[k] = k;
	}
	s->num_notes = 0;
	for (;;) {
		/* How many steps until the first lane is done? */
		u32 least = ~0u, room = ~0u;
		for (int k = 0; k < LANES; k++) {
			if (current[k] < 0) {
				s->pos[k] = begin;	/* keep it busy at a place that is safe to read */
				continue;
			}
			least = MIN(least, stop[k] - s->pos[k]);
			room = MIN(room, limit - s->pos[k]);
		}
		int n = (int)MIN(least / bits_per_step + 1, BATCH);
		n = MAX(n, BATCH_MIN);
		n = MIN(n, (int)(room / STEP_BITS_MAX) + 1);
		n = MIN(i + n, LANE_STEPS);

		s->note_step[s->num_notes] = i;
		memcpy(s->noted[s->num_notes++], s->pos, sizeof(s->pos));
		while (i < n) {
			PROF_ADD(steps, -(long)i * LANES);
			PROF(lanes, i = (int)run_lanes(s, i, n));
			PROF_ADD(steps, (long)i * LANES);
			for (int k = 0; k < LANES; k++) {
				u32 *r = &s->records[k * LANE_STRIDE + i - 1];
				u32 bits = record_offset_bits(t, r, REST);
				if (unlikely(bits & OFFSET_BITS_LONG)) {
					s->pos[k] = one_step(s, s->pos[k] - bits - (r[0] >> 26), r, REST);
					PROF_ADD(fixes, 1);
				}
			}
		}

		const bool full = i >= LANE_STEPS || s->num_notes >= NOTES;
		for (int k = 0; k < LANES; k++) {
			if (current[k] < 0 || (s->pos[k] < stop[k] && !full))
				continue;
			struct segment *g = &s->segments[current[k]];
			g->last = i;
			g->end = s->pos[k];
			current[k] = -1;
			active--;
		}
		if (!active) {
			PROF_ADD(segments, num);
			return;
		}
		if (active == LANES)
			continue;
		/* Let the others take over half of what the slowest ones have left. */
		for (int k = 0; k < LANES && num < MAX_SEGMENTS; k++) {
			if (current[k] >= 0)
				continue;
			int slowest = -1;
			u32 most = SPLIT_BITS;
			for (int j = 0; j < LANES; j++) {
				if (current[j] < 0)
					continue;
				u32 goal = s->segments[current[j]].goal;
				if (goal > s->pos[j] && goal - s->pos[j] > most) {
					most = goal - s->pos[j];
					slowest = j;
				}
			}
			if (slowest < 0)
				break;
			struct segment *g = &s->segments[current[slowest]], *h = &s->segments[num];
			h->start = s->pos[k] = s->pos[slowest] + most / 2;
			h->goal = g->goal;
			h->lane = k;
			h->first = i;
			h->next = g->next;
			g->goal = h->start;
			g->next = num;
			stop[k] = stop[slowest];
			stop[slowest] = MIN(h->start + SYNC_BITS, limit);
			current[k] = num++;
			active++;
		}
	}
}

struct writer {
	u8 *(*replay)(REPLAY_ARGS);
	const u8 *begin;
	u8 *out, *end;
};

/*
 * Writes the output of records rec to end. Returns NULL when they are done, or else the record at which
 * the block or the decoding ends, with *result saying why.
 */
static const u32 *write_records(struct writer *w, const struct tables *t, const u32 *rec, const u32 *end, size_t rest,
				int *result)
{
	int why;

	PROF_ADD(useful, -(rec - (const u32 *)0));
	PROF(replay, w->out = w->replay(t, &rec, end, rest, w->begin, w->out, w->end, &why));
	PROF_ADD(useful, rec - (const u32 *)0);
	if (likely(why == REPLAY_DONE))
		return NULL;
	*result = why == REPLAY_EOB ? SYMBOL_EOB : why == REPLAY_INVALID ? ZMASH_BAD_DATA : SYMBOL_OK;
	return rec;
}

/*
 * Decodes the symbols of a block for as long as lanes are worth it. Returns SYMBOL_EOB at the end of
 * the block, SYMBOL_OK if the rest has to be decoded in another way, or an error.
 */
static int decode_lanes(struct lanes *s, const struct tables *t, struct input *in, bool final, struct next_header *next,
			u32 *pre, const u8 *out_begin, u8 **outp, u8 *out_end)
{
	const u64 end_of_input = MIN(in->end, in->readable);
	const u64 expected = (u64)USUAL_SYMBOLS * t->symbol_bits >> 10;
	const u32 bits_per_step = MAX(t->symbol_bits * 5 >> 12, 1);	/* 1.25 symbols */
	/* a round can only be as long as the records have room for */
	const u64 round_max = MIN((u64)LANES * (LANE_STEPS - 200) * MAX(bits_per_step, 4), end_of_input);
	struct writer w = { replay_scalar, out_begin, *outp, out_end };
	struct scan scan;
	/* the bits where a block of the usual size ends */
	const u64 usual_from = in->pos + expected * 15 / 16, usual_to = in->pos + expected * 17 / 16;
	u64 block_end = ~(u64)0, scanned = in->pos;
	bool stopped = false;
	int result = SYMBOL_OK;

#if ARCH_X86
	w.replay = cpu() & CPU_AVX512 ? replay_avx512 : replay_avx2;
#else
	w.replay = replay_neon;
#endif
	s->t = t;
	if (final) {
		block_end = end_of_input;
	} else {
		const u64 safe = end_of_input - MIN(end_of_input, 8 * (DYNAMIC_HEADER_MAX + 64));
		scan_init(&scan, t, next, pre, in->skipped);
		if (in->usual) {
			PROF(scan, block_end = scan_block_end(&scan, in->in, usual_from, MIN(usual_to, safe)));
		}
	}

	while (!stopped) {
		u64 left = end_of_input - in->pos;
		if (left < LANES_MIN_INPUT || out_end - w.out < LANES_MIN_OUTPUT)
			break;
		if (block_end <= in->pos)
			block_end = ~(u64)0;	/* that was wrong */
		if (block_end == ~(u64)0) {
			u64 to = MIN(in->pos + round_max, end_of_input - 8 * (DYNAMIC_HEADER_MAX + 64));
			PROF(scan, block_end = scan_block_end(&scan, in->in, MAX(scanned, in->pos), to));
			scanned = MAX(scanned, to);
			left = MIN(left, round_max);
		}
		if (block_end != ~(u64)0)
			left = MIN(left, block_end - in->pos + 1);
		if (left > round_max)
			left /= (left + round_max - 1) / round_max;
		left = MAX(left, 64);

		PROF_ADD(rounds, 1);
		const u64 base = in->pos & ~(u64)7;
		s->in = in->in + (base >> 3);
		run_round(s, (u32)(in->pos - base), (u32)(in->pos - base + left),
			  (u32)MIN(end_of_input - base - STEP_BITS_MAX, 1u << 31), bits_per_step);

		/* Follow the right track from segment to segment. */
		int from = 0;
		u32 pos = (u32)(in->pos - base);
		for (const struct segment *g = &s->segments[0];; g = &s->segments[g->next]) {
			const u32 *records = &s->records[g->lane * LANE_STRIDE];
			struct beginning b;
			int upto = g->last, then = -1;

			if (g->next >= 0) {
				PROF(meet, note_beginning(s, &s->segments[g->next], &b);
				     upto = meet(s, g, from, pos, &b, &then));
				PROF_ADD(meets, 1);
				if (upto < 0) {
					PROF_ADD(failed, 1);
					upto = g->last;
				}
			}
			const u32 *last = write_records(&w, t, records + from, records + upto, REST, &result);
			if (last) {
				pos = record_pos(s, g->lane, (int)(last - records));
				if (result == SYMBOL_EOB)
					pos += *last >> 26;
				stopped = true;
				break;
			}
			pos = g->end;
			if (g->next < 0)
				break;
			const struct segment *h = &s->segments[g->next];
			if (then < 0) {
				/* They haven't met. Go on alone. */
				int n = 0;
				u32 p = pos;
				while (n < MEET_STEPS && p <= (u32)(end_of_input - base - STEP_BITS_MAX)) {
					u32 q = p - h->start;
					if (p >= h->start) {
						if (q >= MEET_BITS)
							break;
						if (b.seen[q >> 6] >> (q & 63) & 1) {
							then = h->first + b.step[q];
							break;
						}
					}
					p = one_step(s, p, s->extra + n++, EXTRA_REST);
				}
				last = write_records(&w, t, s->extra, s->extra + n, EXTRA_REST, &result);
				if (last) {
					for (const u32 *r = s->extra; r < last; r++)
						pos += record_bits(t, r, EXTRA_REST);
					if (result == SYMBOL_EOB)
						pos += *last >> 26;
					stopped = true;
					break;
				}
				pos = p;
				if (then < 0)
					break;
			} else {
				pos = record_pos(s, h->lane, then);
			}
			from = then;
		}
		in->pos = base + pos;
	}
	if (result == SYMBOL_EOB)
		in->usual = in->pos >= usual_from && in->pos <= usual_to;
	*outp = w.out;
	return result;
}
