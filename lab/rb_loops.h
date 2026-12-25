/* The loops that lab/rb.c compares. This file changes with every question. */
#define ARGS REPLAY_ARGS
#define CALL t, recp, end, rest, out_begin, out, out_end, why
/* The library's loop for groups, with 64 bytes per record never or always */
#if ARCH_X86
#define G_PRE prepare_avx2
#define G_BIT(m, i) ((m) >> (i) & 1)
#define G_GET(v, i) (v)[i]
#define G_PUT(out, v, i) store16(out, (u16)(v)[i])
#define G_TGT TARGET_AVX2
#else
#define G_PRE prepare_neon
#define G_BIT(m, i) ((m) >> 8 * (i) & 1)
#define G_GET(v, i) vgetq_lane_u16(v, i)
#define G_PUT(out, v, i) vst1q_u8(out, vextq_u8(vreinterpretq_u8_u16(v), vreinterpretq_u8_u16(v), 2 * (i)))
#define G_TGT
#endif
#ifndef REPLAY_TARGET
#define REPLAY_TARGET G_TGT
#define REPLAY_PREPARE G_PRE
#define RECORD_BIT G_BIT
#define GET G_GET
#define PUT_LITERALS G_PUT
#endif
#define REPLAY_NAME narrow
#define REPLAY_WIDE false
#include "../src/inflate_replay_groups.h"
#define REPLAY_NAME always64
#define REPLAY_WIDE true
#include "../src/inflate_replay_groups.h"
static const struct { const char *name; u8 *(*f)(ARGS); } loops[] = { { "library", REPLAY }, { "narrow", narrow }, { "always64", always64 } };
