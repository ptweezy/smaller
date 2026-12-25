//! The passes with NEON. See [`plain`](super::plain) for what they do.
use super::*;
use crate::mem::*;
use core::arch::aarch64::*;
use core::hint::{black_box, cold_path};
use core::ops::Range;

/// `N` numbers from a place in a list. The place has to be below the largest power of two that fits in the list, so
/// taking only the bits below it changes nothing, and nothing has to be checked.
#[inline(always)]
fn part_mut<T, const N: usize, const LEN: usize>(list: &mut [T; LEN], at: usize) -> &mut [T; N] {
    debug_assert!(at <= LEN - N);
    list[at & (LEN.next_power_of_two() / 2 - 1)..].first_chunk_mut().unwrap()
}

/// The same for the group of 8 with a number
#[inline(always)]
fn eight<T, const LEN: usize>(list: &[T; LEN], group: usize) -> &[T; 8] {
    debug_assert!(group < LEN / 8);
    &list.as_chunks().0[group & ((LEN / 8).next_power_of_two() / 2 - 1)]
}
#[inline(always)]
fn eight_mut<T, const LEN: usize>(list: &mut [T; LEN], group: usize) -> &mut [T; 8] {
    debug_assert!(group < LEN / 8);
    &mut list.as_chunks_mut().0[group & ((LEN / 8).next_power_of_two() / 2 - 1)]
}

#[target_feature(enable = "neon")]
#[inline]
fn halves(v: uint32x4_t) -> uint16x8_t {
    vreinterpretq_u16_u32(v)
}
#[target_feature(enable = "neon")]
#[inline]
fn words(v: uint32x4_t) -> [u64; 2] {
    let v = vreinterpretq_u64_u32(v);
    [vgetq_lane_u64::<0>(v), vgetq_lane_u64::<1>(v)]
}
#[target_feature(enable = "neon")]
#[inline]
fn bytes(v: uint16x8_t) -> uint8x16_t {
    vreinterpretq_u8_u16(v)
}
/// The bits of those that are all ones, and in the upper byte, how many there are
#[target_feature(enable = "neon")]
#[inline]
fn bits(v: uint16x8_t) -> usize {
    vaddvq_u16(vandq_u16(v, load128_16(&[0x101u16, 0x102, 0x104, 0x108, 0x110, 0x120, 0x140, 0x180]))) as usize
}
/// Moves some of the numbers to the front.
#[target_feature(enable = "neon")]
#[inline]
fn pack(v: uint16x8_t, order: uint8x16_t) -> uint16x8_t {
    vreinterpretq_u16_u8(vqtbl1q_u8(bytes(v), order))
}

/// 8 slots after the first part of [`find`]
#[derive(Clone, Copy)]
struct Looked {
    /// The upper halves of their hashes
    hash: [u64; 2],
    /// Their new entries in the table, two in each
    new: [u64; 4],
    all: [uint32x4_t; 2],
}

