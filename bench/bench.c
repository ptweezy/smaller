/* bench.c - times libraries on the same data, in one process and in turns, after checking every output once.
 *
 *   bench -m MODE [OPTION...] -R A.so,B.so,... -- FILE...
 *
 *   -m c|d|cs|ds|k   compress, decompress, both of these in pieces ("streaming"), or checksums
 *   -f raw|zlib|gzip what is around the compressed data (default raw)
 *   -s SIZE,...      cut pieces of these sizes out of every file; 0 is the whole file (default)
 *   -B BYTES         at most so many bytes of pieces per file, taken from all over it
 *   -k IN,OUT        cs, ds: the sizes of the pieces that input and room for output come in (default 65536,65536)
 *   -L NAME=LEVEL,.. the levels to run, by the library's own name (such as isa-l=1,2). One -L per library. Default: all
 *   -S A.so:LEVEL,.. d, ds: who makes the streams
 *   -w DIR           only write these streams to DIR/MAKER-LEVEL/FILE.raw (.zlib, .gz), and FILE beside each
 *   -V A.so,...      decoders that check the compressors' output, too. The judge (judge.h) always does.
 *   -r ROUNDS        how often everything is timed (default 7)
 *   -T SECONDS       about how long all rounds may take together. Slow libraries then get fewer of them.
 *   -t NAME          a name for this machine
 *
 * Prints a line per library, level, stream maker, file and size, with tabs between:
 *   machine mode format library level maker file size pieces bytes compressed-bytes best median rounds
 * The times are nanoseconds for all pieces together. If a result was wrong, they are FAILED, and stderr says why.
 */
#define _GNU_SOURCE
#include "judge.h"
#include <dlfcn.h>
#include <stdio.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#if defined(__x86_64__)
#include <immintrin.h>
#endif
#ifdef __APPLE__
#include <pthread/qos.h>
#endif

enum {
	MAX_LIBS = 64, MAX_RUNS = 512, MAX_ROUNDS = 1000,
	GUARD = 64,		/* bytes behind the output that nobody may write to */
	MIN_ROUNDS = 3		/* also if the time is up */
};
static const double SLOW = 2e8;	/* a pass this long (in ns) counts as a round even when it is the first, checked one */

typedef struct { const uint8_t *data, *packed; size_t packed_size; } piece;
typedef struct { const library *lib; int level; } maker;

/* One library at one level. For checksums, level 0 is CRC-32 and 1 is Adler-32. */
typedef struct {
	const library *lib;
	int level, failed, planned, done;
	void *ctx;
	uint64_t result;	/* everything that the calls of one pass return, added up */
	size_t packed;
	double *times, first;	/* of the timed passes, and of the one in front of them */
} run;

static const char *machine = "", *write_to, *mode = "c";
static int compressing, streaming, sums, fmt = R_RAW, rounds = 7;
static size_t in_piece = 65536, out_piece = 65536, out_cap;
static uint8_t *out, *back;	/* where the libraries write, and where their output is decoded for a check */
static const char *const fmt_names[] = { "raw", "zlib", "gzip" }, *const suffixes[] = { "raw", "zlib", "gz" };

static double now(void)
{
#ifdef __APPLE__
	return (double)clock_gettime_nsec_np(CLOCK_UPTIME_RAW); /* the usual clock only ticks once per microsecond there */
#else
	struct timespec ts;
	clock_gettime(CLOCK_MONOTONIC, &ts);
	return (double)ts.tv_sec * 1e9 + (double)ts.tv_nsec;
#endif
}
static void die(const char *a, const char *b) { fprintf(stderr, "bench: %s %s\n", a, b ? b : ""); exit(1); }
static void *get(size_t n)
{
	void *p;
	if (posix_memalign(&p, 4096, n + 4096)) die("out of memory", NULL);
	return memset(p, 0, n + 4096); /* so that nobody has to wait for the system to hand out pages */
}
static int split(char *s, char **v, int max)
{
	int n = 0;
	for (char *t = strtok(s, ","); t && n < max; t = strtok(NULL, ",")) v[n++] = t;
	return n;
}
static const library *load(const char *path)
{
	void *h = dlopen(path, RTLD_NOW | RTLD_LOCAL);
	const library *(*f)(void);
	if (!h) { fprintf(stderr, "bench: skipped: %s\n", dlerror()); return NULL; }
	*(void **)&f = dlsym(h, "library_get");
	if (!f) die("no library_get in", path);
	return f();
}

