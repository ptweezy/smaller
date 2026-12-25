/* Things every source file needs. */
#ifndef COMMON_H
#define COMMON_H

#include "../include/zmash.h"
#include <stdbool.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
typedef int64_t s64;

#define likely(x)	__builtin_expect(!!(x), 1)
#define unlikely(x)	__builtin_expect(!!(x), 0)
#define INLINE		static inline __attribute__((always_inline))
#define NOINLINE	__attribute__((noinline))
#define ALIGNED(n)	__attribute__((aligned(n)))
#define MIN(a, b)	((a) < (b) ? (a) : (b))
#define MAX(a, b)	((a) > (b) ? (a) : (b))
#define ARRAY_LEN(a)	(sizeof(a) / sizeof((a)[0]))
#define PREFETCH(p)	__builtin_prefetch(p)

#if defined(__x86_64__)
#  define ARCH_X86 1
#  define ARCH_ARM64 0
#elif defined(__aarch64__) && defined(__ARM_NEON)
#  define ARCH_X86 0
#  define ARCH_ARM64 1
#else
#  define ARCH_X86 0
#  define ARCH_ARM64 0
#endif

/* For lab/prof_decode.c: PROF(name, statement) measures the time a statement takes, PROF_ADD() counts something. */
#ifdef ZMASH_PROFILE
#  include "../lab/prof.h"
#else
#  define PROF(name, ...) __VA_ARGS__
#  define PROF_ADD(name, n) ((void)0)
#endif

/* Unaligned little-endian loads and stores */
#if defined(__BYTE_ORDER__) && __BYTE_ORDER__ == __ORDER_BIG_ENDIAN__
#  define LE16(v) __builtin_bswap16(v)
#  define LE32(v) __builtin_bswap32(v)
#  define LE64(v) __builtin_bswap64(v)
#else
#  define LE16(v) (v)
#  define LE32(v) (v)
#  define LE64(v) (v)
#endif
INLINE u16 load16(const void *p) { u16 v; memcpy(&v, p, 2); return LE16(v); }
INLINE u32 load32(const void *p) { u32 v; memcpy(&v, p, 4); return LE32(v); }
INLINE u64 load64(const void *p) { u64 v; memcpy(&v, p, 8); return LE64(v); }
INLINE void store16(void *p, u16 v) { v = LE16(v); memcpy(p, &v, 2); }
INLINE void store32(void *p, u32 v) { v = LE32(v); memcpy(p, &v, 4); }
INLINE void store64(void *p, u64 v) { v = LE64(v); memcpy(p, &v, 8); }
INLINE u32 load32be(const void *p) { return __builtin_bswap32(load32(p)); }
INLINE void store32be(void *p, u32 v) { store32(p, __builtin_bswap32(v)); }

INLINE unsigned ctz32(u32 v) { return (unsigned)__builtin_ctz(v); }
INLINE unsigned ctz64(u64 v) { return (unsigned)__builtin_ctzll(v); }
INLINE unsigned bsr32(u32 v) { return 31 - (unsigned)__builtin_clz(v); }

/* DEFLATE format constants */
enum {
	BLOCK_STORED = 0,
	BLOCK_STATIC = 1,
	BLOCK_DYNAMIC = 2,
	MIN_MATCH = 3,
	MAX_MATCH = 258,
	WINDOW_SIZE = 32768,
	NUM_LITLEN = 288,
	NUM_OFFSET = 32,
	NUM_PRECODE = 19,
	EOB = 256,
	MAX_CODELEN = 15,
	MAX_PRE_CODELEN = 7
};

/* Bytes that a zlib or gzip wrapper adds (without optional gzip fields) */
#define ZLIB_OVERHEAD 6
#define GZIP_OVERHEAD 18

#endif
