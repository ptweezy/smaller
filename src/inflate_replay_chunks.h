/*
 * The loop over chunks of records. Included once per CPU type, with REPLAY_NAME, REPLAY_TARGET,
 * REPLAY_PREPARE (which fills a struct chunk) and COPY64 defined.
 */
static NOINLINE REPLAY_TARGET u8 *REPLAY_NAME(REPLAY_ARGS)
{
	struct chunk ch;
	const u32 *rec = *recp;

	*why = REPLAY_DONE;
	while (rec < end) {
		long n = MIN(end - rec, CHUNK);
		size_t done = (size_t)(out - out_begin);

		if (likely(done >= DUMMY_OFFSET + 64)) {
			u8 *base = out - CHUNK_BIAS;
			REPLAY_PREPARE(&ch, t, rec, rest, n, done >= WINDOW_SIZE ? 0 : (u32)(CHUNK_BIAS - done + 1));
			if (likely((size_t)(out_end - out) >= ch.at[(n + 15) & ~15] - CHUNK_BIAS + REPLAY_MARGIN)) {
				goto chunk;
			}
			(void)base;
		}
		/* Too close to the start or the end of the output */
		*recp = rec;
		out = replay_scalar(t, recp, rec + n, rest, out_begin, out, out_end, why);
		rec = *recp;
		if (*why != REPLAY_DONE)
			return out;
		continue;
chunk:;
		u8 *const base = out - CHUNK_BIAS;
		const bool wide = __builtin_popcountll(ch.special) >= 6;
		u64 m = wide ? ch.special64 : ch.special;
		long i = 0;

		if (n < CHUNK)
			m = (m & (((u64)1 << n) - 1)) | (u64)1 << n;
		for (;;) {
			long stop = m ? (long)ctz64(m) : CHUNK;
			/*
			 * This may go past 'stop', but does no harm there: it only writes behind
			 * the output of the record at 'stop', and those records are done again.
			 */
#define ONE(j, COPY) do {								\
	store16(base + ch.at[j], (u16)ch.literals[j]);					\
	COPY(base + ch.to[j], base + ch.from[j] - 1);					\
} while (0)
#define COPY32(d, s) STORE32(d, LOAD32(s))
			if (wide) {
				for (; i < stop; i += 4) {
					ONE(i, COPY64);
					ONE(i + 1, COPY64);
					ONE(i + 2, COPY64);
					ONE(i + 3, COPY64);
				}
			} else {
				for (; i < stop; i += 4) {
					ONE(i, COPY32);
					ONE(i + 1, COPY32);
					ONE(i + 2, COPY32);
					ONE(i + 3, COPY32);
				}
			}
#undef ONE
#undef COPY32
			i = stop;
			if (stop == n) {
				rec += n;
				out = base + ch.at[n];
				break;
			}

			u32 e = rec[i], literals = e >> 6 & 3, len;
			u8 *at = base + ch.at[i];
			if (literals == 3) {
				if (replay_stop(e, why)) {
					*recp = rec + i;
					return at;
				}
				len = (e >> 18 & 0xff) + MIN_MATCH;
				literals = 0;
				if (e & ENTRY_LONG) {
					u32 c = rec[rest + i], offset = (c >> 16) + 1;
					literals = c >> 8 & 1;
					*at = (u8)(e >> 10);
					if (offset > (size_t)(at - out_begin) + literals)
						goto invalid;
					out = copy_long(at + literals, offset, len);
					rec += i + 1;	/* the positions of the others may be wrong by one */
					break;
				}
			} else {
				len = e >> 18 & 0xff;
				store16(at, (u16)(e >> 10));
			}
			if (unlikely(ch.far >> i & 1))
				goto invalid;
			copy_long(at + literals, ch.to[i] - ch.from[i] + 1, len);
			i++;
			m &= m - 1;
			continue;
invalid:
			*why = REPLAY_INVALID;
			*recp = rec + i;
			return at;
		}
	}
	*recp = rec;
	return out;
}
#undef REPLAY_NAME
#undef REPLAY_TARGET
#undef REPLAY_PREPARE
#undef COPY64