/* Some AVX2 code returns with dirty upper halves; that must not slow down whoever comes next. */
#if defined(__x86_64__)
__attribute__((target("avx"))) static void clean_registers(void) { _mm256_zeroupper(); }
#else
static void clean_registers(void) {}
#endif

/* Calls the library for n pieces and adds up what it returns. */
static uint64_t pass(const run *r, const piece *p, size_t n, size_t size)
{
	const library *l = r->lib;
	uint64_t sum = 0;
#define FOR_ALL(CALL) for (size_t i = 0; i < n; i++) sum += (CALL)
	if (sums && r->level) FOR_ALL(l->adler32(1, p[i].data, size));
	else if (sums) FOR_ALL(l->crc32(0, p[i].data, size));
	else if (compressing && streaming) FOR_ALL(l->cs_run(r->ctx, p[i].data, size, in_piece, out, out_cap, out_piece));
	else if (compressing) FOR_ALL(l->c_run(r->ctx, p[i].data, size, out, out_cap));
	else if (streaming) FOR_ALL(l->ds_run(r->ctx, p[i].packed, p[i].packed_size, in_piece, out, size, out_piece));
	else FOR_ALL(l->d_run(r->ctx, p[i].packed, p[i].packed_size, out, size));
	return sum;
}

/* Decoders for -V, beside the judge */
static struct { const library *lib; void *ctx; } check[8];
static int nchecks;

/* Whether a call has returned the right thing. Returns NULL if so, or what is wrong. */
static const char *wrong(const run *r, const piece *p, size_t size, uint64_t result)
{
	static char text[100];
	if (sums) return result == (r->level ? judge_adler32(1, p->data, size) : judge_crc32(0, p->data, size)) ? NULL : "wrong checksum";
	if (result == R_FAIL) return "it reports an error";
	if (!compressing) {
		if (result != size || memcmp(out, p->data, size)) return "wrong output";
		for (int i = 0; i < GUARD; i++) if (out[size + i] != 0xAA) return "it writes behind the end of the output";
		return NULL;
	}
	const char *why = judge(fmt, out, result, p->data, size, NULL);
	for (int i = 0; i < nchecks && !why; i++) {
		if (!check[i].ctx) continue;
		memset(back, 0x55, size);
		if (check[i].lib->d_run(check[i].ctx, out, result, back, size) != size || memcmp(back, p->data, size)) {
			snprintf(text, sizeof text, "%s can't decode it", check[i].lib->name);
			why = text;
		}
		clean_registers();
	}
	return why;
}

/* The first pass, one piece at a time, checks all outputs. */
static void check_all(run *r, const piece *p, size_t n, size_t size, const char *file)
{
	for (size_t i = 0; i < n; i++) {
		if (!sums) memset(out, 0xAA, size + GUARD); /* or a library that does nothing could pass with another one's output */
		double t = now();
		uint64_t result = pass(r, p + i, 1, size);
		r->first += now() - t;
		clean_registers();
		const char *why = wrong(r, p + i, size, result);
		if (why) {
			fprintf(stderr, "bench: FAILED: %s %d, %s, size %zu, piece %zu: %s\n", r->lib->name, r->level, file, size, i, why);
			r->failed = 1;
			return;
		}
		r->result += result;
		r->packed += compressing ? result : p[i].packed_size;
	}
}

/* Gives everyone the same time, but not more than `rounds` rounds: what the fast ones leave over goes to the slow ones.
 * `time` is for all together, 0 = no limit. */
