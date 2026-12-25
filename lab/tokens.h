/* A small, slow, checked inflate that turns a raw DEFLATE stream into tokens.
 * Only for the experiments in lab/. */
#ifndef TOKENS_H
#define TOKENS_H
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
typedef struct { uint16_t len, dist; uint32_t bitpos; } tok;	/* len 0 = literal in dist; dist 0 with len 1 = end of block */
typedef struct { size_t tok0, ntok, hdr_bit, data_bit, end_bit; int type; uint8_t ll[288], dl[32]; } blk;
typedef struct { tok *t; size_t nt, ct; blk *b; size_t nb, cb; size_t outlen; } toks;
static const uint16_t T_lbase[] = { 3,4,5,6,7,8,9,10,11,13,15,17,19,23,27,31,35,43,51,59,67,83,99,115,131,163,195,227,258 };
static const uint8_t T_lext[] = { 0,0,0,0,0,0,0,0,1,1,1,1,2,2,2,2,3,3,3,3,4,4,4,4,5,5,5,5,0 };
static const uint16_t T_dbase[] = { 1,2,3,4,5,7,9,13,17,25,33,49,65,97,129,193,257,385,513,769,1025,1537,2049,3073,4097,6145,8193,12289,16385,24577 };
static const uint8_t T_dext[] = { 0,0,0,0,1,1,2,2,3,3,4,4,5,5,6,6,7,7,8,8,9,9,10,10,11,11,12,12,13,13 };
static inline uint32_t T_bits(const uint8_t *p, size_t b, int n) { uint64_t v; memcpy(&v, p + (b >> 3), 8); return (uint32_t)(v >> (b & 7)) & ((1u << n) - 1); }
typedef struct { uint16_t sym[1 << 15]; uint8_t len[1 << 15]; } T_dec;
static void T_build(T_dec *d, const uint8_t *l, int n) {
	unsigned cnt[16] = { 0 }, next[16], c = 0; memset(d, 0, sizeof *d);
	for (int i = 0; i < n; i++) cnt[l[i]]++;
	cnt[0] = 0;
	for (int i = 1; i < 16; i++) { c = (c + cnt[i - 1]) << 1; next[i] = c; }
	for (int i = 0; i < n; i++) if (l[i]) { unsigned v = next[l[i]]++, r = 0; for (int k = 0; k < l[i]; k++) r |= (v >> k & 1) << (l[i] - 1 - k); for (unsigned x = r; x < 1 << 15; x += 1u << l[i]) { d->sym[x] = (uint16_t)i; d->len[x] = l[i]; } }
}
static int T_inflate(const uint8_t *in, size_t n, toks *T) {
	static T_dec L, D, P; size_t b = 0, nbits = n * 8; int fin; memset(T, 0, sizeof *T);
#define PUSH(x) do { if (T->nt == T->ct) { T->ct = T->ct ? T->ct * 2 : 1 << 16; T->t = realloc(T->t, T->ct * sizeof(tok)); } T->t[T->nt++] = (x); } while (0)
	do {
		if (T->nb == T->cb) { T->cb = T->cb ? T->cb * 2 : 64; T->b = realloc(T->b, T->cb * sizeof(blk)); }
		blk *B = &T->b[T->nb++]; memset(B, 0, sizeof *B); B->hdr_bit = b; B->tok0 = T->nt;
		fin = (int)T_bits(in, b, 1); B->type = (int)T_bits(in, b + 1, 2); b += 3;
		if (B->type == 0) { size_t k; b = (b + 7) & ~(size_t)7; k = T_bits(in, b, 16); b += 32; B->data_bit = b; for (size_t i = 0; i < k; i++) { PUSH(((tok){ 0, in[b >> 3], (uint32_t)b })); b += 8; } T->outlen += k; B->ntok = T->nt - B->tok0; B->end_bit = b; continue; }
		if (B->type == 1) { for (int i = 0; i < 288; i++) B->ll[i] = i < 144 ? 8 : i < 256 ? 9 : i < 280 ? 7 : 8; memset(B->dl, 5, 32); }
		else {
			static const uint8_t ord[] = { 16,17,18,0,8,7,9,6,10,5,11,4,12,3,13,2,14,1,15 }; uint8_t cl[19] = { 0 }, all[320 + 140]; int hl = (int)T_bits(in, b, 5) + 257, hd = (int)T_bits(in, b + 5, 5) + 1, hc = (int)T_bits(in, b + 10, 4) + 4, i; b += 14;
			for (i = 0; i < hc; i++, b += 3) cl[ord[i]] = (uint8_t)T_bits(in, b, 3);
			T_build(&P, cl, 19);
			for (i = 0; i < hl + hd;) { unsigned x = T_bits(in, b, 15), s = P.sym[x], r = 1, v = s; b += P.len[x]; if (!P.len[x]) return -1; if (s == 16) { v = all[i - 1]; r = 3 + T_bits(in, b, 2); b += 2; } else if (s == 17) { v = 0; r = 3 + T_bits(in, b, 3); b += 3; } else if (s == 18) { v = 0; r = 11 + T_bits(in, b, 7); b += 7; } while (r--) all[i++] = (uint8_t)v; }
			memcpy(B->ll, all, (size_t)hl); memcpy(B->dl, all + hl, (size_t)hd);
		}
		B->data_bit = b; T_build(&L, B->ll, 288); T_build(&D, B->dl, 32);
		for (;;) {
			size_t b0 = b; unsigned x = T_bits(in, b, 15), s = L.sym[x]; if (!L.len[x] || b > nbits) return -2; b += L.len[x];
			if (s < 256) { PUSH(((tok){ 0, (uint16_t)s, (uint32_t)b0 })); T->outlen++; }
			else if (s == 256) { PUSH(((tok){ 1, 0, (uint32_t)b0 })); break; }
			else { unsigned l, ds, dd; s -= 257; l = T_lbase[s] + T_bits(in, b, T_lext[s]); b += T_lext[s]; x = T_bits(in, b, 15); ds = D.sym[x]; b += D.len[x]; dd = T_dbase[ds] + T_bits(in, b, T_dext[ds]); b += T_dext[ds]; PUSH(((tok){ (uint16_t)l, (uint16_t)dd, (uint32_t)b0 })); T->outlen += l; }
		}
		B->ntok = T->nt - B->tok0; B->end_bit = b;
	} while (!fin);
	return 0;
}
static uint8_t *T_load(const char *f, size_t *n) { FILE *p = fopen(f, "rb"); uint8_t *d; if (!p) { perror(f); exit(1); } fseek(p, 0, SEEK_END); *n = (size_t)ftell(p); rewind(p); d = aligned_alloc(4096, (*n + 65536 + 4095) & ~(size_t)4095); memset(d + *n, 0, 4096); if (fread(d, 1, *n, p) != *n) exit(1); fclose(p); return d; }
#endif
