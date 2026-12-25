/* Decode tables shared by the decoder experiments.
 * L entry: [5:0] bits used incl. length extra, [7:6] literals, [15:8] lit1,
 *          [23:16] lit2 | for a match [24:16] length base, [27:25] extra bits; [30] rare, [31] match
 * D entry: [5:0] bits used incl. offset extra, [9:6] extra bits, [24:10] offset base, [30] rare
 * "rare" = code longer than the table, end of block, or invalid. */
#ifndef DECTAB_H
#define DECTAB_H
#include "tokens.h"
#ifndef LB
#define LB 12
#endif
#ifndef DB
#define DB 9
#endif
#define RARE 0x40000000u
#define MATCH 0x80000000u
typedef struct { uint32_t L[1 << LB], D[1 << DB]; uint16_t sl[1 << 15], sd[1 << 15]; uint8_t nl[1 << 15], nd[1 << 15]; } dtab;
static uint32_t dt_lone(int s, int n) { return s < 256 ? (uint32_t)(n | 1 << 6 | s << 8) : (uint32_t)((n + T_lext[s - 257]) | T_lbase[s - 257] << 16 | (uint32_t)T_lext[s - 257] << 25) | MATCH; }
static void dt_build(dtab *t, const uint8_t *ll, const uint8_t *dl) {
	T_dec *d = malloc(sizeof *d);
	T_build(d, ll, 286); memcpy(t->sl, d->sym, sizeof t->sl); memcpy(t->nl, d->len, sizeof t->nl);
	T_build(d, dl, 30); memcpy(t->sd, d->sym, sizeof t->sd); memcpy(t->nd, d->len, sizeof t->nd); free(d);
	for (uint32_t i = 0; i < 1u << LB; i++) {
		int n = t->nl[i], s = t->sl[i]; uint32_t e;
		if (!n || n > LB || s == 256) { t->L[i] = RARE; continue; }
		e = dt_lone(s, n);
		if (s < 256) { uint32_t j = i >> n; int n2 = t->nl[j], s2 = t->sl[j]; if (n2 && n + n2 <= LB && s2 != 256) { if (s2 < 256) e = (uint32_t)((n + n2) | 2 << 6 | s << 8 | s2 << 16); else { uint32_t m = dt_lone(s2, n2); e = (m + (uint32_t)n) | 1u << 6 | (uint32_t)s << 8; } } }
		t->L[i] = e;
	}
	for (uint32_t i = 0; i < 1u << DB; i++) { int n = t->nd[i], s = t->sd[i]; t->D[i] = !n || n > DB ? RARE : (uint32_t)(n + T_dext[s]) | (uint32_t)T_dext[s] << 6 | (uint32_t)T_dbase[s] << 10; }
}
#endif
