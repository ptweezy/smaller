/* matchstat LEVEL FILE A.so B.so...: compress FILE with every library and show what its literals and matches cost in bits */
#include "tokens.h"
#include "../bench/library.h"
#include <dlfcn.h>
int main(int c, char **v) {
	size_t n; uint8_t *d = T_load(v[2], &n), *z = calloc(n + n / 4 + 4096, 1);
	printf("%-16s %8s | %7s %5s | %7s %6s %6s | matches by length: count, mean offset bits, bits per match\n", "", "bytes", "lits", "bits", "matches", "len", "bits");
	for (int a = 3; a < c; a++) {
		void *h = dlopen(v[a], RTLD_NOW); if (!h) { puts(dlerror()); continue; } const library *r = ((const library *(*)(void))dlsym(h, "library_get"))(); void *x = r->c_new(atoi(v[1]), R_RAW, n); size_t zn = r->c_run(x, d, n, z, n + n / 4 + 4000); toks T; if (T_inflate(z, zn, &T) || T.outlen != n) { puts("bad"); continue; }
		double nl = 0, bl = 0, nm = 0, bm = 0, lm = 0, k[8] = { 0 }, o[8] = { 0 }, b[8] = { 0 }; static const int lim[] = { 3, 4, 5, 6, 8, 16, 32, 258 };
		for (size_t i = 0; i + 1 < T.nt; i++) { tok *t = &T.t[i]; double e = T.t[i + 1].bitpos - t->bitpos; if (t->len == 1) continue; if (!t->len) { nl++; bl += e; continue; } if (T.t[i + 1].len == 1) { } nm++; bm += e; lm += t->len; int q = 0; while (t->len > lim[q]) q++; k[q]++; b[q] += e; int s = 0; while (t->dist >> s > 1) s++; o[q] += s; }
		printf("%-16s %8zu | %7.0f %5.2f | %7.0f %6.2f %6.2f |", r->name, zn, nl, bl / nl, nm, lm / nm, bm / nm); for (int q = 0; q < 8; q++) printf(" %s%d: %.0f %.1f %.1f", q > 3 ? "<=" : "", lim[q], k[q], k[q] ? o[q] / k[q] : 0, k[q] ? b[q] / k[q] : 0); puts("");
	}
	return 0;
}
