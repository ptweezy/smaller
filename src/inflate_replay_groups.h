/*
 * The loop over groups of records, see inflate_replay.h. Included once per CPU type, with these macros:
 * REPLAY_NAME, REPLAY_TARGET, REPLAY_PREPARE, which fills a struct group, RECORD_BIT, which gets a record's
 * bit from one of its masks, GET, which gets one number from one of its vectors, and SPREAD, which writes all
 * numbers of a vector to an array of GROUP_ELEMENT.
 */
#define GROUP_MARGIN	(GROUP * (2 + 64) + REPLAY_MARGIN)

static NOINLINE REPLAY_TARGET u8 *REPLAY_NAME(REPLAY_ARGS)
{
	const u32 *rec = *recp;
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

		int n = (int)MIN(end - rec, GROUP);
		if (likely(done >= WINDOW_SIZE))
			REPLAY_PREPARE(&g, t, rec, rest, WINDOW_SIZE);
		else
			REPLAY_PREPARE(&g, t, rec, rest, (u32)done);
		if (likely(!g.over32 && n == GROUP)) {
#define ONE(i) do {									\
	store16(out, (u16)GET(g.literals, i));						\
	u8 *to_ = out + GET(g.num, i);							\
	STORE32(to_, LOAD32(to_ - GET(g.offset, i)));					\
	out += GET(g.size, i);								\
} while (0)
			ONE(0);
			ONE(1);
			ONE(2);
			ONE(3);
			ONE(4);
			ONE(5);
			ONE(6);
			ONE(7);
#undef ONE
			rec += GROUP;
			continue;
		}

		GROUP_ELEMENT offsets[GROUP], nums[GROUP], sizes[GROUP], literals[GROUP];
		if (!g.over32)
			g.odd = 0;
		SPREAD(g.offset, offsets);
		SPREAD(g.num, nums);
		SPREAD(g.size, sizes);
		SPREAD(g.literals, literals);
		for (int i = 0; i < n; i++, rec++) {
			u8 *to = out + nums[i];
			u32 offset = offsets[i];

			store16(out, (u16)literals[i]);
			if (likely(!RECORD_BIT(g.odd, i))) {
				v32 a = LOAD32(to - offset), b = LOAD32(to - offset + 32);
				STORE32(to, a);
				STORE32(to + 32, b);
				out += sizes[i];
				continue;
			}

			const u32 e = *rec;
			u32 len = sizes[i] - nums[i];
			if (replay_stop(e, why))
				goto stop;
#if RECORD_PARTS == 2
			if (e & ENTRY_LONG) {
				u32 c = rec[rest], one = c >> 8 & 1;
				to = out + one;
				len -= one;
				offset = (c >> 16) + 1;
			}
#endif
			if (unlikely(offset > (size_t)(to - out_begin))) {
				*why = REPLAY_INVALID;
				goto stop;
			}
			if (unlikely(out_end - to < (ptrdiff_t)len + GROUP_MARGIN)) {
				*why = REPLAY_FULL;
				goto stop;
			}
			out = copy_long(to, offset, len);
		}
	}
stop:
	*recp = rec;
	return out;
}
#undef GROUP_MARGIN
#undef RECORD_BIT
#undef GET
#undef SPREAD
#undef GROUP_ELEMENT
#undef REPLAY_NAME
#undef REPLAY_TARGET
#undef REPLAY_PREPARE
