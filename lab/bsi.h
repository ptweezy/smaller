/* Experiment: "index first, then search". The positions of a chunk (plus 32 KB of history) are
 * sorted by the hash of their 4 bytes with one counting sort. Each bucket is then a run of
 * neighbouring entries in position order, and beside every position lie the next 4 bytes of its
 * string. A search is a linear scan backwards over those two arrays, 16 (or 8) candidates per
 * step, and touches the window only for candidates that match at least 8 bytes. */
#ifndef BSI_H
#define BSI_H
#include "matchfinder_common.h"
#include <immintrin.h>
#ifndef BSI_CH
#define BSI_CH (96 << 10)
#endif
#ifndef BSI_HB
#define BSI_HB 15
#endif
#define BSI_W 32768
#define BSI_N (BSI_CH + BSI_W)
#define BSI_PB 18 /* bits of the position in an entry, the rest are more bits of the hash */
struct bsi { const u8 *base, *lim, *begin; u32 n; u32 start[(1 << BSI_HB) + 1]; u32 pos_[BSI_N + 64], tag_[BSI_N + 64]; u32 slot[BSI_N + 16]; u32 mul[BSI_N + 16]; u16 d3[BSI_N + 16]; u32 t3[1 << 15]; };
static __thread const u8 *bsi_in, *bsi_end;
struct lz_match { u16 length; u16 offset; };
static forceinline u32 bsi_l4(const u8 *p) { u32 v; memcpy(&v, p, 4); return v; }
static const u32 bsi_need[8] = { 0, 0, 0, 0, 0xFF, 0xFFFF, 0xFFFFFF, 0xFFFFFFFF }; /* by best length so far: bytes that must agree to beat it */
static void bsi_reset(struct bsi *b) { b->base = b->lim = 0; }
static __attribute__((noinline)) void bsi_build(struct bsi *b, const u8 *p) {
	const u8 *base = p - bsi_in > BSI_W ? p - BSI_W : bsi_in, *lim = bsi_end - p > BSI_CH + 8 ? p + BSI_CH : bsi_end - p > 8 ? bsi_end - 8 : p;
	u32 n = lim - base, *st = b->start, *pos = b->pos_ + 32, *tag = b->tag_ + 32, i; b->base = base; b->lim = lim; b->n = n; if (lim == p) return;
	for (i = 0; i < n; i++) b->mul[i] = bsi_l4(base + i) * 0x9E3779B1u;
	memset(st, 0, sizeof b->start); for (i = 0; i < n; i++) st[(b->mul[i] >> (32 - BSI_HB)) + 1]++;
	for (i = 1; i <= 1 << BSI_HB; i++) st[i] += st[i - 1];
	/* st[h] walks from the start of bucket h to its end; the count of earlier entries comes from the entry before */
	for (i = 0; i < n; i++) { u32 m = b->mul[i], s = st[m >> (32 - BSI_HB)]++; pos[s] = i + ((m << BSI_HB) >> BSI_PB << BSI_PB); tag[s] = bsi_l4(base + i + 4); b->slot[i] = s; }
	for (i = 0; i < n; i++) { u32 h = ((bsi_l4(base + i) << 8) * 0x9E3779B1u) >> 17, q = b->t3[h] - 1, d = i - q; b->t3[h] = i + 1; b->d3[i] = d <= 32767 && q < i ? d : 0; }
	memset(b->t3, 0, sizeof b->t3);
}
static forceinline u32 bsi_key(const struct bsi *b, u32 i) { return i + ((b->mul[i] << BSI_HB) >> BSI_PB << BSI_PB); }
/* The longest match beyond `best` bytes, the nearest one among equals. With `rec`, every improvement on the way goes to *mm: the nearest position for each length. */
static forceinline u32 bsi_best(struct bsi *b, const u8 *p, u32 best, u32 max_len, u32 nice, u32 depth, u32 *off, struct lz_match **mm, const bool rec) {
	u32 i = p - b->base, s = b->slot[i], h = b->mul[i] >> (32 - BSI_HB), lo = h ? b->start[h - 1] : 0, av = s - lo; if (av > depth) av = depth;
	const u32 *P = b->pos_ + 32 + s, *G = b->tag_ + 32 + s; u32 t = bsi_l4(p + 4);
	if (best < 3 && b->d3[i]) { const u8 *q = p - b->d3[i]; if (loaded_u32_to_u24(bsi_l4(q)) == loaded_u32_to_u24(bsi_l4(p))) { best = 3; *off = b->d3[i]; if (rec) { (*mm)->length = 3; (*mm)->offset = *off; ++*mm; } } }
	u32 best0 = best; if (best < 3) best = 3;
#if defined __AVX512BW__
	__m512i K = _mm512_set1_epi32(bsi_key(b, i)), T = _mm512_set1_epi32(t), W = _mm512_set1_epi32(BSI_W);
	while ((int)av > 0) {
		P -= 16; G -= 16; __mmask16 k = av >= 16 ? 0xFFFF : (__mmask16)(0xFFFF0000u >> av), v, hit; av -= 16;
		__m512i D = _mm512_sub_epi32(K, _mm512_loadu_si512(P)), x = _mm512_xor_si512(T, _mm512_loadu_si512(G)); v = _mm512_mask_cmple_epu32_mask(k, D, W);
		hit = _mm512_mask_testn_epi32_mask(v, x, _mm512_set1_epi32(bsi_need[best < 7 ? best : 7]));
		while (hit) {
			unsigned j = 31 - __builtin_clz(hit), y = G[j] ^ t, d = i - (P[j] & ((1u << BSI_PB) - 1)), len; const u8 *q = p - d; hit ^= 1u << j;
			if (y) { len = 4 + (__builtin_ctz(y) >> 3); if (len <= best) continue; if (bsi_l4(q) != bsi_l4(p)) continue; if (len > max_len) len = max_len; }
			else { if (best >= 8 && bsi_l4(q + best - 3) != bsi_l4(p + best - 3)) continue; if (bsi_l4(q) != bsi_l4(p)) continue; len = lz_extend(p, q, 8, max_len); if (len <= best) continue; }
			best = len; *off = d; best0 = len; if (rec) { (*mm)->length = len; (*mm)->offset = d; ++*mm; } if (best >= nice) return best;
			hit = _mm512_mask_testn_epi32_mask(v & ((1u << j) - 1), x, _mm512_set1_epi32(bsi_need[best < 7 ? best : 7]));
		}
		if (k != 0xFFFF || !(v & 1)) break;
	}
#else
	__m256i K = _mm256_set1_epi32(bsi_key(b, i)), T = _mm256_set1_epi32(t), W = _mm256_set1_epi32(BSI_W), Z = _mm256_setzero_si256();
	while ((int)av > 0) {
		P -= 8; G -= 8; u32 k = av >= 8 ? 0xFF : (0xFF00u >> av) & 0xFF, v, hit; av -= 8;
		__m256i D = _mm256_sub_epi32(K, _mm256_loadu_si256((const void *)P)), x = _mm256_xor_si256(T, _mm256_loadu_si256((const void *)G)), V = _mm256_cmpeq_epi32(_mm256_min_epu32(D, W), D);
#define H8() (_mm256_movemask_ps(_mm256_castsi256_ps(_mm256_and_si256(V, _mm256_cmpeq_epi32(_mm256_and_si256(x, _mm256_set1_epi32(bsi_need[best < 7 ? best : 7])), Z)))) & k)
		hit = H8();
		while (hit) {
			unsigned j = 31 - __builtin_clz(hit), y = G[j] ^ t, d = i - (P[j] & ((1u << BSI_PB) - 1)), len; const u8 *q = p - d; hit ^= 1u << j;
			if (y) { len = 4 + (__builtin_ctz(y) >> 3); if (len <= best) continue; if (bsi_l4(q) != bsi_l4(p)) continue; if (len > max_len) len = max_len; }
			else { if (best >= 8 && bsi_l4(q + best - 3) != bsi_l4(p + best - 3)) continue; if (bsi_l4(q) != bsi_l4(p)) continue; len = lz_extend(p, q, 8, max_len); if (len <= best) continue; }
			best = len; *off = d; best0 = len; if (rec) { (*mm)->length = len; (*mm)->offset = d; ++*mm; } if (best >= nice) return best; hit = H8() & ((1u << j) - 1);
		}
		if (k != 0xFF || i - (P[0] & ((1u << BSI_PB) - 1)) > BSI_W) break;
	}
#endif
	return best0;
}
#endif
