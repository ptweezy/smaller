/* Experiment: a drop-in for libdeflate's bt_matchfinder.h. No chains and no trees:
 * one hash table per match length, each holding the last position of that string.
 * The nearest occurrence for every length class comes from independent lookups. */
#include "matchfinder_common.h"
#ifndef MH_BITS
#define MH_BITS 16
#endif
#ifndef MH_SET
#define MH_SET 3, 4, 5, 6, 8, 10, 12, 16, 20, 24, 32
#endif
static const u8 mh_len[] = { MH_SET };
#define MH_NC (sizeof(mh_len))
struct lz_match { u16 length; u16 offset; };
struct bt_matchfinder { const u8 *org; u32 tab[MH_NC][1 << MH_BITS]; };
#define BT_MATCHFINDER_REQUIRED_NBYTES 5
static forceinline void bt_matchfinder_init(struct bt_matchfinder *mf) { memset(mf, 0, sizeof(*mf)); }
static forceinline void bt_matchfinder_slide_window(struct bt_matchfinder *mf) { }
static forceinline u64 mh_l8(const u8 *p) { u64 v; memcpy(&v, p, 8); return v; }
#define MK1 0x9E3779B185EBCA87ull
#define MK2 0xC2B2AE3D27D4EB4Full
static forceinline u32 mh_hash(const u8 *p, unsigned L) {
	u64 v = mh_l8(p);
	if (L <= 8) return (u32)(((v << (64 - 8 * L)) * MK1) >> (64 - MH_BITS));
	v = v * MK1 ^ mh_l8(p + L - 8); if (L > 16) v = (v ^ v >> 29) * MK2 + mh_l8(p + 8); if (L > 24) v = (v ^ v >> 31) * MK1 + mh_l8(p + L - 16);
	for (unsigned i = 16; i + 16 < L; i += 8) v = (v ^ v >> 30) * MK2 + mh_l8(p + i);
	return (u32)(((v ^ v >> 32) * MK2) >> (64 - MH_BITS));
}
static forceinline struct lz_match *mh_run(struct bt_matchfinder *mf, const u8 *p, u32 max_len, struct lz_match *m, bool rec) {
	if (unlikely(!mf->org)) mf->org = p; u32 cur = (u32)(p - mf->org) + 65536, best = 2, prev = 0;
#pragma GCC unroll 16
	for (unsigned k = 0; k < MH_NC; k++) {
		if (mh_len[k] > max_len) break;
		u32 *b = &mf->tab[k][mh_hash(p, mh_len[k])], cand = *b; *b = cur;
		if (rec && cand != prev && cur - cand <= 32768) { const u8 *q = p - (cur - cand); if (loaded_u32_to_u24(load_u32_unaligned(q)) == loaded_u32_to_u24(load_u32_unaligned(p))) { u32 len = lz_extend(p, q, 3, max_len); if (len > best) { best = len; m->length = len; m->offset = cur - cand; m++; } } prev = cand; }
	}
	return m;
}
static forceinline struct lz_match *bt_matchfinder_get_matches(struct bt_matchfinder *mf, const u8 *in_base, const ptrdiff_t cur_pos, const u32 max_len, const u32 nice_len, const u32 depth, u32 *const next_hashes, struct lz_match *m) { return mh_run(mf, in_base + cur_pos, max_len, m, true); }
static forceinline void bt_matchfinder_skip_byte(struct bt_matchfinder *mf, const u8 *in_base, const ptrdiff_t cur_pos, const u32 nice_len, const u32 depth, u32 *const next_hashes) { mh_run(mf, in_base + cur_pos, nice_len, 0, false); }