simd_fn! { Neon = "neon";
pub(super) fn find(
    step: usize,
    w: &Window,
    base: u32,
    places: Range<usize>,
    table: &mut Table,
    hits: &mut Hits,
    order: &Order,
) -> usize {
    // Each round goes through 8 slots at once. It has three parts, and does the last one for the round before the last one, then
    // the second one for the last one, then the first one. So none of them has to wait for the one before.
    let size = 8 * step;
    let rounds = places.len().div_ceil(size);
    let slots = vmulq_u16(load128_16(&[0u16, 1, 2, 3, 4, 5, 6, 7]), vdupq_n_u16(step as u16));
    let start = vdupq_n_u32(base.wrapping_add(places.start as u32));
    let (mut p, mut q) = (vaddw_u16(start, vget_low_u16(slots)), vaddw_high_u16(start, slots));
    // The first place of each slot, less `BACK`, for the round before the last one
    let mut here = vaddq_u16(slots, vdupq_n_u16(places.start.wrapping_sub(BACK + 2 * size) as u16));

    // Where the 4 bytes are that begin at the first position of each slot, and the last two of them, for each position
    let slot = vdupq_n_u8(step as u8);
    let four = vmlaq_u8(
        load128(&[0u8, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3, 0, 1, 2, 3]),
        load128(&[0u8, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3]),
        slot,
    );
    let four = [four, vmlaq_u8(four, vdupq_n_u8(4), slot)];
    let first = vmlaq_u8(
        load128(&[2u8, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3, 2, 3]),
        load128(&[0u8, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7]),
        slot,
    );
    let (second, third) = (vaddq_u8(first, vdupq_n_u8(1)), vaddq_u8(first, vdupq_n_u8(2)));
    // 4 copies of the first byte of each number
    let copies = load128(&[0u8, 0, 0, 0, 2, 2, 2, 2, 4, 4, 4, 4, 6, 6, 6, 6]);
    let copies = [copies, vaddq_u8(copies, vdupq_n_u8(8))];
    // If the compiler knows this number, it takes four instructions to subtract it from some places, instead of two.
    let two = vdupq_n_u16(black_box(-2i16) as u16);

    let (mut x, mut y) = (vdupq_n_u32(!0), vdupq_n_u32(!0));
    // The first round only reads an entry and writes the same again.
    let mut a = Looked { hash: [0; 2], new: [table[0] as u64 * 0x1_0000_0001; 4], all: [vdupq_n_u32(table[0]); 2] };
    let (mut n, mut at, mut round) = (0, places.start, 0);
    let mut before = vdupq_n_u16(0);
    loop {
        // What was found has 16 bits then, and the others are negative.
        let offset = vqmovn_high_u32(vqmovn_u32(x), y);
        let same = vceqq_u16(offset, vextq_u16::<7>(before, offset));
        before = offset;
        let set = bits(vbicq_u16(vcgtzq_s16(vreinterpretq_s16_u16(offset)), same));
        let shuffle = load128(&order[set & 0xff]);
        store128_16(part_mut::<_, 8, _>(&mut hits.here, n), pack(here, shuffle));
        store128_16(part_mut::<_, 8, _>(&mut hits.there, n), pack(vsubq_u16(here, offset), shuffle));
        n += set >> 8;
        here = vaddq_u16(here, vdupq_n_u16(size as u16));
        if round > rounds {
            return n;
        }

        // Four loads and three zips take fewer instructions than loads into lanes, which know only simple addresses.
        macro_rules! swap {
            ($slot:literal) => {{
                let index = (a.hash[$slot / 4] >> (16 * ($slot % 4))) as u16 >> (16 - HASH_BITS);
                let new = (a.new[$slot / 2] >> (32 * ($slot % 2))) as u32;
                vsetq_lane_u32::<0>(core::mem::replace(&mut table[index as usize], new), vdupq_n_u32(0))
            }};
        }
        macro_rules! four {
            ($a:literal $b:literal $c:literal $d:literal) => {{
                let (a, b, c, d) = (swap!($a), swap!($b), swap!($c), swap!($d));
                let pair = |a, b| vsliq_n_u64::<32>(vreinterpretq_u64_u32(a), vreinterpretq_u64_u32(b));
                vreinterpretq_u32_u64(vzip1q_u64(pair(a, b), pair(c, d)))
            }};
        }
        let (old, others) = (four!(0 1 2 3), four!(4 5 6 7));
        (x, y) = (vsubq_u32(a.all[0], old), vsubq_u32(a.all[1], others));

        // Each slot takes the position with the largest last two bytes. This is minus its distance from the slot's start.
        let bytes: &[[u8; 16]; 2] = w_at(w, at);
        let bytes = uint8x16x2_t(load128(&bytes[0]), load128(&bytes[1]));
        let (mut distance, mut places) = (vdupq_n_u16(0), four);
        if step != 1 {
            let key = |places| vreinterpretq_u16_u8(vqtbl2q_u8(bytes, places));
            let (x, y) = (key(first), key(second));
            distance = vcgtq_u16(y, x);
            if step == 3 {
                distance = vbslq_u16(vcgtq_u16(key(third), vmaxq_u16(x, y)), two, distance);
            }
            let copy = |copies| vqtbl1q_u8(vreinterpretq_u8_u16(distance), copies);
            places = [vsubq_u8(four[0], copy(copies[0])), vsubq_u8(four[1], copy(copies[1]))];
        }
        let g = vreinterpretq_u32_u8(vqtbl1q_u8(bytes.0, places[0]));
        let h = vreinterpretq_u32_u8(vqtbl2q_u8(bytes, places[1]));
        let factor = vdupq_n_u32(FACTOR);
        let (g, h) = (vmulq_u32(g, factor), vmulq_u32(h, factor));
        const SHIFT: i32 = POSITION_BITS as i32;
        let wide = vreinterpretq_s16_u16(distance);
        let new = vreinterpretq_u32_s32(vsubw_s16(vreinterpretq_s32_u32(p), vget_low_s16(wide)));
        let other = vreinterpretq_u32_s32(vsubw_high_s16(vreinterpretq_s32_u32(q), wide));
        let (new, other) = (vsliq_n_u32::<SHIFT>(new, g), vsliq_n_u32::<SHIFT>(other, h));
        let more = vdupq_n_u32(size as u32);
        (p, q) = (vaddq_u32(p, more), vaddq_u32(q, more));
        let high = vandq_u16(vuzp2q_u16(halves(g), halves(h)), vdupq_n_u16(!0 << (16 - HASH_BITS)));
        let ([i, j], [k, l], all) = (words(new), words(other), [new, other]);
        a = Looked { hash: words(vreinterpretq_u32_u16(high)), new: [i, j, k, l], all };
        at += size;
        round += 1;
    }
}
}

