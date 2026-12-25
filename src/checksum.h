#ifndef CHECKSUM_H
#define CHECKSUM_H
#include "common.h"

/* The checksum that a format ends with */
INLINE u32 checksum(zmash_format format, u32 sum, const void *p, size_t n)
{
	return format == ZMASH_GZIP ? zmash_crc32(sum, p, n) :
	       format == ZMASH_ZLIB ? zmash_adler32(sum, p, n) : 0;
}
#define CHECKSUM_INIT(format) ((u32)((format) == ZMASH_ZLIB))
#endif
