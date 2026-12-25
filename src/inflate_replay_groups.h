/*
 * The loop over groups of records, see inflate_replay.h. Included with these macros:
 *	REPLAY_NAME, REPLAY_TARGET
 *	REPLAY_PREPARE	fills a struct group
 *	RECORD_BIT	gets a record's bit from one of its masks
 *	GET		gets a record's number from one of its vectors
 *	PUT_LITERALS	writes a record's literals
 *	REPLAY_WIDE	whether to copy 64 bytes for every record
 */
#define GROUP_MARGIN	(GROUP * (2 + 64) + REPLAY_MARGIN)

static NOINLINE REPLAY_TARGET u8 *REPLAY_NAME(REPLAY_ARGS)
{
	const u32 *rec = *recp;
	const bool wide = REPLAY_WIDE;	/* a constant */
	u32 last[RECORD_PARTS * GROUP];
	struct group g;

	*why = REPLAY_DONE;
	while (rec < end) {
		const size_t done = (size_t)(out - out_begin);

		if (unlikely(done < DUMMY_OFFSET || out_end - out < GROUP_MARGIN)) {
			/* Too close to the start or the end of the output */
			*recp = rec;
			out = replay_scalar(t, recp, MIN(rec + GROUP, end), rest, out_begin, out, out_end, why);
			rec = *recp;
			if (*why != REPLAY_DONE)
				return out;
			continue;
		}

		const u32 *from = rec;
		size_t from_rest = rest;
		if (unlikely(end - rec < GROUP)) {
			/* Fill up the last group with records that do nothing. */
			const int n = (int)(end - rec);
			for (int i = 0; i < GROUP; i++) {
				last[i] = i < n ? rec[i] : ENTRY_NO_OFFSET;
				for (int part = 1; part < RECORD_PARTS; part++)
					last[part * GROUP + i] = rec[part * rest + i];
#if RECORD_PARTS == 3
				if (i >= n)
					last[2 * GROUP + i] = offset_x(DUMMY_OFFSET, 0, 0);
#endif
			}
			from = last;
			from_rest = GROUP;
		}
		if (likely(done >= WINDOW_SIZE))
			REPLAY_PREPARE(&g, t, from, from_rest, WINDOW_SIZE, wide);
		else
			REPLAY_PREPARE(&g, t, from, from_rest, (u32)done, wide);

#define EACH(X) X(0) X(1) X(2) X(3) X(4) X(5) X(6) X(7)
		if (likely(!g.over32 && !wide)) {
#define ONE(i) {									\
	PUT_LITERALS(out, g.literals, i);						\
	u8 *to = out + GET(g.num, i);							\
	STORE32(to, LOAD32(to - GET(g.offset, i)));					\
	out += GET(g.size, i);								\
}
			EACH(ONE)
#undef ONE
		} else if (!wide) {
#define ONE(i) {									\
	PUT_LITERALS(out, g.literals, i);						\
	u8 *to = out + GET(g.num, i);							\
	const u8 *src = to - GET(g.offset, i);						\
	v32 a = LOAD32(src);								\
	STORE32(to, a);									\
	if (RECORD_BIT(g.over32, i)) {							\
		v32 b = LOAD32(src + 32);						\
		STORE32(to + 32, b);							\
		if (unlikely(RECORD_BIT(g.odd, i))) {					\
			u8 *next = replay_odd(t, from + i, from_rest, out_begin, out, out_end, why);	\
			if (unlikely(!next)) {						\
				*recp = rec + i;					\
				return out;						\
			}								\
			out = next;							\
			break;								\
		}									\
	}										\
	out += GET(g.size, i);								\
}
#define ONE_(i) do ONE(i) while (0);
			EACH(ONE_)
#undef ONE
#undef ONE_
		} else {
#define ONE(i) {									\
	PUT_LITERALS(out, g.literals, i);						\
	u8 *to = out + GET(g.num, i);							\
	const u8 *src = to - GET(g.offset, i);						\
	v32 a = LOAD32(src), b = LOAD32(src + 32);					\
	STORE32(to, a);									\
	STORE32(to + 32, b);								\
	if (unlikely(RECORD_BIT(g.odd, i))) {						\
		u8 *next = replay_odd(t, from + i, from_rest, out_begin, out, out_end, why);	\
		if (unlikely(!next)) {							\
			*recp = rec + i;						\
			return out;							\
		}									\
		out = next;								\
	} else {									\
		out += GET(g.size, i);							\
	}										\
}
			EACH(ONE)
#undef ONE
		}
#undef EACH
		rec += GROUP;
	}
	*recp = end;
	return out;
}
#undef GROUP_MARGIN
#undef REPLAY_NAME
#undef REPLAY_WIDE