/// The bytes that get compared, as numbers from which the smallest one says how far the match reaches: in the first half, that's
/// 255 minus the last one that isn't in the match, and in the second half, the last one that is.
const REACH: [[u8; 16]; 2] = [
    [255, 254, 253, 252, 251, 250, 249, 248, 247, 246, 245, 244, 243, 242, 241, 240],
    [15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30],
];
/// The same for bytes after those
const NEXT: [[u8; 16]; 2] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31],
];

/// 32 bytes of the window, from a place that has 16 bits, or else only the lowest 16 of them count
#[inline(always)]
fn w_at(w: &Window, at: usize) -> &[[u8; 16]; 2] {
    w[at as u16 as usize..].as_chunks().0.first_chunk().unwrap()
}
/// These numbers for the bytes that differ, and 255 for the others
#[target_feature(enable = "neon")]
#[inline]
fn differences(x: &[[u8; 16]; 2], y: &[[u8; 16]; 2], reach: [uint8x16_t; 2]) -> [uint8x16_t; 2] {
    [
        vorrq_u8(vceqq_u8(load128(&x[0]), load128(&y[0])), reach[0]),
        vorrq_u8(vceqq_u8(load128(&x[1]), load128(&y[1])), reach[1]),
    ]
}
/// Four numbers in one general register
#[inline(always)]
fn four(v: &[u16; 4]) -> u64 {
    v[0] as u64 | (v[1] as u64) << 16 | (v[2] as u64) << 32 | (v[3] as u64) << 48
}

