/* scan.c - times crc32 and adler32 of several libraries for many lengths, in turns, in one process
 *   scan OUT.tsv ROUNDS LIB[,LIB...] JOB...
 *   JOB  SUM:MODE:LO:HI:STEP   SUM is crc or adler
 *        MODE  same   calls with the same length that don't depend on each other
 *              chain  each call goes on from the checksum of the one before
 *              mixed  lengths at random between LO and HI (one line), independent
 *              mixch  the same, each call goes on from the one before
 *        STEP  > 0 adds, < 0 multiplies by that
 * Prints SUM MODE LEN LIB ns-per-call (the best of all rounds) and the median. All results are compared with a plain
 * table-driven CRC or the definition of Adler-32 first. */
#define _GNU_SOURCE
#include "library.h"
#include <dlfcn.h>
#include <stdio.h>
#include <time.h>
#ifdef __APPLE__
#include <pthread/qos.h>
#include <pthread.h>
#endif

typedef uint32_t (*sum_fn)(uint32_t, const uint8_t *, size_t);
enum { MAXLIB = 32, WINDOW = 1 << 14, OFFS = 256, MIX = 4096 };
static uint8_t *buf;
static size_t bufsize = (64 << 20) + 65536;
static uint32_t off[OFFS];
static uint16_t mix[MIX];

static double now(void)
{
#ifdef __APPLE__
	return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
#else
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
#endif
}
static uint64_t seed = 88172645463325252ull;
static uint64_t rnd(void) { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; return seed; }
static uint32_t judge_crc(uint32_t c, const uint8_t *p, size_t n)
{
	static uint32_t t[256];
	if (!t[1]) for (uint32_t i = 0; i < 256; i++) { uint32_t v = i; for (int k = 0; k < 8; k++) v = v >> 1 ^ (v & 1) * 0xedb88320u; t[i] = v; }
	c = ~c;
	while (n--) c = c >> 8 ^ t[(c ^ *p++) & 255];
	return ~c;
}
static uint32_t judge_adler(uint32_t s, const uint8_t *p, size_t n)
{
	uint32_t a = s & 0xffff, b = s >> 16;
	while (n--) { a = (a + *p++) % 65521; b = (b + a) % 65521; }
	return b << 16 | a;
}
static volatile uint32_t sink;

/* the loops are the same for everybody */
__attribute__((noinline)) static double same(sum_fn f, uint32_t init, size_t len, size_t calls, size_t mask)
{
	uint32_t s = 0;
	double t = now();
	for (size_t i = 0; i < calls; i++) s += f(init, buf + (off[i & (OFFS - 1)] & mask), len);
	t = now() - t;
	sink = s;
	return t / (double)calls;
}
__attribute__((noinline)) static double chain(sum_fn f, uint32_t init, size_t len, size_t calls, size_t mask)
{
	uint32_t s = init;
	double t = now();
	for (size_t i = 0; i < calls; i++) s = f(s, buf + (off[i & (OFFS - 1)] & mask), len);
	t = now() - t;
	sink = s;
	return t / (double)calls;
}
__attribute__((noinline)) static double mixed(sum_fn f, uint32_t init, int chained)
{
	uint32_t s = init;
	double t = now();
	if (chained) for (size_t i = 0; i < MIX; i++) s = f(s, buf + off[i & (OFFS - 1)], mix[i]);
	else for (size_t i = 0; i < MIX; i++) s += f(init, buf + off[i & (OFFS - 1)], mix[i]);
	t = now() - t;
	sink = s;
	return t / MIX;
}
static int cmp(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }

int main(int argc, char **argv)
{
	const library *lib[MAXLIB];
	const char *name[MAXLIB];
	int n = 0;
	if (argc < 5) return 2;
#ifdef __APPLE__
	pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0);
