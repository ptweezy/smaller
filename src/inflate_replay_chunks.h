/* The loop over chunks of records for AVX-512, see inflate_replay.h. */
static NOINLINE TARGET_AVX512 u8 *replay_avx512(REPLAY_ARGS)
{
	struct chunk ch;
	const u32 *rec = *recp;

	*why = REPLAY_DONE;
	while (rec < end) {
		const int n = (int)MIN(end - rec, CHUNK);
		const size_t done = (size_t)(out - out_begin);
		u8 *const base = out - WINDOW_SIZE;
		bool fits = false;

		if (likely(done >= DUMMY_OFFSET + 64)) {
			prepare_avx512(&ch, t, rec, rest, n, done);
			fits = out_end - out >= (u16)ch.run[ch.num] - WINDOW_SIZE + REPLAY_MARGIN;
		}
		if (unlikely(!fits)) {
			/* Too close to the start or the end of the output */
			*recp = rec;
			out = replay_scalar(t, recp, rec + n, rest, out_begin, out, out_end, why);
			rec = *recp;
			if (*why != REPLAY_DONE)
				return out;
			continue;
		}

		/* If there are many matches over 32 bytes, always copy 64. */
		const bool wide = __builtin_popcountll(ch.special) >= 6;
		u64 m = wide ? ch.special64 : ch.special;
		for (int i = 0;;) {
			const int stop = m ? (int)ctz64(m) : ch.num;
			/*
			 * This may go past 'stop', but does no harm there: it only writes behind the
			 * output up to 'stop', and what comes after it is done again.
			 */
#define ONE(j, COPY) do {								\
	u32 run = ch.run[j], copy = ch.copy[j];						\
	memcpy(base + (u16)run, ch.literals + (run >> 16), 16);				\
	COPY(base + (u16)copy, base + (copy >> 16));					\
} while (0)
#define COPY32(d, s) STORE32(d, LOAD32(s))
#define COPY64(d, s) _mm512_storeu_si512(d, _mm512_loadu_si512(s))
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
#undef COPY64
			i = stop;
			if (stop == ch.num) {
				rec += n;
				out = base + (u16)ch.run[stop];
				break;
			}

			const u32 run = ch.run[i], copy = ch.copy[i];
			const u32 *r = rec + ctz64(_pdep_u64((u64)1 << i, ch.kept));
			u8 *to = base + (u16)copy;
			memcpy(base + (u16)run, ch.literals + (run >> 16), 16);
			if (replay_stop(*r, why)) {
				*recp = r;
				return to;
			}
			u32 len = (u16)ch.run[i + 1] - (u16)copy, offset = (u16)copy - (copy >> 16);
			if (*r & ENTRY_LONG) {
				u32 c = r[rest], literals = c >> 8 & 1;
				*to = (u8)(*r >> 10);
				len -= literals;
				offset = (c >> 16) + 1;
				if (unlikely(offset > (size_t)(to - out_begin) + literals)) {
					*why = REPLAY_INVALID;
					*recp = r;
					return to;
				}
				to += literals;
			} else if (unlikely(ch.far >> i & 1)) {
				*why = REPLAY_INVALID;
				*recp = r;
				return to;
			}
			copy_long(to, offset, len);
			i++;
			m &= m - 1;
		}
	}
	*recp = rec;
	return out;
}