simd_fn! { Neon = "neon";
pub(super) fn compare(w: &Window, step: usize, n: usize, hits: &mut Hits) {
    let reach = [load128(&REACH[0]), load128(&REACH[1])];
    let most = vdup_n_u8(31);
    // To divide by `step`, 1 << 15 stands for 1. For numbers as small as those that matter, nearly 1 is as good.
    let one_slot = vdupq_n_s16(((1 << 15) / step as i32 + 1).min(i16::MAX as i32) as i16);
    let mut last = vdupq_n_u16(hits.here[0]);
    for i in 0..n.div_ceil(8) {
        let (here, there) = (eight(&hits.here, i), eight(&hits.there, i));
        // Four places in one register are faster than four loads. The vectors have to be loaded after that, or else the
        // compiler takes the places from them, which is slower.
        let ([a, b], []) = here.as_chunks::<4>() else { unreachable!() };
        let ([c, d], []) = there.as_chunks::<4>() else { unreachable!() };
        let (a, b, c, d) = (four(a), four(b), four(c), four(d));
        let (here, there) = (load128_16::<[u16; 8]>(here), load128_16::<[u16; 8]>(there));
        let one = |x: &[[u8; 16]; 2], y: &[[u8; 16]; 2]| {
            let [x, y] = differences(x, y, reach);
            vpminq_u8(x, y)
        };
        macro_rules! two {
            ($here:ident $there:ident $shift:literal) => {
                vpminq_u8(
                    one(w_at(w, ($here >> $shift) as usize), w_at(w, ($there >> $shift) as usize)),
                    one(w_at(w, ($here >> ($shift + 16)) as usize), w_at(w, ($there >> ($shift + 16)) as usize)),
                )
            };
        }
        // For each hit, two bytes: the smallest number of each half
        let all = vpminq_u8(vpminq_u8(two!(a c 0), two!(a c 32)), vpminq_u8(two!(b d 0), two!(b d 32)));
        let all = vreinterpretq_u16_u8(all);
        let from = vmvn_u8(vmovn_u16(all));
        let to = vmin_u8(vshrn_n_u16::<8>(all), most);

        let distance = vreinterpretq_s16_u16(vsubq_u16(here, vextq_u16::<7>(last, here)));
        let slots = vmin_u8(vqmovun_s16(vqrdmulhq_s16(distance, one_slot)), vdup_n_u8(FAR as u8));
        last = here;
        let near = vsli_n_u8::<4>(from, slots);
        let offset = vsubq_u16(here, there);
        let far = vsli_n_u8::<3>(vqtbl1_u8(load128(&CHEAPER), vmovn_u16(vclzq_u16(offset))), to);
        store128(eight_mut(&mut hits.reach, i), vzip1q_u8(vcombine_u8(near, near), vcombine_u8(far, far)));
    }
}
}

/// The three ways that each of 16 lanes remembers
#[derive(Clone, Copy)]
struct Ways {
    reach: [uint8x16_t; 3],
    /// Of the second one and the third one
    more: [uint8x16_t; 2],
}

/// The next hit of 16 lanes, 8 of them in each vector. Returns also whether it was worth it, and after which way.
#[target_feature(enable = "neon")]
#[inline]
fn next(ways: Ways, x: uint8x16_t, y: uint8x16_t, slots: uint8x16_t) -> (Ways, uint8x16_t, uint8x16_t) {
    let (near, far) = (vuzp1q_u8(x, y), vuzp2q_u8(x, y));
    let distance = vqtbl1q_u8(slots, vshrq_n_u8::<4>(near));
    let from = vshlq_n_u8::<3>(vandq_u8(near, vdupq_n_u8(15)));
    let to = vandq_u8(far, vdupq_n_u8(!7));
    let Ways { reach: [a, b, c], more: [d, e] } = ways;
    let (a, b, c) = (vqsubq_u8(a, distance), vqsubq_u8(b, distance), vqsubq_u8(c, distance));
    let first = vmaxq_u8(a, from);
    let second = vqaddq_u8(vmaxq_u8(b, from), d);
    let third = vqaddq_u8(vmaxq_u8(c, from), e);
    let way = vcgtq_u8(first, second);
    let least = vminq_u8(first, second);
    let way = vbslq_u8(vcgtq_u8(least, third), vdupq_n_u8(-2i8 as u8), way);
    let least = vminq_u8(least, third);
    let value = vqsubq_u8(far, vdupq_n_u8(COST));
    let (gain, better) = (vqsubq_u8(value, least), vcgtq_u8(value, least));
    let ways = Ways {
        reach: [vbslq_u8(better, to, a), vbslq_u8(better, a, b), vbslq_u8(better, b, c)],
        more: [vbslq_u8(better, gain, d), vqaddq_u8(vbslq_u8(better, d, e), gain)],
    };
    (ways, better, way)
}

/// The vectors of a row
#[inline(always)]
fn vectors(row: &mut Row) -> &mut [[u8; 16]; 4] {
    row.as_flattened_mut().as_chunks_mut().0.first_chunk_mut().unwrap()
}

