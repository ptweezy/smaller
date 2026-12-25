/* bsi.h behind the interface of libdeflate's hc_matchfinder.h */
#include "bsi.h"
#define HC_MATCHFINDER_REQUIRED_NBYTES 5
struct hc_matchfinder { struct bsi b; };
static forceinline size_t hc_matchfinder_size(bool m) { return sizeof(struct hc_matchfinder); }
static forceinline void hc_matchfinder_init(struct hc_matchfinder *mf, bool m) { bsi_reset(&mf->b); }
static forceinline u32 hc_matchfinder_longest_match(struct hc_matchfinder *mf, const u8 **base, const u8 *p, u32 best, u32 max_len, u32 nice, u32 depth, u32 *nh, u32 *off, bool mh) {
	if (unlikely(p >= mf->b.lim)) { bsi_build(&mf->b, p); if (p >= mf->b.lim) return best; }
	return bsi_best(&mf->b, p, best, max_len, nice, depth, off, 0, false);
}
static forceinline void hc_matchfinder_skip_bytes(struct hc_matchfinder *mf, const u8 **base, const u8 *p, const u8 *end, u32 count, u32 *nh, bool mh) { }
