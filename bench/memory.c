/* memory.c - how much memory libraries need to compress or decompress a file, beside the file and the room for the output.
 *   memory MAKER.so:LEVEL FILE A.so...
 * MAKER makes the stream that all of them decompress. Prints a line for each library and level, with tabs between:
 *   name c|d|cs|ds level heap stack
 * cs and ds are compression and decompression in pieces, where input and room for output come in 64 KB at a time.
 * These are the most bytes that a call had at any time, together with its context. The stack only counts beyond the few KB
 * that every thread uses. This only works on Linux, where a program can put its own malloc in front of everybody's. It
 * doesn't see memory that a library gets in other ways, or that is part of the library. */
#define _GNU_SOURCE
#include "library.h"
#include <dlfcn.h>
#include <errno.h>
#include <malloc.h>
#include <pthread.h>
#include <stdio.h>

void *__libc_malloc(size_t), *__libc_calloc(size_t, size_t), *__libc_realloc(void *, size_t), *__libc_memalign(size_t, size_t);
void __libc_free(void *);

static size_t now, most;
static void *add(void *p)
{
	if (p) now += malloc_usable_size(p);
	if (now > most) most = now;
	return p;
}
void *malloc(size_t n) { return add(__libc_malloc(n)); }
void *calloc(size_t k, size_t n) { return add(__libc_calloc(k, n)); }
void *memalign(size_t a, size_t n) { return add(__libc_memalign(a, n)); }
void *aligned_alloc(size_t a, size_t n) { return add(__libc_memalign(a, n)); }
int posix_memalign(void **p, size_t a, size_t n) { return (*p = add(__libc_memalign(a, n))) ? 0 : ENOMEM; }
void *realloc(void *p, size_t n) { if (p) now -= malloc_usable_size(p); return add(__libc_realloc(p, n)); }
void free(void *p) { if (p) now -= malloc_usable_size(p); __libc_free(p); }

static void die(const char *a, const char *b) { fprintf(stderr, "memory: %s %s\n", a, b); exit(1); }
static const library *load(const char *path)
{
	void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
	const library *(*f)(void);
	if (!h) { fprintf(stderr, "memory: skipped: %s\n", dlerror()); return NULL; }
	*(void **)&f = dlsym(h, "library_get");
	const size_t *built_with = dlsym(h, "library_size");
	if (!f) die("no library_get in", path);
	if (!built_with || *built_with != library_size) die("this was built with another library.h, so it has to be built again:", path);
	return f();
}

static uint8_t *data, *packed, *out;
static size_t size, packed_size, room;

/* One call. It runs in a thread, on a stack where one can see afterwards how far down it went. */
typedef struct { const library *lib; const char *mode; int level, done; size_t result; } job;
static void *work(void *p)
{
	enum { PIECE = 65536 };
	job *j = p;
	const library *l = j->lib;
	if (!l) return NULL;
	int compress = j->mode[0] == 'c', pieces = j->mode[1] == 's';
	void *ctx = compress ? l->c_new(j->level, R_RAW, size) : l->d_new(R_RAW);
	if (!ctx) return NULL; /* it doesn't know this format */
	if (compress) j->result = pieces ? l->cs_run(ctx, data, size, PIECE, out, room, PIECE) : l->c_run(ctx, data, size, out, room);
	else j->result = pieces ? l->ds_run(ctx, packed, packed_size, PIECE, out, size, PIECE) : l->d_run(ctx, packed, packed_size, out, size);
	(compress ? l->c_free : l->d_free)(ctx);
	j->done = 1;
	return NULL;
}
static size_t stack_used(job *j)
{
	enum { STACK = 1 << 26, PAINT = 0xA5 };
	static uint8_t *stack;
	pthread_attr_t about;
	pthread_t thread;
	size_t unused = 0;
	if (!stack && posix_memalign((void **)&stack, 4096, STACK)) die("out of memory", "");
	memset(stack, PAINT, STACK);
	pthread_attr_init(&about); pthread_attr_setstack(&about, stack, STACK);
	most = now;
	if (pthread_create(&thread, &about, work, j) || pthread_join(thread, NULL)) die("can't start a thread", "");
	while (stack[unused] == PAINT) unused++;
	return STACK - unused;
}
static void measure(const library *l, const char *mode, int level)
{
	job nothing = { 0 }, j = { l, mode, level, 0, 0 };
	size_t usual = stack_used(&nothing), stack = stack_used(&j), heap = most - now;
	if (!j.done) return;
	if (j.result == R_FAIL || (*mode == 'd' && (j.result != size || memcmp(out, data, size)))) fprintf(stderr, "memory: FAILED: %s %s %d\n", l->name, mode, level);
	else printf("%s\t%s\t%d\t%zu\t%zu\n", l->name, mode, level, heap, stack - usual);
	fflush(stdout);
}

int main(int argc, char **argv)
{
	char *level = argc > 3 ? strrchr(argv[1], ':') : NULL;
	if (!level) die("usage: memory MAKER.so:LEVEL FILE A.so...", "");
	*level++ = 0;
	FILE *f = fopen(argv[2], "rb");
	if (!f || fseek(f, 0, SEEK_END)) die("can't open", argv[2]);
	size = (size_t)ftell(f); rewind(f);
	room = size + size / 4 + 65536;
	data = malloc(size + 64); packed = malloc(room); out = malloc(room);
	if (!data || !packed || !out || fread(data, 1, size, f) != size) die("can't read", argv[2]);
	fclose(f);

	const library *maker = load(argv[1]);
	if (!maker || !maker->c_run) die("no compressor in", argv[1]);
	void *ctx = maker->c_new(atoi(level), R_RAW, size);
	packed_size = maker->c_run(ctx, data, size, packed, room);
	maker->c_free(ctx);
	if (packed_size == R_FAIL) die("can't make a stream with", argv[1]);

	for (int i = 3; i < argc; i++) {
		const library *l = load(argv[i]);
		if (!l || !(l->fmts & 1)) continue;
		if (l->d_run) measure(l, "d", 0);
		if (l->ds_run) measure(l, "ds", 0);
		for (int k = 0; k < l->nlevels; k++) {
			if (l->c_run) measure(l, "c", l->levels[k]);
			if (l->cs_run) measure(l, "cs", l->levels[k]);
		}
	}
	return 0;
}