simd_fn! { Neon = "neon";
pub(super) fn choose(hits: &Hits, step: usize, n: usize, rows: &mut Rows) {
    // The list has one lane after the other. Each row first gets the pairs of its lanes, 8 in each vector.
    for at in 0..n / 8 {
        let rows = eight_mut(&mut rows.both, at);
        for k in 0..LANES / 8 {
            let lane = |i: usize| load128_16(eight(&hits.reach, at + (8 * k + i) * (n / 8)));
            let mut v = [lane(0), lane(1), lane(2), lane(3), lane(4), lane(5), lane(6), lane(7)];
            macro_rules! zip {
                ($($i:literal)*) => { v = [$(vzip1q_u16(v[$i], v[$i + 4]), vzip2q_u16(v[$i], v[$i + 4])),*] };
            }
            zip!(0 1 2 3);
            zip!(0 1 2 3);
            zip!(0 1 2 3);
            macro_rules! put {
                ($($i:literal)*) => { $(store128_16(&mut vectors(&mut rows[$i])[k], v[$i]);)* };
            }
            put!(0 1 2 3 4 5 6 7);
        }
    }
    let slots = load128(&DISTANCES[step % 4]);
    let ways = Ways { reach: [vdupq_n_u8(0); 3], more: [vdupq_n_u8(!0); 2] };
    let (mut a, mut b) = (ways, ways);
    for row in rows.both.iter_mut().take(n) {
        let row = vectors(row);
        let (better, others, way, other);
        (a, better, way) = next(a, load128(&row[0]), load128(&row[1]), slots);
        (b, others, other) = next(b, load128(&row[2]), load128(&row[3]), slots);
        store128(&mut row[0], better);
        store128(&mut row[1], others);
        store128(&mut row[2], way);
        store128(&mut row[3], other);
    }
}
}

simd_fn! { Neon = "neon";
pub(super) fn trace(n: usize, rows: &mut Rows) {
    let zero = vdupq_n_u8(0);
    let (mut way, mut taken, mut ways, mut others) = (zero, zero, zero, zero);
    // Whether the hit of a row is on the way, and the way before it. After 8 rows, the bits are those of all of them.
    let step = |way: &mut uint8x16_t, taken: &mut uint8x16_t, better: &[u8; 16], next: &[u8; 16], to: &mut [u8; 16]| {
        let better = load128(better);
        let set = vcgtq_s8(vreinterpretq_s8_u8(*way), vreinterpretq_s8_u8(better));
        *way = vbslq_u8(set, load128(next), vsubq_u8(*way, better));
        *taken = vsliq_n_u8::<1>(set, *taken);
        store128(to, *taken);
    };
    for i in (0..n).rev() {
        no_unrolling();
        let row = vectors(&mut rows.both[i % (HITS / LANES)]);
        let ([to, other], []) = rows.taken[i / 8 % (HITS / LANES / 8)].as_chunks_mut() else { unreachable!() };
        step(&mut way, &mut taken, &row[0], &row[2], to);
        step(&mut ways, &mut others, &row[1], &row[3], other);
    }
}
}