static void plan(run *r, int n, double time)
{
	double each = time / n;
	for (int again = 0; time && again < 20; again++) {
		double used = 0;
		int hungry = 0;
		for (int i = 0; i < n; i++) if (!r[i].failed) {
			used += R_MIN(r[i].first * rounds, each);
			hungry += r[i].first * rounds > each;
		}
		if (!hungry) break;
		each += (time - used) / hungry;
	}
	for (int i = 0; i < n; i++) {
		int slow = r[i].first >= SLOW, least = slow ? 0 : R_MIN(MIN_ROUNDS, rounds);
		double can = time ? each / r[i].first : rounds;
		r[i].planned = can >= rounds ? rounds : can <= least ? least : (int)can;
		if (slow) r[i].times[r[i].done++] = r[i].first;
	}
}

static uint32_t rnd(uint32_t below)
{
	static uint32_t x = 1;
	x ^= x << 13; x ^= x >> 17; x ^= x << 5;
	return x % below;
}

/* One pass over everything. Returns its time. */
static double timed(run *r, const piece *p, size_t n, size_t size)
{
	clean_registers();
	pass(r, p, R_MIN(n / 16, 512), size); /* the others have left their own data in the caches */
	double t = now();
	uint64_t result = pass(r, p, n, size);
	t = now() - t;
	if (result != r->result) {
		fprintf(stderr, "bench: FAILED: %s %d: another result than in the first round\n", r->lib->name, r->level);
		r->failed = 1;
	}
	return t;
}

static void time_all(run *r, int n, const piece *p, size_t np, size_t size, double time)
{
	static int order[MAX_RUNS];
	for (int i = 0; i < n; i++) {
		order[i] = i;
		if (time && np > 1 && r[i].first < SLOW && !r[i].failed) r[i].first = timed(&r[i], p, np, size); /* without a clock call per piece */
	}
	plan(r, n, time);
	for (int round = 0; round < rounds; round++) {
		for (int i = n - 1; i > 0; i--) { int k = (int)rnd((uint32_t)i + 1), t = order[i]; order[i] = order[k]; order[k] = t; }
		for (int i = 0; i < n; i++) {
			run *q = &r[order[i]];
			/* who gets fewer rounds than the others has them spread over the whole time */
			if (!q->failed && (round + 1) * q->planned / rounds > round * q->planned / rounds) q->times[q->done++] = timed(q, p, np, size);
		}
	}
	clean_registers();
}

static int by_value(const void *a, const void *b) { double x = *(const double *)a, y = *(const double *)b; return (x > y) - (x < y); }

/* The levels to run: those given with -L, or all */
static int levels(const library *l, char *const *wanted, int n, int *v)
{
	int count = 0;
	size_t len = strlen(l->name);
	for (int i = 0; i < n; i++) {
		if (strncmp(wanted[i], l->name, len) || wanted[i][len] != '=') continue;
		for (char *s = wanted[i] + len + 1; *s && count < 32; s += *s == ',') v[count++] = (int)strtol(s, &s, 10);
		return count;
	}
	for (; count < l->nlevels && count < 32; count++) v[count] = l->levels[count];
	return count;
}

static void save(const char *path, const void *p, size_t n)
{
	FILE *f = fopen(path, "wb");
	if (!f || fwrite(p, 1, n, f) != n || fclose(f)) die("can't write", path);
}
static void write_stream(const maker *m, const char *path, const char *file, size_t size, const piece *p)
{
	char to[4096];
	mkdir(write_to, 0777);
	int n = snprintf(to, sizeof to, "%s/%s-%d", write_to, m->lib->name, m->level);
	mkdir(to, 0777);
	n += snprintf(to + n, sizeof to - (size_t)n, "/%s", file);
	unlink(to);
	if (link(path, to)) save(to, p->data, size); /* a copy only if it is on another disk */
	snprintf(to + n, sizeof to - (size_t)n, ".%s", suffixes[fmt]);
	save(to, p->packed, p->packed_size);
}

