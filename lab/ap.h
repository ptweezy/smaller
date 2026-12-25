/* Experiment: "all positions". Included in a copy of libdeflate's deflate_compress.c, where it takes the place of
 * the near-optimal compressor's match finder and parse. Block splitting, codes and output stay libdeflate's.
 * deflate_compress_ap() is adapted from its deflate_compress_near_optimal(): see COPYING.libdeflate for the licence.
 *
 * 1. Sort: a counting sort by the hash of 4 bytes puts the positions of a chunk (and 32 KB before it) in buckets.
 *    Beside each position lie the next 12 bytes of its string, one array per 4 bytes.
 * 2. Compare: in sorted order the k-th previous candidate of entry s is entry s - k. So one unaligned load per k
 *    compares 16 positions with their k-th candidates. For every position this gives the nearest match
 *    of at least 4, 5, 6, 7, 8 and 10 bytes, without a gather or an unpredictable branch.
 * 3. The results go back to position order; long matches are extended in one backward pass.
 * 4. Parse: costs of the next 8 positions stay in a register, so no load waits for a recent narrow store. */
#include <immintrin.h>
#include <time.h>
#ifndef AP_C
#define AP_C (64 << 10)
#endif
#define AP_W 32768
#define AP_N (AP_C + AP_W)
#ifndef AP_HB
#define AP_HB 15
#endif
#define AP_PB 18
#ifndef AP_D3
#define AP_D3 8192
#endif
#ifndef AP_DIVP
#define AP_DIVP 1
#endif
#ifndef AP_MAXB
#define AP_MAXB (96 << 10)
#endif
#define AP_CAP (AP_MAXB + AP_C + 8192)
static struct {
	_Alignas(64) u32 mul[AP_N + 64]; _Alignas(64) u32 st[(1 << AP_HB) + 16];
	_Alignas(64) u32 key_[AP_N + 1088]; _Alignas(64) u32 t1_[AP_N + 1088]; _Alignas(64) u32 t2_[AP_N + 1088]; _Alignas(64) u32 t3_[AP_N + 1088];
	_Alignas(64) u16 off[AP_CAP + 64][8]; _Alignas(64) u8 slot[AP_CAP + 64][8]; _Alignas(64) u16 len[AP_CAP + 64];
	_Alignas(64) u32 cost[AP_MAXB + 8192]; _Alignas(64) u16 choice[AP_MAXB + 8192]; u32 h3[1 << 14];
	u8 slotof[32769]; int init, depth, passes; double t[8];
} ap;
static forceinline u32 ap4(const u8 *p) { u32 v; memcpy(&v, p, 4); return v; }
static forceinline u64 ap8(const u8 *p) { u64 v; memcpy(&v, p, 8); return v; }
#ifdef AP_TIME
static double ap_now(void) { struct timespec t; clock_gettime(CLOCK_MONOTONIC, &t); return t.tv_sec * 1e9 + t.tv_nsec; }
#define LAP(i) do { double n_ = ap_now(); ap.t[i] += n_ - ap_t0; ap_t0 = n_; } while (0)
#define LAP0 double ap_t0 = ap_now()
#else
#define LAP(i)
#define LAP0
#endif
/* Records for the n positions from q on, written from index rel */
static __attribute__((noinline)) void ap_fill(const u8 *in, const u8 *q, const u8 *end, u32 rel, u32 n) {
	u32 h = MIN(q - in, AP_W), N = h + n, M = MIN((size_t)N, end - (q - h) > 16 ? end - (q - h) - 16 : 0), i, *key = ap.key_ + 1024, *t1 = ap.t1_ + 1024, *t2 = ap.t2_ + 1024, *t3 = ap.t3_ + 1024, *st = ap.st; const u8 *b = q - h; LAP0;
	const __m512i MUL = _mm512_set1_epi32(0x9E3779B1u); static const _Alignas(64) u8 ex[64] = {0,1,2,3,1,2,3,4,2,3,4,5,3,4,5,6,4,5,6,7,5,6,7,8,6,7,8,9,7,8,9,10,8,9,10,11,9,10,11,12,10,11,12,13,11,12,13,14,12,13,14,15,13,14,15,16,14,15,16,17,15,16,17,18}; const __m512i EX = _mm512_load_si512(ex);
	for (i = 0; i + 32 <= M; i += 16) _mm512_store_si512(ap.mul + i, _mm512_mullo_epi32(_mm512_permutexvar_epi8(EX, _mm512_castsi256_si512(_mm256_loadu_si256((const void *)(b + i)))), MUL));
	for (; i < M; i++) ap.mul[i] = ap4(b + i) * 0x9E3779B1u;
	memset(st, 0, sizeof ap.st); for (i = 0; i < M; i++) st[ap.mul[i] >> (32 - AP_HB)]++;
	{ u32 a = 0; for (i = 0; i < 1 << AP_HB; i++) { u32 x = st[i]; st[i] = a; a += x; } } LAP(0);
	for (i = 0; i < M; i++) { u32 m = ap.mul[i], s = st[m >> (32 - AP_HB)]++; __m128i v = _mm_loadu_si128((const void *)(b + i)); key[s] = i + (m << AP_HB >> AP_PB << AP_PB); t1[s] = _mm_extract_epi32(v, 1); t2[s] = _mm_extract_epi32(v, 2); t3[s] = _mm_extract_epi32(v, 3); }
	for (i = M; i < M + 16; i++) key[i] = 0; LAP(1);
	const __m512i W = _mm512_set1_epi32(AP_W), Z = _mm512_setzero_si512(), F1 = _mm512_set1_epi32(0xFF), F2 = _mm512_set1_epi32(0xFFFF), F3 = _mm512_set1_epi32(0xFFFFFF), ONE = _mm512_set1_epi32(1), PM = _mm512_set1_epi32((1 << AP_PB) - 1), HV = _mm512_set1_epi32(h), DUM = _mm512_set1_epi32(AP_CAP), RL = _mm512_set1_epi32(rel - h);
	const int depth = ap.depth;
	for (u32 s = 0; s < M; s += 16) {
		__m512i K = _mm512_load_si512(key + s), T1 = _mm512_load_si512(t1 + s), T2 = _mm512_load_si512(t2 + s), T3 = _mm512_load_si512(t3 + s), o4 = Z, o5 = Z, o6 = Z, o7 = Z, o8 = Z, oa = Z, ol = Z;
		for (int k = depth; k > 0; k--) {
			__m512i D = _mm512_sub_epi32(K, _mm512_loadu_si512(key + s - k)); __mmask16 v = _mm512_cmple_epu32_mask(D, W); if (!v) continue;
			__m512i x = _mm512_xor_si512(T1, _mm512_loadu_si512(t1 + s - k));
			__mmask16 m5 = _mm512_mask_testn_epi32_mask(v, x, F1), m6 = _mm512_mask_testn_epi32_mask(v, x, F2), m7 = _mm512_mask_testn_epi32_mask(v, x, F3), m8 = _mm512_mask_testn_epi32_mask(v, x, x);
			o4 = _mm512_mask_mov_epi32(o4, v, D); o5 = _mm512_mask_mov_epi32(o5, m5, D); o6 = _mm512_mask_mov_epi32(o6, m6, D); o7 = _mm512_mask_mov_epi32(o7, m7, D);
			if (!m8) continue;
			o8 = _mm512_mask_mov_epi32(o8, m8, D); x = _mm512_xor_si512(T2, _mm512_loadu_si512(t2 + s - k)); __mmask16 ma = _mm512_mask_testn_epi32_mask(m8, x, F2), mc = _mm512_mask_testn_epi32_mask(m8, x, x);
			oa = _mm512_mask_mov_epi32(oa, ma, D); __mmask16 mg = _mm512_mask_testn_epi32_mask(mc, _mm512_xor_si512(T3, _mm512_loadu_si512(t3 + s - k)), _mm512_set1_epi32(-1));
			/* the candidate for the longest match: the nearest of the class with most agreeing bytes: 16, 12, 10, 8 (class kept in the top bits) */
			__m512i c = _mm512_or_si512(D, _mm512_mask_mov_epi32(_mm512_mask_mov_epi32(_mm512_mask_mov_epi32(_mm512_set1_epi32(1 << 20), ma, _mm512_set1_epi32(2 << 20)), mc, _mm512_set1_epi32(3 << 20)), mg, _mm512_set1_epi32(4 << 20)));
			ol = _mm512_mask_mov_epi32(ol, _mm512_mask_cmpge_epu32_mask(m8, c, _mm512_and_si512(ol, _mm512_set1_epi32(7 << 20))), c);
		}
		__m512i P = _mm512_and_si512(K, PM), I = _mm512_mask_mov_epi32(DUM, _mm512_cmpge_epu32_mask(P, HV), _mm512_add_epi32(P, RL)); ol = _mm512_and_si512(ol, F2);
#define SLOT(o) ({ __m512i x_ = _mm512_sub_epi32(o, ONE), l_ = _mm512_lzcnt_epi32(x_), s_ = _mm512_sub_epi32(_mm512_add_epi32(_mm512_srli_epi32(_mm512_sllv_epi32(x_, l_), 30), _mm512_set1_epi32(60)), _mm512_add_epi32(l_, l_)); _mm512_and_si512(_mm512_mask_mov_epi32(s_, _mm512_cmplt_epu32_mask(x_, _mm512_set1_epi32(2)), x_), _mm512_set1_epi32(31)); })
#define PK(a, b) _mm512_or_si512(a, _mm512_slli_epi32(b, 16))
#define PB4(a, b, c, d) _mm512_or_si512(PK(a, c), _mm512_slli_epi32(PK(b, d), 8))
		__m512i d0 = _mm512_slli_epi32(o4, 16), d1 = PK(o5, o6), d2 = PK(o7, o8), d3 = PK(oa, ol), a0 = _mm512_unpacklo_epi32(d0, d1), a1 = _mm512_unpackhi_epi32(d0, d1), b0 = _mm512_unpacklo_epi32(d2, d3), b1 = _mm512_unpackhi_epi32(d2, d3), r0 = _mm512_unpacklo_epi64(a0, b0), r1 = _mm512_unpackhi_epi64(a0, b0), r2 = _mm512_unpacklo_epi64(a1, b1), r3 = _mm512_unpackhi_epi64(a1, b1);
		__m512i e0 = PB4(_mm512_set1_epi32(31), SLOT(o4), SLOT(o5), SLOT(o6)), e1 = PB4(SLOT(o7), SLOT(o8), SLOT(oa), _mm512_set1_epi32(31)), f0 = _mm512_unpacklo_epi32(e0, e1), f1 = _mm512_unpackhi_epi32(e0, e1); _Alignas(64) u32 ix[16]; _mm512_store_si512(ix, I);
#define SC(L) _mm_store_si128((void *)ap.off[ix[4 * L]], _mm512_extracti32x4_epi32(r0, L)); _mm_store_si128((void *)ap.off[ix[4 * L + 1]], _mm512_extracti32x4_epi32(r1, L)); _mm_store_si128((void *)ap.off[ix[4 * L + 2]], _mm512_extracti32x4_epi32(r2, L)); _mm_store_si128((void *)ap.off[ix[4 * L + 3]], _mm512_extracti32x4_epi32(r3, L)); \
	{ __m128i g0 = _mm512_extracti32x4_epi32(f0, L), g1 = _mm512_extracti32x4_epi32(f1, L); _mm_storel_epi64((void *)ap.slot[ix[4 * L]], g0); _mm_storeh_pd((void *)ap.slot[ix[4 * L + 1]], _mm_castsi128_pd(g0)); _mm_storel_epi64((void *)ap.slot[ix[4 * L + 2]], g1); _mm_storeh_pd((void *)ap.slot[ix[4 * L + 3]], _mm_castsi128_pd(g1)); }
		SC(0) SC(1) SC(2) SC(3)
	}
	for (i = M > h ? M : h; i < N; i++) { memset(ap.off[i - h + rel], 0, 16); memset(ap.slot[i - h + rel], 31, 8); } LAP(2);
	/* 3 bytes: the last position with the same hash */
	for (i = 0; i < n && q + i + 4 <= end; i++) { const u8 *p = q + i; u32 v = ap4(p) << 8, x = (v * 0x9E3779B1u) >> 18, a = p - in, c = ap.h3[x], d = a - c; ap.h3[x] = a; u16 *o = ap.off[rel + i]; int ok = (d <= AP_D3) & (a != c) & (ap4(in + c) << 8 == v); u32 e = ok ? d : o[1]; o[0] = e; ap.slot[rel + i][0] = e ? ap.slotof[e] : 31; } LAP(3);
	/* the longest match, backwards: a match at p + 1 that also agrees at p is one longer there */
	{ u32 l = 0, d = 0; for (i = n; i-- > 0;) { const u8 *p = q + i; u32 r = rel + i, o = ap.off[r][7]; if (l) { if (p[0] == p[-(int)d]) l += l < 258; else l = 0; }
		if (o && (o != d || !l)) { if (l < 8 || ap8(p + l - 7) == ap8(p + l - 7 - o)) { u32 mx = MIN(258, end - p), L = ap4(p) == ap4(p - o) ? lz_extend(p, p - o, 4, mx) : 0; if (L > l || (L == l && o < d)) l = L, d = o; } }
		ap.len[r] = l >= 11 ? l : 0; ap.off[r][7] = d; ap.slot[r][7] = l >= 11 ? ap.slotof[d] : 31; } } LAP(4);
}
/* The cheapest path through n positions whose records start at rel. Choices: 1 = literal, else a length */
static __attribute__((noinline)) void ap_path(struct libdeflate_compressor *c, const u8 *in, u32 rel, u32 n) {
	const u32 *lit = c->p.n.costs.literal, *lc = c->p.n.costs.length, *oc = c->p.n.costs.offset_slot; _Alignas(64) u16 o16[32]; _Alignas(64) u32 lp[288]; for (int i = 0; i < 32; i++) o16[i] = i < 30 ? oc[i] : 0x4000;
	for (int i = 0; i < 288; i++) lp[i] = i <= 258 ? lc[i] << 9 | i : ~0u; const __m512i OT = _mm512_load_si512(o16); const __m128i LC = _mm_setr_epi16(lc[3], lc[4], lc[5], lc[6], lc[7], lc[8], lc[9], lc[10]), SH = _mm_setr_epi8(0, -1, 1, -1, 2, -1, 3, -1, 4, -1, 5, -1, 6, -1, 6, -1);
	u32 base = -8192u, r1 = 8192, r2 = 0x5000; __m128i V = _mm_set1_epi16(0x5000); u32 *C = ap.cost; C[n] = 0; for (int i = 1; i < 280; i++) C[n + i] = 0x100000 << 9;
	for (u32 p = n; p-- > 0;) {
		__m128i s = _mm_shuffle_epi8(_mm_loadl_epi64((const void *)ap.slot[rel + p]), SH), cv = _mm512_castsi512_si128(_mm512_permutexvar_epi16(_mm512_castsi128_si512(s), OT));
		u32 m = _mm_cvtsi128_si32(_mm_minpos_epu16(_mm_add_epi16(_mm_add_epi16(cv, LC), V))), mc = m & 0xFFFF, best = r1 + lit[in[p]], ch = 1; if (mc < best) best = mc, ch = (m >> 16) + 3;
		u32 ln = ap.len[rel + p];
		if (ln) {
			const __m512i BB = _mm512_set1_epi32(base << 9); __m512i x = _mm512_set1_epi32(-1); u32 L = 11, o = oc[ap.slot[rel + p][7]];
			do { __mmask16 k = ln - L >= 15 ? 0xFFFF : (2u << (ln - L)) - 1; x = _mm512_mask_min_epu32(x, k, x, _mm512_sub_epi32(_mm512_add_epi32(_mm512_loadu_si512(C + p + L), _mm512_loadu_si512(lp + L)), BB)); L += 16; } while (L <= ln);
			u32 y = _mm512_reduce_min_epu32(x), cy = (y >> 9) + o; if (cy < best) best = cy, ch = y & 511;
		}
		C[p] = (best + base) << 9; ap.choice[p] = ch; V = _mm_insert_epi16(_mm_slli_si128(V, 2), r2, 0); r2 = r1; r1 = best;
		if (!(p & 31)) { u32 d = r1 - 8192; V = _mm_sub_epi16(V, _mm_set1_epi16(d)); r1 -= d; r2 -= d; base += d; }
	}
}
static __attribute__((noinline)) void ap_walk(struct libdeflate_compressor *c, const u8 *in, u32 rel, u32 n) {
	static const u8 cls[12] = {0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 6, 7}; u32 *it = c->p.n.optimum_items, *fl = c->freqs.litlen, *fo = c->freqs.offset; deflate_reset_symbol_frequencies(c);
	for (u32 p = 0; p < n;) {
		u32 ch = ap.choice[p]; if (ch == 1) { fl[it[p] = in[p]]++; p++; continue; }
		u32 k = cls[MIN(ch, 11)], o = ap.off[rel + p][k], x = ap4(in + p) ^ ap4(in + p - o); if (unlikely(ch == 3 ? x << 8 : x)) { for (u32 j = 0; j < ch; j++) ap.choice[p + j] = 1; continue; } /* a false candidate from another bucket */
		it[p] = ch << OPTIMUM_LEN_SHIFT | o; fl[DEFLATE_FIRST_LEN_SYM + deflate_length_slot[ch]]++; fo[ap.slot[rel + p][k]]++; p += ch;
	}
	fl[DEFLATE_END_OF_BLOCK]++;
}
static void deflate_compress_ap(struct libdeflate_compressor *restrict c, const u8 *in, size_t in_nbytes, struct deflate_output_bitstream *os) {
	const u8 *end = in + in_nbytes, *bb = in, *fill = in, *p = in; u32 rb = 0; /* rb: index of the record of bb */
	if (!ap.init) { ap.init = 1; for (int s = 0; s < 30; s++) for (u32 k = deflate_offset_slot_base[s]; k < (s < 29 ? deflate_offset_slot_base[s + 1] : 32769); k++) ap.slotof[k] = s; }
	ap.depth = getenv("AP_DEPTH") ? atoi(getenv("AP_DEPTH")) : c->max_search_depth; ap.passes = getenv("AP_PASSES") ? atoi(getenv("AP_PASSES")) : c->p.n.max_optim_passes; memset(ap.h3, 0, sizeof ap.h3); deflate_near_optimal_init_stats(c);
	do {
		const u8 *mx = choose_max_block_end(bb, end, AP_MAXB), *prev = NULL, *be; bool chg = false; u32 minlen = calculate_min_match_len(bb, mx - bb, c->max_search_depth); LAP0;
		for (;;) {
			if (p >= fill && fill < end) { u32 used = fill - bb, n = MIN(AP_C, end - fill); if (rb) { memmove(ap.off, ap.off + rb, used * 16); memmove(ap.slot, ap.slot + rb, used * 8); memmove(ap.len, ap.len + rb, used * 2); rb = 0; } LAP(5); ap_fill(in, fill, end, used, n); fill += n; 
#ifdef AP_TIME
				ap_t0 = ap_now();
#endif
			}
			{ static const u8 cl[8] = {3, 4, 5, 6, 7, 8, 10, 0}; u32 r = rb + (p - bb), L = ap.len[r]; u64 x = ap8(ap.slot[r]) ^ 0x1F1F1F1F1F1F1F1Full; if (!L && x) L = cl[(63 - __builtin_clzll(x)) >> 3];
			  if (L >= minlen && L <= end - p) { observe_match(&c->split_stats, L); c->p.n.new_match_len_freqs[L]++; p += L; } else { observe_literal(&c->split_stats, *p); p++; } }
			if (p >= mx) break;
			if (!ready_to_check_block(&c->split_stats, bb, p, end)) continue;
			if (do_end_block_check(&c->split_stats, p - bb)) { chg = true; break; }
			deflate_near_optimal_merge_stats(c); prev = p;
		}
		if (chg && prev) be = prev; else { be = p; deflate_near_optimal_merge_stats(c); }
		while (be > fill) { u32 used = fill - bb, n = MIN(AP_C, end - fill); if (rb) { memmove(ap.off, ap.off + rb, used * 16); memmove(ap.slot, ap.slot + rb, used * 8); memmove(ap.len, ap.len + rb, used * 2); rb = 0; } ap_fill(in, fill, end, used, n); fill += n; }
		LAP(5); u32 n = be - bb; deflate_set_initial_costs(c, n, bb == in);
		for (int pass = 0;; pass++) { ap_path(c, bb, rb, n); LAP(6); ap_walk(c, bb, rb, n); deflate_make_huffman_codes(&c->freqs, &c->codes); if (pass + 1 >= ap.passes) break; deflate_set_costs_from_codes(c, &c->codes.lens); LAP(7); }
		deflate_set_costs_from_codes(c, &c->codes.lens); deflate_flush_block(c, os, bb, n, NULL, be == end); LAP(7);
		deflate_near_optimal_save_stats(c); if (chg && prev) deflate_near_optimal_clear_old_stats(c); else deflate_near_optimal_init_stats(c); rb += n; bb = be; if (p < bb) p = bb;
	} while (bb != end && !os->overflow);
#ifdef AP_TIME
	{ static size_t tot; tot += in_nbytes; if (getenv("AP_REPORT")) { fprintf(stderr, "ns/KB: count %.0f scatter %.0f compare %.0f len3 %.0f long %.0f split %.0f path %.0f rest %.0f\n", ap.t[0]*1024/tot, ap.t[1]*1024/tot, ap.t[2]*1024/tot, ap.t[3]*1024/tot, ap.t[4]*1024/tot, ap.t[5]*1024/tot, ap.t[6]*1024/tot, ap.t[7]*1024/tot); } }
#endif
}