#endif
	FILE *out = fopen(argv[1], "w");
	int rounds = atoi(argv[2]);
	for (char *s = strtok(argv[3], ","); s && n < MAXLIB; s = strtok(NULL, ",")) {
		void *h = dlopen(s, RTLD_NOW | RTLD_LOCAL);
		if (!h) { fprintf(stderr, "skipped: %s\n", dlerror()); continue; }
		const library *(*g)(void);
		*(void **)&g = dlsym(h, "library_get");
		if (!g || !g()) { fprintf(stderr, "skipped: %s\n", s); continue; }
		lib[n] = g();
		/* the name is that of the file, with its folder for those of others */
		char *base = strdup(s), *dot = strrchr(base, '.');
		if (dot) *dot = 0;
		char *slash = strrchr(base, '/'), *from = slash ? slash + 1 : base;
		if (slash) { /* gcc/NAME and clang/NAME */
			*slash = 0;
			char *up = strrchr(base, '/');
			up = up ? up + 1 : base;
			*slash = '/';
			if (!strncmp(up, "gcc", 3) || !strncmp(up, "clang", 5)) from = up;
		}
		name[n++] = from;
	}
	if (posix_memalign((void **)&buf, 65536, bufsize)) return 1;
	for (size_t i = 0; i < bufsize; i += 8) { uint64_t v = rnd(); memcpy(buf + i, &v, 8); }
	for (int i = 0; i < OFFS; i++) off[i] = (uint32_t)(rnd() % WINDOW);
	double *all = malloc(sizeof(double) * (size_t)rounds * MAXLIB);
	for (int j = 4; j < argc; j++) {
		char what[16], mode[16];
		long lo, hi, step;
		if (sscanf(argv[j], "%15[^:]:%15[^:]:%ld:%ld:%ld", what, mode, &lo, &hi, &step) != 5) { fprintf(stderr, "bad job %s\n", argv[j]); return 2; }
		int adler = what[0] == 'a', ismix = mode[0] == 'm', ch = !strcmp(mode, "chain") || !strcmp(mode, "mixch");
		uint32_t init = adler ? 1 : 0;
		for (long len = lo; len <= hi; len = step > 0 ? len + step : len * -step) {
			sum_fn f[MAXLIB];
			size_t calls = 0;
			for (int i = 0; i < n; i++) {
				f[i] = adler ? lib[i]->adler32 : lib[i]->crc32;
				if (!f[i]) continue;
				size_t c = ismix ? (size_t)hi : (size_t)len;
				/* one of them can't go on from another checksum */
				uint32_t v = ch ? 0x12345678u % 65521u | 0x00770000u : init;
				uint32_t want = adler ? judge_adler(v, buf + 5, c) : judge_crc(v, buf + 5, c);
				if (f[i](v, buf + 5, c) != want) { if (len == lo) fprintf(stderr, "left out: %s %s %s\n", name[i], what, mode); f[i] = 0; }
			}
			size_t mask = len > 60 << 20 ? 0 : ~(size_t)0;
			if (!ismix) {
				/* about 12 us per measurement, as the first library takes, at least one call */
				double t = 1e9;
				for (int k = 0; k < 3; k++) { double x = same(f[0], init, (size_t)len, 64, mask); if (x < t) t = x; }
				calls = (size_t)(12000 / (t < 0.5 ? 0.5 : t));
				calls = calls < 1 ? 1 : calls;
				if (len <= 4096 && calls < 64) calls = 64;
			}
			for (int r = 0; r < rounds; r++) {
				int order[MAXLIB];
				for (int i = 0; i < n; i++) order[i] = i;
				for (int i = n - 1; i > 0; i--) { int k = (int)(rnd() % (unsigned)(i + 1)), t = order[i]; order[i] = order[k]; order[k] = t; }
				if (ismix) for (int i = 0; i < MIX; i++) mix[i] = (uint16_t)(lo + (long)(rnd() % (uint64_t)(hi - lo + 1)));
				for (int q = 0; q < n; q++) {
					int i = order[q];
					if (!f[i]) continue;
					double t;
					if (ismix) t = mixed(f[i], init, ch);
					else if (ch) { chain(f[i], init, (size_t)len, calls / 16 + 1, mask); t = chain(f[i], init, (size_t)len, calls, mask); }
					else { same(f[i], init, (size_t)len, calls / 16 + 1, mask); t = same(f[i], init, (size_t)len, calls, mask); }
					all[i * rounds + r] = t;
				}
			}
			for (int i = 0; i < n; i++) if (f[i]) {
				qsort(all + i * rounds, (size_t)rounds, sizeof *all, cmp);
				fprintf(out, "%s\t%s\t%ld\t%s\t%.3f\t%.3f\n", what, mode, ismix ? hi : len, name[i], all[i * rounds], all[i * rounds + rounds / 2]);
			}
			if (ismix) break;
		}
		fflush(out);
	}
	fclose(out);
	return 0;
}