int main(int argc, char **argv)
{
	char *lib_paths[MAX_LIBS], *maker_paths[MAX_LIBS], *check_paths[8], *wanted[MAX_LIBS], *sizes[64] = { "0" };
	const library *libs[MAX_LIBS];
	maker makers[MAX_LIBS] = { { 0 } };
	int nlibs = 0, nmakers = 0, nwanted = 0, nsizes = 1, o;
	size_t budget = 0;
	double seconds = 0, spent = 0;
	static run r[MAX_RUNS];

	while ((o = getopt(argc, argv, "m:f:s:B:k:L:S:w:V:r:T:t:R:")) != -1) switch (o) {
	case 'm': mode = optarg; break;
	case 'f': for (fmt = 2; fmt >= 0 && strcmp(optarg, fmt_names[fmt]); fmt--) {} if (fmt < 0) die("no such format:", optarg); break;
	case 's': nsizes = split(optarg, sizes, 64); break;
	case 'B': budget = strtoull(optarg, NULL, 0); break;
	case 'k': if (sscanf(optarg, "%zu,%zu", &in_piece, &out_piece) != 2 || !in_piece || !out_piece) die("-k needs two sizes, not", optarg); break;
	case 'L': if (nwanted == MAX_LIBS) die("too many -L", NULL); wanted[nwanted++] = optarg; break;
	case 'S': nmakers = split(optarg, maker_paths, MAX_LIBS); break;
	case 'w': write_to = optarg; break;
	case 'V': nchecks = split(optarg, check_paths, 8); break;
	case 'r': rounds = atoi(optarg); if (rounds < 1 || rounds > MAX_ROUNDS) die("bad number of rounds:", optarg); break;
	case 'T': seconds = atof(optarg); break;
	case 't': machine = optarg; break;
	case 'R': nlibs = split(optarg, lib_paths, MAX_LIBS); break;
	default: return 2;
	}
	if (strcmp(mode, "c") && strcmp(mode, "cs") && strcmp(mode, "d") && strcmp(mode, "ds") && strcmp(mode, "k")) die("no such mode:", mode);
	compressing = *mode == 'c'; streaming = mode[1] == 's'; sums = *mode == 'k';
#ifdef __APPLE__
	pthread_set_qos_class_self_np(QOS_CLASS_USER_INTERACTIVE, 0); /* the fast cores */
#endif
	{ int k = 0; for (int i = 0; i < nlibs; i++) if ((libs[k] = load(lib_paths[i]))) k++; nlibs = k; }
	{ int k = 0; for (int i = 0; i < nchecks; i++) if ((check[k].lib = load(check_paths[i]))) k++; nchecks = k; }
	for (int i = 0; i < nmakers; i++) {
		char *colon = strrchr(maker_paths[i], ':');
		if (!colon) die("-S needs a level, as in zlib.so:6, not", maker_paths[i]);
		*colon = 0;
		makers[i] = (maker){ load(maker_paths[i]), atoi(colon + 1) };
		if (!makers[i].lib || !makers[i].lib->c_run) die("no compressor in", maker_paths[i]);
	}
	if (compressing || sums) { nmakers = 1; makers[0].lib = NULL; }
	else if (!nmakers) die("d and ds need somebody who makes the streams: -S", NULL);
	if (write_to) { nlibs = 0; nsizes = 1; sizes[0] = "0"; }
	else if (!nlibs) die("there is nothing to time: -R", NULL);

	for (int f = optind; f < argc; f++) {
		FILE *fp = fopen(argv[f], "rb");
		if (!fp) die("can't open", argv[f]);
		fseek(fp, 0, SEEK_END);
		size_t file_size = (size_t)ftell(fp);
		rewind(fp);
		uint8_t *data = get(file_size);
		if (fread(data, 1, file_size, fp) != file_size) die("can't read", argv[f]);
		fclose(fp);
		const char *file = strrchr(argv[f], '/') ? strrchr(argv[f], '/') + 1 : argv[f];
		out_cap = file_size + file_size / 4 + 65536;
		out = get(out_cap); back = get(file_size);

		for (int s = 0; s < nsizes; s++) {
			size_t listed = strtoull(sizes[s], NULL, 0), size = listed ? listed : file_size;
			if (size > file_size) continue;
			size_t np = size ? file_size / size : 1;
			if (budget && np * size > budget) np = budget / size;
			np = np ? np : 1;
			size_t total = np * size, step = np > 1 ? (file_size - size) / (np - 1) : 0;
			piece *p = get(np * sizeof *p);
			for (size_t i = 0; i < np; i++) p[i].data = data + i * step;

			for (int m = 0; m < nmakers; m++) {
				const maker *by = &makers[m];
				uint8_t *streams = NULL;
				if (by->lib) {
					void *ctx = by->lib->c_new(by->level, fmt, size);
					size_t cap = total + total / 4 + np * 512 + 65536, at = 0;
					if (!ctx) die("can't make streams in this format or with this level:", by->lib->name);
					streams = get(cap);
					for (size_t i = 0; i < np; i++) {
						size_t k = by->lib->c_run(ctx, p[i].data, size, streams + at, cap - at);
						const char *why = k == R_FAIL ? "it reports an error" : judge(fmt, streams + at, k, p[i].data, size, NULL);
						if (why) { fprintf(stderr, "bench: can't use the streams of %s %d, %s, size %zu, piece %zu: %s\n", by->lib->name, by->level, file, size, i, why); return 1; }
						p[i].packed = streams + at; p[i].packed_size = k;
						at += k;
					}
					by->lib->c_free(ctx);
					clean_registers();
					if (write_to) write_stream(by, argv[f], file, size, p);
				}

				int n = 0;
				for (int i = 0; i < nlibs; i++) {
					const library *l = libs[i];
					int v[32] = { by->level }, nv = 1;
					if (sums) { nv = 0; if (l->crc32) v[nv++] = 0; if (l->adler32) v[nv++] = 1; }
					else if (!(l->fmts >> fmt & 1) || (compressing ? streaming ? !l->cs_run : !l->c_run : streaming ? !l->ds_run : !l->d_run)) continue;
					else if (compressing) nv = levels(l, wanted, nwanted, v);
					for (int k = 0; k < nv; k++) {
						void *ctx = sums ? NULL : compressing ? l->c_new(v[k], fmt, size) : l->d_new(fmt);
						if (!sums && !ctx) { if (f == optind) fprintf(stderr, "bench: skipped: %s %d in this format\n", l->name, v[k]); continue; }
						if (n == MAX_RUNS) die("too many libraries and levels", NULL);
						r[n++] = (run){ .lib = l, .level = v[k], .ctx = ctx, .times = get((size_t)(rounds + 1) * sizeof(double)) };
					}
				}

				for (int i = 0; i < nchecks; i++) check[i].ctx = compressing && check[i].lib->d_run && check[i].lib->fmts >> fmt & 1 ? check[i].lib->d_new(fmt) : NULL;
				for (int i = 0; i < n; i++) check_all(&r[i], p, np, size, file);
				for (int i = 0; i < nchecks; i++) if (check[i].ctx) check[i].lib->d_free(check[i].ctx);

				/* a fair part of the time that is left */
				int groups = ((argc - f) * nsizes - s) * nmakers - m;
				double start = now(), left = seconds * 1e9 - spent;
				time_all(r, n, p, np, size, seconds ? (left > 1 ? left : 1) / groups : 0);
				spent += now() - start;

				for (int i = 0; i < n; i++) {
					run *q = &r[i];
					printf("%s\t%s\t%s\t%s\t%d\t%s\t%s\t%zu\t%zu\t%zu\t%zu\t", machine, mode, fmt_names[fmt], q->lib->name, q->level, by->lib ? by->lib->name : "-", file, listed, np, total, q->packed);
					qsort(q->times, (size_t)q->done, sizeof(double), by_value);
					if (q->failed) printf("FAILED\t-\t0\n");
					else printf("%.0f\t%.0f\t%d\n", q->times[0], q->times[q->done / 2], q->done);
					if (q->ctx) (compressing ? q->lib->c_free : q->lib->d_free)(q->ctx);
					free(q->times);
				}
				fflush(stdout);
				free(streams);
			}
			free(p);
		}
		free(data); free(out); free(back);
	}
	return 0;
}
