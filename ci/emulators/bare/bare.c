/*
 * bare.c - what the library and tests/portable.c need on a computer without an operating system: calloc() and free(),
 * the functions of string.h, and a way to print something. It also says how much memory the library takes.
 */
#include "bare.h"
#include "zmash.h"
#include <string.h>

#ifndef ROUNDS
#  define ROUNDS 100
#endif
#ifndef SEED
#  define SEED 1
#endif

int test_main(uint32_t rounds, uint32_t seed);
void test_print(const char *text) { machine_print(text); }

/* Plain loops. The compiler mustn't turn them into calls of these same functions (-fno-builtin). */
void *memcpy(void *to, const void *from, size_t n)
{
	unsigned char *t = to;
	const unsigned char *f = from;
	while (n--)
		*t++ = *f++;
	return to;
}
void *memmove(void *to, const void *from, size_t n)
{
	unsigned char *t = to;
	const unsigned char *f = from;
	if (t < f)
		return memcpy(to, from, n);
	while (n--)
		t[n] = f[n];
	return to;
}
void *memset(void *to, int c, size_t n)
{
	unsigned char *t = to;
	while (n--)
		*t++ = (unsigned char)c;
	return to;
}
int memcmp(const void *a, const void *b, size_t n)
{
	const unsigned char *x = a, *y = b;
	for (; n; n--, x++, y++)
		if (*x != *y)
			return *x - *y;
	return 0;
}

/*
 * The simplest malloc() that works here: each block lies behind the one before. One that is given back can only be used
 * again if all later ones have been given back, too, which is true for the library's objects.
 */
typedef struct {
	size_t size;	/* with this header */
	size_t used;
} block;
#define ALIGN 16
static char *heap;		/* the end of the last block */
static size_t most;		/* bytes that were in use at the same time */

void *malloc(size_t n);
void *malloc(size_t n)
{
	block *b;
	if (!heap)
		heap = heap_start;
	n = (n + ALIGN + ALIGN - 1) & ~(size_t)(ALIGN - 1);
	if (n < ALIGN || n > (size_t)(heap_end - heap))
		return NULL;
	b = (block *)heap;
	b->size = n;
	b->used = 1;
	heap += n;
	if ((size_t)(heap - heap_start) > most)
		most = (size_t)(heap - heap_start);
	return (char *)b + ALIGN;
}
void *calloc(size_t n, size_t size);
void *calloc(size_t n, size_t size)
{
	void *p = malloc(n * size);	/* The library never asks for so much that this could overflow. */
	return p ? memset(p, 0, n * size) : p;
}
void free(void *p);
void free(void *p)
{
	char *at = heap_start, *end = heap_start;
	if (!p)
		return;
	((block *)((char *)p - ALIGN))->used = 0;
	/* The heap ends behind the last block that is still in use. */
	for (; at < heap; at += ((block *)at)->size)
		if (((block *)at)->used)
			end = at + ((block *)at)->size;
	heap = end;
}

_Noreturn void abort(void);
_Noreturn void abort(void)
{
	test_print("abort() was called.\n");
	machine_stop(1);
}
/* With debug assertions, the library says here why it calls abort(). */
ptrdiff_t write(int file, const void *text, size_t n);
ptrdiff_t write(int file, const void *text, size_t n)
{
	char one[2] = { 0 };
	(void)file;
	for (size_t i = 0; i < n; i++) {
		one[0] = ((const char *)text)[i];
		test_print(one);
	}
	return (ptrdiff_t)n;
}
_Noreturn void bare_fault(void)
{
	test_print("The CPU can't go on: an instruction that it doesn't have, or a wrong address.\n");
	machine_stop(1);
}

/* How deep the stack gets: it is filled with a pattern first, and what is left of that wasn't used. */
#define PATTERN 0xa5
static void __attribute__((noinline)) fill_stack(void)
{
	/* not what is in use right now */
	volatile char here, *p = &here - 256;
	while (p-- > stack_bottom)
		*p = (char)PATTERN;
}
static size_t stack_depth(const char *from)
{
	const volatile char *p = stack_bottom;
	while (p < from && *p == (char)PATTERN)
		p++;
	return (size_t)(from - p);
}

static void print(const char *before, size_t n, const char *after)
{
	char text[24], *p = text + 23;
	for (*p = 0; *--p = (char)('0' + n % 10), n /= 10;)
		;
	test_print(before);
	test_print(p);
	test_print(after);
}

/* Says how much memory it takes to compress so many bytes and to decompress them. run.py makes a table of these lines. */
static void __attribute__((noinline)) memory(size_t size)
{
	static unsigned char in[100000], packed[110000], out[100000];
	size_t n = 0;
	char here = 0;

	for (size_t i = 0; i < size; i++)
		in[i] = (unsigned char)("zmash"[i % 5] + i % 11 * (i / 1000));
	print("Memory for ", size, " bytes of data:\n");
	for (int level = ZMASH_MIN_LEVEL; level <= ZMASH_MAX_LEVEL; level++) {
		most = 0;
		fill_stack();
		zmash_compressor *c = zmash_compressor_new(level);
		n = c ? zmash_compress(c, ZMASH_GZIP, in, size, packed, sizeof(packed)) : 0;
		zmash_compressor_free(c);
		zmash_free_unused_memory(); /* The next level shows how much it needs itself. */
		print("  level ", (size_t)level, "");
		print(", ", size, n ? " bytes: " : " bytes: not enough of ");
		print("", most, " bytes, and ");
		print("", stack_depth(&here), " of stack\n");
	}
	most = 0;
	fill_stack();
	zmash_decompressor *d = zmash_decompressor_new();
	if (d)
		zmash_decompress(d, ZMASH_GZIP, packed, n, out, sizeof(out), NULL, NULL);
	zmash_decompressor_free(d);
	print("  decompressing, ", size, " bytes: ");
	print("", most, " bytes, and ");
	print("", stack_depth(&here), " of stack\n");
}

void bare_main(void)
{
	memory(3000);
	memory(100000);		/* more than two windows */
	machine_stop(test_main(ROUNDS, SEED));
}