simd_fn! { Neon = "neon";
pub(super) fn collect(b: &Batch, to: usize, n: usize, work: &mut Work, found: &mut Found) {
    let Work { hits, rows, chosen, order, ones } = work;
    let Chosen { here, there, reach, end, long } = chosen;
    // Copy what was chosen, 8 hits at a time.
    let mut m = 0;
    for lane in 0..LANES {
        for (k, taken) in rows.taken.iter().take(n / 8).enumerate() {
            let (from, set) = (lane * (n / 8) + k, taken[lane] as usize);
            let shuffle = load128(&order[set]);
            store128_16(part_mut::<_, 8, _>(here, m), pack(load128_16(eight(&hits.here, from)), shuffle));
            store128_16(part_mut::<_, 8, _>(there, m), pack(load128_16(eight(&hits.there, from)), shuffle));
            store128_16(part_mut::<_, 8, _>(reach, m), pack(load128_16(eight(&hits.reach, from)), shuffle));
            m += ones[set] as usize;
        }
    }
    // What fills the last vector gets left out.
    *part_mut::<_, 8, _>(reach, m) = [[0; 2]; 8];

    // Where they end, and which ones go on
    let number = |i: u16| i as usize & (CHOSEN.next_power_of_two() / 2 - 1);
    let mut count = 0;
    let mut numbers = load128_16(&[0u16, 1, 2, 3, 4, 5, 6, 7]);
    for i in 0..m.div_ceil(8) {
        let to = vshrq_n_u16::<11>(load128_16(eight(reach, i)));
        store128_16(eight_mut(end, i), vaddq_u16(load128_16(eight(here, i)), to));
        let set = bits(vceqq_u16(to, vdupq_n_u16(31)));
        store128_16(part_mut::<_, 8, _>(long, count), pack(numbers, load128(&order[set & 0xff])));
        count += set >> 8;
        numbers = vaddq_u16(numbers, vdupq_n_u16(8));
    }
    // See where those really end. A long match often has others in it. Only the last one of them can go on behind it: the others
    // had a new offset behind them.
    let (next, mut done, mut k) = ([load128(&NEXT[0]), load128(&NEXT[1])], 0, 0);
    while k < count {
        let mut i = number(long[number(k as u16)]);
        k += 1;
        let mut at = end[i] as usize;
        // This has to be a branch: then hardly any match waits for the end of the one before.
        if at <= done {
            cold_path();
            while k < count && end[number(long[number(k as u16)])] as usize <= done {
                i = number(long[number(k as u16)]);
                k += 1;
            }
            at = done;
        }
        let far = here[i].wrapping_sub(there[i]) as usize;
        // Whether 32 bytes are the same is a branch, too. So the next ones don't have to wait for that, either.
        while at + 1 < to {
            let [x, y] = differences(w_at(b.window, at + 1), w_at(b.window, at + 1 - far), next);
            let same = vminvq_u8(vminq_u8(x, y));
            if same != 255 {
                at += same as usize;
                break;
            }
            at += 32;
        }
        end[i] = at as u16;
        done = at;
    }

    // These places are the last ones that aren't in the match, or that are in it, so less by 1 than its start and end. No match
    // starts earlier than `least`, so if the last one of the batch before ends there, that is far enough away.
    let (shift, least) = (b.shift.wrapping_add(1), (b.from - BACK) as i32);
    let before = (found.end[found.count].wrapping_sub(shift) as i32).max(least) as u16;

    // Each match starts where all before it have ended, if that is later, and has to have 3 bytes then.
    let (mut most, zero) = (vdupq_n_u16(before), vdupq_n_u16(0));
    let limit = vdupq_n_u16((b.limit - 1) as u16);
    let mut last = found.count;
    for i in 0..m.div_ceil(8) {
        let load = |list: &[u16; CHOSEN]| load128_16(eight(list, i));
        let (place, to, distance) = (load(here), vminq_u16(load(end), limit), vsubq_u16(load(here), load(there)));
        let from = vaddq_u16(place, vandq_u16(load128_16(eight(reach, i)), vdupq_n_u16(15)));
        // The largest end up to each one
        let ends = vmaxq_u16(to, vextq_u16::<7>(zero, to));
        let ends = vmaxq_u16(ends, vextq_u16::<6>(zero, ends));
        let ends = vmaxq_u16(ends, vextq_u16::<4>(zero, ends));
        let ends = vmaxq_u16(ends, vdupq_laneq_u16::<7>(most));
        let from = vmaxq_u16(from, vextq_u16::<7>(most, ends));
        most = ends;
        let set = bits(vcgtq_u16(vqsubq_u16(to, from), vdupq_n_u16(2)));
        let shuffle = load128(&order[set & 0xff]);
        widen(&mut found.start[last + 1..], pack(from, shuffle), shift);
        widen(&mut found.end[last + 1..], pack(to, shuffle), shift);
        widen(&mut found.offset[last + 1..], pack(distance, shuffle), 0);
        last += set >> 8;
    }
    found.count = last;
}
}

/// Puts 8 numbers into a list, with `add` added to each.
#[target_feature(enable = "neon")]
#[inline]
fn widen(to: &mut [u32], v: uint16x8_t, add: u32) {
    let ([x, y], []) = to.first_chunk_mut::<8>().unwrap().as_chunks_mut::<4>() else { unreachable!() };
    store128_32(x, vaddw_u16(vdupq_n_u32(add), vget_low_u16(v)));
    store128_32(y, vaddw_high_u16(vdupq_n_u32(add), v));
}
