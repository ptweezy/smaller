/*
 * The fast loop for one position at a time. Included once per CPU type, with
 * FAST_NAME, FAST_TARGET and FAST_COPY defined.
 *
 * If t->flat isn't 0, most entries have the same number of bits and of literals. Then the
 * loop bets on that: as long as the branch is predicted right, the next lookup doesn't have
 * to wait for this one.
 *
 * It runs while at least FAST_IN_MARGIN readable input bytes and
 * FAST_OUT_MARGIN writable output bytes are left, and returns the output position.
 * It stops early at the end of the block (*why = FAST_EOB, *pos is behind it) or at
 * a symbol that it can't decode (FAST_RARE, *pos is at the symbol).
 */
static FAST_TARGET NOINLINE u8 *FAST_NAME(const struct tables *t, const u8 *in, u64 *pos, const u8 *in_limit,
					  const u8 *out_begin, u8 *out, const u8 *out_limit, int *why)
{
	const u32 *const litlen = t->litlen;
	const u64 *const offsets = t->offset_info;
	const u64 mask = (1u << t->litlen_bits) - 1;
	const u32 flat = t->flat, flat_bits = flat >> 26, flat_literals = flat >> 6 & 3;
	const u8 *next = in + (*pos >> 3);
	u64 buf = 0;
	/* Only the low 6 bits of 'left' (the valid bits in buf) are kept exact. */
	u32 left = 0;
	u32 e;

#define REFILL() do {						\
	buf |= load64(next) << (left & 63);			\
	next += (63 - (left & 63)) >> 3;			\
	left |= 56;						\
} while (0)
#define FLAT() do {						\
	if (unlikely((e & FLAT_MASK) != flat))			\
		goto other;					\
	store16(out, (u16)(e >> 10));				\
	out += flat_literals;					\
	buf >>= flat_bits;					\
	left -= flat_bits;					\
	e = litlen[buf & mask];					\
} while (0)
#define LITERALS() do {						\
	store16(out, (u16)(e >> 10));				\
	out += e >> 6 & 3;					\
	buf >>= e >> 26;					\
	left -= e >> 26;					\
	e = litlen[buf & mask];					\
} while (0)

	REFILL();
	buf >>= *pos & 7;
	left -= *pos & 7;
	e = litlen[buf & mask];
	*why = FAST_LIMIT;
	do {
		REFILL();
		if (flat) {
			/* at most 12 bits each */
			FLAT();
			FLAT();
			FLAT();
			FLAT();
			continue;
other:
			REFILL();
		}
		if (e & ENTRY_NO_OFFSET) {
			if (unlikely((e & ENTRY_SPECIAL) == ENTRY_SPECIAL))
				goto rare;
			LITERALS();
			if (e & ENTRY_NO_OFFSET) {
				if (unlikely((e & ENTRY_SPECIAL) == ENTRY_SPECIAL))
					goto rare;
				LITERALS();
				REFILL();
				if (e & ENTRY_NO_OFFSET) {
					if (unlikely((e & ENTRY_SPECIAL) == ENTRY_SPECIAL))
						goto rare;
					LITERALS();
					continue;
				}
			}
		}
		/* A length, maybe behind a literal. At least 44 bits are left for up to 12 + 5 + 8 + 13. */
		u64 c = buf >> (e & 63);
		u64 o = offsets[(u8)c];
		if (unlikely(!o))
			goto rare;
		u32 literals = e >> 6 & 3;
		u32 len = e >> 18 & 0xff;
		if (unlikely(literals == 3)) {
			u32 x = e >> 10 & 0xff;
			len += MIN_MATCH + ((u32)(buf >> ((e & 63) - x)) & ((1u << x) - 1));
			literals = 0;
		}
		store16(out, (u16)(e >> 10));
		out += literals;
		u32 offset = ((u32)o >> 16) + ((u32)(c >> (o >> 8 & 63)) & (u32)(o >> 48));
		if (unlikely(offset > (size_t)(out - out_begin))) {
			out -= literals;
			goto rare;
		}
		buf = c >> (o & 63);
		left -= (e >> 26) + ((u32)o & 63);
		e = litlen[buf & mask];
		out = FAST_COPY(out, offset, len);
	} while (next < in_limit && out < out_limit);
	goto done;
rare:
	*why = FAST_RARE;
	if ((e & (ENTRY_NO_OFFSET | ENTRY_LONG | ENTRY_SPECIAL)) == (ENTRY_NO_OFFSET | ENTRY_SPECIAL)) {
		*why = FAST_EOB;
		left -= e >> 26;
	}
done:
	*pos = (u64)(next - in) * 8 - (left & 63);
	return out;
#undef REFILL
#undef LITERALS
#undef FLAT
}
#undef FAST_NAME
#undef FAST_TARGET
#undef FAST_COPY
