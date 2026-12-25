/*
 * Decoding tables, and reading them from a block header.
 *
 * litlen table, indexed by the next bits of the input. One entry holds up to two
 * symbols: literal, literal + literal, length, or literal + length.
 *
 *	Bit 5-0:	bits up to the offset code; 62 or 63 if none follows
 *	Bit 7-6:	number of literals; 3 = a length whose extra bits didn't fit in
 *			the index: bits 25-18 hold its base - 3, bits 17-10 the number of
 *			extra bits, which are the last ones before the offset code
 *	Bit 8:		ENTRY_NO_OFFSET. Without any literal, this is the end of the block.
 *	Bit 9:		ENTRY_LONG: the code is longer than the index, or invalid
 *	Bit 25-10:	the literals, or literal and length - 3
 *	Bit 31-26:	bits used, including the length's extra bits
 *
 * offset tables, indexed by the next 8 bits plus bits 9-8 of the litlen entry, so
 * that an entry without an offset picks a harmless dummy without a branch:
 *
 *  offset_bits:  bit 31-26 = bits used by code and extra bits. For long and invalid
 *		  codes all ones, so that adding a litlen entry carries out of bit 31.
 *  offset_info:  bit 5-0 = bits used by code and extra bits, bit 13-8 = by the code,
 *		  bit 31-16 = base, bit 63-48 = mask for the extra bits;
 *		  0 for long and invalid codes
 */
#ifndef INFLATE_TABLES_H
#define INFLATE_TABLES_H
#include "common.h"

#define LITLEN_BITS_MAX	12
#define OFFSET_BITS	8
#define ENTRY_NO_OFFSET	0x100u
#define ENTRY_LONG	0x200u
#define ENTRY_XLEN	0xC0u		/* bits 7-6 */
#define ENTRY_TOTAL(n)	((u32)(n) << 26)
#define ENTRY_INVALID	(62 | ENTRY_NO_OFFSET | ENTRY_LONG | ENTRY_TOTAL(1))
#define OFFSET_DUMMY	0x100		/* index of the dummy entries */

/* Codes longer than the table's index are decoded from the canonical code itself. */
struct canonical {
	u32 limit[17];			/* codes of up to n bits are below limit[n], as 16-bit numbers */
	int first[16];			/* sorted[first[n] + code] is the symbol */
	u16 sorted[NUM_LITLEN + 1];	/* symbols by code length; +1 for the unused ones */
};

struct tables {
	u32 litlen[1 << LITLEN_BITS_MAX] ALIGNED(64);
	u32 offset_bits[4 << OFFSET_BITS] ALIGNED(64);
	u64 offset_info[4 << OFFSET_BITS];
	struct canonical lc, oc;
	unsigned litlen_bits;		/* index bits of 'litlen' */
	u32 second[1 << LITLEN_BITS_MAX];	/* scratch */
	u8 lens[NUM_LITLEN + NUM_OFFSET + 8];
	u32 pre[1 << MAX_PRE_CODELEN];
};

/* Reads the code lengths of a dynamic block from bit *pos of 'in', which must be
 * readable for DYNAMIC_HEADER_MAX bytes from there. Returns false if they are invalid,
 * with *pos behind the bits that show it. */
#define DYNAMIC_HEADER_MAX 320
bool zmash_read_lengths(struct tables *t, const u8 *in, u64 *pos, unsigned *num_litlen, unsigned *num_offset);
void zmash_static_lengths(struct tables *t);

/* Builds the tables from t->lens. Returns false if a code is invalid. */
bool zmash_build_tables(struct tables *t, unsigned num_litlen, unsigned num_offset, unsigned litlen_bits);

/* The symbol whose code starts at the lowest bit of 'bits', and its code's length: symbol << 4 | length.
 * 0 if there is none. */
u32 zmash_decode_long(const struct canonical *c, u32 bits);

/* The litlen entry for one symbol whose code has n bits. 'bits' starts at the code and
 * has 'avail' valid bits. */
u32 zmash_litlen_entry(unsigned sym, unsigned n, u32 bits, unsigned avail);
u64 zmash_offset_info(unsigned sym, unsigned n);

#endif
