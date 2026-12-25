/* What is in a DEFLATE stream, per file and level: the numbers every speed limit follows from. */
#include "tokens.h"
#include "zlib.h"
int main(int c, char **v) {
	int level = atoi(v[1]); double S[24] = { 0 };
	printf("%-10s %6s %6s | %6s %6s | %6s %6s %6s | %6s %6s %6s %6s | %6s %6s %6s | %6s %6s\n", "file", "ratio", "bit/tk", "lit%tk", "B/tok", "litrun", "seqs/K", "mlen", "o<8%", "o<16%", "o<32%", "o<64%", "l>16%", "l>32%", "l>64%", "B/blk", "litbits");
	for (int f = 2; f <= c; f++) {
		double s[24] = { 0 };
		if (f < c) {
			size_t n; uint8_t *d = T_load(v[f], &n), *z = calloc(n + n / 8 + 4096, 1); toks T; z_stream zs = { 0 };
			deflateInit2(&zs, level, 8, -15, 8, 0); zs.next_in = d; zs.avail_in = (unsigned)n; zs.next_out = z; zs.avail_out = (unsigned)(n + n / 8 + 4000); deflate(&zs, Z_FINISH); size_t zn = zs.total_out; deflateEnd(&zs);
			if (T_inflate(z, zn, &T) || T.outlen != n) { printf("%s: bad\n", v[f]); return 1; }
			size_t p = 0; int prevlit = 0;
			for (size_t i = 0; i < T.nt; i++) { tok *t = &T.t[i]; size_t e = i + 1 < T.nt ? T.t[i + 1].bitpos : zn * 8; if (t->len == 1) { s[13]++; prevlit = 0; continue; } s[0]++; if (!t->len) { s[1]++; s[14] += (double)(e - t->bitpos); if (!prevlit) s[2]++; prevlit = 1; p++; } else { if (!prevlit) s[15]++; prevlit = 0; s[3]++; s[4] += t->len; s[5] += t->dist < 8; s[6] += t->dist < 16; s[7] += t->dist < 32; s[8] += t->dist < 64; s[9] += t->len > 16; s[10] += t->len > 32; s[11] += t->len > 64; p += t->len; } }
			s[12] = (double)n; s[16] = (double)zn; free(d); free(z); free(T.t); free(T.b); for (int i = 0; i < 24; i++) S[i] += s[i];
		} else memcpy(s, S, sizeof s);
		const char *nm = f < c ? (strrchr(v[f], '/') ? strrchr(v[f], '/') + 1 : v[f]) : "ALL";
		printf("%-10.10s %6.3f %6.2f | %6.1f %6.2f | %6.2f %6.1f %6.2f | %6.1f %6.1f %6.1f %6.1f | %6.1f %6.1f %6.1f | %6.0f %6.2f\n", nm, s[12] / s[16], s[16] * 8 / s[0], 100 * s[1] / s[0], s[12] / s[0], s[1] / s[2], 1024 * s[3] / s[12], s[4] / s[3], 100 * s[5] / s[3], 100 * s[6] / s[3], 100 * s[7] / s[3], 100 * s[8] / s[3], 100 * s[9] / s[3], 100 * s[10] / s[3], 100 * s[11] / s[3], s[12] / s[13], s[14] / s[1]);
	}
	return 0;
}
