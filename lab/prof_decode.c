/* for the register names in ucontext.h */
#define _GNU_SOURCE
/* Where the decoder's time goes. Build with lab/prof.sh; prof_decode LEVEL FILES... decodes zlib streams of each file,
 * all files in turn (so that the branch predictor doesn't learn one by heart), and reports the best round of each.
 * With RAW=DIR in the environment, the raw deflate streams are read from there instead; CPU=MASK pretends to have
 * only these CPU features (see src/cpu.h, bit 0 always set). */
#include "../src/common.h"
#include "prof.h"
#include "cyc.h"
#include <stdio.h>
#if defined(__linux__) && defined(__x86_64__)
#define SAMPLING 1
#include <signal.h>
#include <sys/time.h>
#include <ucontext.h>
static uint64_t rips[1 << 20]; static volatile unsigned nrips;
static void on_tick(int sig, siginfo_t *si, void *c) { (void)sig; (void)si; if (nrips < 1 << 20) rips[nrips++] = (uint64_t)((ucontext_t *)c)->uc_mcontext.gregs[REG_RIP]; }
#endif
#include <zlib.h>
struct prof prof;
typedef struct { u8 *in, *c, *o; size_t n, cn; struct prof best; double bt; const char *name; } fil;
int main(int argc, char **argv) {
	int lev = atoi(argv[1]), nf = argc - 2, rounds = getenv("ROUNDS") ? atoi(getenv("ROUNDS")) : 25; zmash_decompressor *d = zmash_decompressor_new(); fil *F = calloc(nf, sizeof *F);
	extern u32 zmash_cpu_features; if (getenv("CPU")) zmash_cpu_features = strtoul(getenv("CPU"), 0, 0) | 1;
	double ghz = core_ghz(); uint64_t a = PROF_TICK(); double t0 = ns_now(); while (ns_now() - t0 < 2e7); double tsc = (PROF_TICK() - a) / (ns_now() - t0), f = ghz / tsc;
	for (int k = 0; k < nf; k++) {
		FILE *fp = fopen(argv[k + 2], "rb"); fseek(fp, 0, SEEK_END); size_t n = ftell(fp); rewind(fp); u8 *in = malloc(n), *c = malloc(n * 2 + 1000), *o = malloc(n + 1); if (fread(in, 1, n, fp) != n) return 1; fclose(fp);
		if (getenv("RAW")) { char nm[500]; snprintf(nm, 500, "%s/%s", getenv("RAW"), strrchr(argv[k + 2], '/') + 1); fp = fopen(nm, "rb"); F[k].cn = fread(c, 1, n * 2 + 1000, fp); fclose(fp); }
		else { z_stream z = {0}; deflateInit2(&z, lev, 8, -15, 8, 0); z.next_in = in; z.avail_in = n; z.next_out = c; z.avail_out = n * 2 + 1000; deflate(&z, Z_FINISH); F[k].cn = z.total_out; deflateEnd(&z); }
		F[k].in = in; F[k].c = c; F[k].o = o; F[k].n = n; F[k].bt = 1e18; F[k].name = strrchr(argv[k + 2], '/') + 1;
	}
	for (int r = 0; r < rounds; r++) for (int k = 0; k < nf; k++) { fil *p = F + k; size_t m; uint64_t t = PROF_TICK(); memset(&prof, 0, sizeof prof); if (zmash_decompress(d, ZMASH_RAW, p->c, p->cn, p->o, p->n, NULL, &m)) return printf("%s: failed\n", p->name), 1; prof.total = PROF_TICK() - t; if (prof.total < p->bt) { p->bt = prof.total; p->best = prof; } if (!r && (m != p->n || memcmp(p->o, p->in, m))) return printf("%s: wrong\n", p->name), 1; }
#if SAMPLING
	/* SAMPLE=FILE SECONDS=n: writes the addresses that a timer finds the decoder at, for lab/prof.sh -s */
	if (getenv("SAMPLE")) {
		struct sigaction sa = { 0 }; sa.sa_sigaction = on_tick; sa.sa_flags = SA_SIGINFO | SA_RESTART; sigaction(SIGPROF, &sa, 0);
		struct itimerval it = { { 0, 1000 }, { 0, 1000 } }; setitimer(ITIMER_PROF, &it, 0); double end = ns_now() + 1e9 * atof(getenv("SECONDS_") ? getenv("SECONDS_") : "8"); size_t m;
		while (ns_now() < end) for (int k = 0; k < nf; k++) zmash_decompress(d, ZMASH_RAW, F[k].c, F[k].cn, F[k].o, F[k].n, NULL, &m);
		struct itimerval off = { 0 }; setitimer(ITIMER_PROF, &off, 0); FILE *fp = fopen(getenv("SAMPLE"), "w"); for (unsigned i = 0; i < nrips; i++) fprintf(fp, "%llx\n", (unsigned long long)rips[i]); fclose(fp); return 0;
	}
#endif
	struct prof sum; memset(&sum, 0, sizeof sum); size_t sn = 0;
	printf("%-9s %6s %6s | cycles per KB: %5s %5s %5s %5s %5s %5s %5s %5s | %6s %6s %6s %6s %6s %6s | %6s %6s %6s %6s %6s %6s\n", "file", "MB/s", "c/KB", "table", "head", "scan", "lanes", "meet", "replay", "single", "other", "c/step", "useful", "c/rec", "c/meet", "c/tab", "B/rec", "blocks", "rounds", "segm.", "failed", "slow", "fixes");
	for (int k = 0; k <= nf; k++) {
		if (k < nf) { uint64_t x[sizeof sum / 8], y[sizeof sum / 8]; memcpy(x, &sum, sizeof sum); memcpy(y, &F[k].best, sizeof sum); for (size_t i = 0; i < sizeof sum / 8; i++) x[i] += y[i]; memcpy(&sum, x, sizeof sum); sn += F[k].n; }
		struct prof p = k < nf ? F[k].best : sum; size_t n = k < nf ? F[k].n : sn; double kb = n / 1024.0 / f, T = p.total;
		printf("%-9.9s %6.0f %6.0f |                %5.0f %5.0f %5.0f %5.0f %5.0f %5.0f %5.0f %5.0f | %6.2f %5.1f%% %6.2f %6.0f %6.0f %6.2f | %6ld %6ld %6ld %6ld %6ld %6ld\n", k < nf ? F[k].name : "ALL", n / (T / tsc) * 1e3, T / kb, p.tables / kb, p.header / kb, p.scan / kb, p.lanes / kb, p.meet / kb, p.replay / kb, p.single / kb,
			(T - p.tables - p.header - p.scan - p.lanes - p.meet - p.replay - p.single) / kb, p.lanes * f / p.steps, 100.0 * p.useful / p.steps, p.replay * f / p.useful, p.meet * f / (p.meets + 1), p.tables * f / p.blocks, (double)(n - p.single_out) / p.useful, p.blocks, p.rounds, p.segments, p.failed, p.slow, p.fixes);
	}
}
