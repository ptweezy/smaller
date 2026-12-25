/* CRC-32 and Adler-32 in plain C. */
#include "checksum.h"
#include "crc32_table.h"

#define ADLER_MOD 65521
#define ADLER_CHUNK 5552	/* the most bytes before the 32-bit sums can overflow */

u32 zmash_crc32(u32 crc, const void *buf, size_t size)
{
	const u8 *p = buf;

	crc = ~crc;
	for (; size >= 8; size -= 8, p += 8) {
		u64 v = load64(p) ^ crc;
		crc = crc32_table[7][v & 0xff] ^ crc32_table[6][v >> 8 & 0xff] ^
		      crc32_table[5][v >> 16 & 0xff] ^ crc32_table[4][v >> 24 & 0xff] ^
		      crc32_table[3][v >> 32 & 0xff] ^ crc32_table[2][v >> 40 & 0xff] ^
		      crc32_table[1][v >> 48 & 0xff] ^ crc32_table[0][v >> 56];
	}
	while (size--)
		crc = crc >> 8 ^ crc32_table[0][(u8)crc ^ *p++];
	return ~crc;
}

u32 zmash_adler32(u32 adler, const void *buf, size_t size)
{
	const u8 *p = buf;
	u32 a = adler & 0xffff, b = adler >> 16;

	while (size) {
		size_t n = MIN(size, ADLER_CHUNK);
		size -= n;
		while (n--) {
			a += *p++;
			b += a;
		}
		a %= ADLER_MOD;
		b %= ADLER_MOD;
	}
	return b << 16 | a;
}
