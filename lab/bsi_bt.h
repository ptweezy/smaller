/* bsi.h behind the interface of libdeflate's bt_matchfinder.h */
#include "bsi.h"
#define BT_MATCHFINDER_REQUIRED_NBYTES 5
struct bt_matchfinder { struct bsi b; };
static forceinline void bt_matchfinder_init(struct bt_matchfinder *mf) { bsi_reset(&mf->b); }
static forceinline void bt_matchfinder_slide_window(struct bt_matchfinder *mf) { }
static forceinline struct lz_match *bt_matchfinder_get_matches(struct bt_matchfinder *mf, const u8 *base, ptrdiff_t cur, u32 max_len, u32 nice, u32 depth, u32 *nh, struct lz_match *m) {
	const u8 *p = base + cur; u32 off;
	if (unlikely(p >= mf->b.lim)) { bsi_build(&mf->b, p); if (p >= mf->b.lim) return m; }
	bsi_best(&mf->b, p, 2, max_len, nice, depth, &off, &m, true); return m;
}
static forceinline void bt_matchfinder_skip_byte(struct bt_matchfinder *mf, const u8 *base, ptrdiff_t cur, u32 nice, u32 depth, u32 *nh) { }
