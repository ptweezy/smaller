//! The passes with AVX2. See [`plain`](super::plain) for what they do.
use super::*;
use crate::mem::{load128, load256, store128, store256};
use core::arch::x86_64::*;

simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    /// Finds the matches of a batch, and returns where it ends. If they aren't needed, it only fills the table.
    pub(super) fn passes(step: usize, known: bool, b: &Batch, base: u32, table: &mut Table, lists: &mut Lists, found: &mut Found) -> usize {
        let to = b.limit.min(b.from + BATCH);
        let n = find(step, b, base, to, table, lists);
        if !known {
            compare(b, n, lists);
            let rows = fill(n, lists);
            prof!(choose, choose(cost(b), rows, lists));
            prof!(choose, trace(rows, lists));
            prof!(write, collect(b, rows, lists, found));
            count!(hits, n);
        }
        to
    }
}

/// `N` numbers from the place `at + more` in a list. `at` has to be below the largest power of two that fits in the list, so
/// taking only the bits below it changes nothing, and nothing has to be checked.
#[inline(always)]
fn part<T, const N: usize, const LEN: usize>(list: &[T; LEN], at: usize, more: usize) -> &[T; N] {
    debug_assert!(at < LEN.next_power_of_two() / 2);
    list[(at & (LEN.next_power_of_two() / 2 - 1)) + more..].first_chunk().unwrap()
}
#[inline(always)]
fn part_mut<T, const N: usize, const LEN: usize>(list: &mut [T; LEN], at: usize, more: usize) -> &mut [T; N] {
    debug_assert!(at < LEN.next_power_of_two() / 2);
    list[(at & (LEN.next_power_of_two() / 2 - 1)) + more..].first_chunk_mut().unwrap()
}

#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn all8(v: u8) -> __m256i {
    _mm256_set1_epi8(v as i8)
}
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn all16(v: u16) -> __m256i {
    _mm256_set1_epi16(v as i16)
}
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn all32(v: u32) -> __m256i {
    _mm256_set1_epi32(v as i32)
}

/// Does what `plain::find` does.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
pub(super) fn find(step: usize, b: &Batch, base: u32, to: usize, table: &mut Table, lists: &mut Lists) -> usize {
    let (step, bytes) = if lists.long { LONG } else { (step, NEXT) };
    let (mut hits, mut from, mut left) =
        (0, b.from, ((to - b.from) as u32).div_ceil((16 * step as u32).max(1)) as usize);
    lists.away[15] = 0;
    loop {
        let rounds = left.min(SLOTS / 16);
        prof!(select, select(step, bytes, b, base, from, rounds, lists));
        prof!(look_up, look_up(rounds, table, lists));
        prof!(check, hits = gather(step, from, rounds, lists, hits));
        from += SLOTS * step;
        left -= rounds;
        if left == 0 {
            return hits;
        }
    }
}

/// Picks one position of each slot, for `rounds` times 16 slots, and finds out where it is in the table, and what gets there.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
fn select(step: usize, bytes: u32, b: &Batch, base: u32, from: usize, rounds: usize, lists: &mut Lists) {
    let steps = all32(step as u32);
    // Where the 8 slots start. The numbers 0 to 7 are the start of what leaves 16 bytes where they are.
    let starts = _mm256_mullo_epi32(_mm256_cvtepu8_epi32(load128(&lists.order[255])), steps);
    // The position after the next one of each slot's first one
    let mut third = _mm256_add_epi32(all32(base.wrapping_add(from as u32 + 2)), starts);
    // Where 4 slots have the 4 bytes of up to 3 positions. If there are fewer, the last one is there again.
    let each = _mm256_broadcastsi128_si256(_mm_setr_epi32(0, 0x0101_0101, 0x0202_0202, 0x0303_0303));
    let x = _mm256_add_epi32(_mm256_mullo_epi32(each, steps), all32(bytes));
    let y = _mm256_add_epi8(x, all8((step / 2) as u8));
    let z = _mm256_add_epi8(x, all8((step - 1) as u8));
    let mut at = from;
    for [lows, highs] in lists.slots.iter_mut().take(2 * rounds) {
        let load = |at: usize| load128(b.window[at as u16 as usize..].first_chunk::<16>().unwrap());
        let v = _mm256_set_m128i(load(at + 4 * step), load(at));
        let [x, y, z] = [x, y, z].map(|places| _mm256_shuffle_epi8(v, places));
        let bytes = _mm256_max_epu32(_mm256_max_epu32(x, y), z);
        // Minus 2 where the first position wins, minus 1 where the second one does
        let (x, y) = (_mm256_cmpeq_epi32(bytes, x), _mm256_cmpeq_epi32(bytes, y));
        let place = _mm256_add_epi32(third, _mm256_add_epi32(_mm256_or_si256(x, y), x));
        let new = _mm256_add_epi32(_mm256_slli_epi32::<{ POSITION_BITS as i32 }>(bytes), place);
        let hash = _mm256_mullo_epi32(bytes, all32(FACTOR));
        store256(lows, _mm256_unpacklo_epi32(new, hash));
        store256(highs, _mm256_unpackhi_epi32(new, hash));
        third = _mm256_add_epi32(third, _mm256_slli_epi32::<3>(steps));
        at += 8 * step;
    }
}

/// Exchanges the entries for those that are in the table, one after the other, and writes down minus the offsets, limited to
/// 16 bits.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
fn look_up(rounds: usize, table: &mut Table, lists: &mut Lists) {
    let mut exchange = |slot: u64| {
        let entry = &mut table[(slot >> (64 - TABLE_BITS)) as usize];
        core::mem::replace(entry, slot as u32) as i32
    };
    let mut two = |slots: &[u64; 2]| {
        let old = _mm_insert_epi32::<2>(_mm_cvtsi32_si128(exchange(slots[0])), exchange(slots[1]));
        _mm_castsi128_ps(_mm_sub_epi32(old, load128(slots)))
    };
    for ([[a, c], [b, d]], away) in lists.slots.iter().zip(lists.away[16..].as_chunks_mut::<8>().0).take(2 * rounds) {
        let (a, b, c, d) = (two(a), two(b), two(c), two(d));
        let (v, w) = (_mm_shuffle_ps::<0x88>(a, b), _mm_shuffle_ps::<0x88>(c, d));
        store128(away, _mm_packs_epi32(_mm_castps_si128(v), _mm_castps_si128(w)));
    }
}

/// Adds the hits to the list, and returns its new length.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
fn gather(step: usize, from: usize, rounds: usize, lists: &mut Lists, mut hits: usize) -> usize {
    let Lists { away, start, offset, order, .. } = lists;
    let slots = _mm256_cvtepu8_epi16(load128(&order[255])); // 0 to 15
    let first = all16((from + step - 1 - BACK) as u16);
    let mut here = _mm256_add_epi16(first, _mm256_mullo_epi16(slots, all16(step as u16)));
    for i in 0..rounds {
        let back = load256(part::<_, 16, _>(away, 16 * i, 16));
        let same = _mm256_cmpeq_epi16(back, load256(part::<_, 16, _>(away, 16 * i, 15)));
        // This is right for -32767 to -1, because there is no 32768: that is -32768 again.
        let valid = _mm256_cmpgt_epi16(_mm256_abs_epi16(back), back);
        let good = _mm256_andnot_si256(same, valid);
        let set = _mm256_movemask_epi8(_mm256_packs_epi16(good, good)) as u32;
        let (low, high) = (set as u8, (set >> 16) as u8);
        let order = _mm256_set_m128i(load128(&order[high as usize]), load128(&order[low as usize]));
        let next = hits + low.count_ones() as usize;
        let places = _mm256_shuffle_epi8(here, order);
        let there = _mm256_shuffle_epi8(_mm256_add_epi16(here, back), order);
        store128(part_mut::<_, 8, _>(start, hits, AHEAD), _mm256_castsi256_si128(places));
        store128(part_mut::<_, 8, _>(offset, hits, 0), _mm256_castsi256_si128(there));
        store128(part_mut::<_, 8, _>(start, next, AHEAD), _mm256_extracti128_si256::<1>(places));
        store128(part_mut::<_, 8, _>(offset, next, 0), _mm256_extracti128_si256::<1>(there));
        hits = next + high.count_ones() as usize;
        here = _mm256_add_epi16(here, all16(16 * step as u16));
    }
    // If there is a next part, this one was complete.
    away[15] = away[15 + SLOTS];
    hits
}

/// Does what `plain::compare` does.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
pub(super) fn compare(b: &Batch, n: usize, lists: &mut Lists) {
    lists.start[AHEAD - 1] = lists.start[AHEAD];
    let (mut from, mut left) = (0, n.div_ceil(16));
    loop {
        let rounds = left.min(PART / 16);
        prof!(compare, same(b, from, rounds, lists));
        prof!(measure, measure(from, rounds, lists));
        from += PART;
        left -= rounds;
        if left == 0 {
            return;
        }
    }
}

/// Finds out which of the 32 bytes are the same for each hit.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
fn same(b: &Batch, from: usize, rounds: usize, lists: &mut Lists) {
    let load = |at: u16| load256(b.window[at as usize..].first_chunk::<32>().unwrap());
    for (i, equal) in lists.equal.as_flattened_mut().as_chunks_mut::<2>().0.iter_mut().enumerate().take(16 / 2 * rounds)
    {
        no_unrolling();
        let here = part::<_, 2, _>(&lists.start, from + 2 * i, AHEAD);
        let there = part::<_, 2, _>(&lists.offset, from + 2 * i, 0);
        let one = |i: usize| _mm256_movemask_epi8(_mm256_cmpeq_epi8(load(here[i]), load(there[i]))) as u32;
        *equal = [one(0), one(1)];
    }
}

/// [`NEARER`] as a table for the upper 4 bits of an offset. Those below `NEAREST` get 2 more.
const NEAREST: u16 = 1 << 6;
const _: () = assert!(NEARER[(NEAREST - 1).leading_zeros() as usize] - NEARER[NEAREST.leading_zeros() as usize] == 2);
const fn nearer() -> [u8; 16] {
    let (mut table, mut i) = ([0; 16], 0);
    while i < 16 {
        table[i] = NEARER[((i << 11 | NEAREST as usize) as u16).leading_zeros() as usize];
        i += 1;
    }
    table
}

/// Turns the results of `same` into matches.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
fn measure(from: usize, rounds: usize, lists: &mut Lists) {
    let Lists { equal, start, offset: offsets, both, .. } = lists;
    // The number of the highest bit, plus 127, because that is what the exponent of a floating-point number is, or 0
    let highest = |v| _mm256_srli_epi32::<23>(_mm256_castps_si256(_mm256_cvtepi32_ps(v)));
    let nearer = _mm256_broadcastsi128_si256(load128(&const { nearer() }));
    for (i, equal) in equal.as_chunks::<4>().0.iter().enumerate().take(rounds) {
        let at = from + 16 * i;
        // Packing moves what comes from hits 4 to 7 behind what comes from 8 to 11, so that has to be so here, too.
        let equal = [0, 1].map(|i| _mm256_set_m128i(load128(&equal[i + 2]), load128(&equal[i])));
        // The highest bit below BACK that isn't set
        let before = equal.map(|e| highest(_mm256_andnot_si256(e, all32((1 << BACK) - 1))));
        let before = _mm256_subs_epu16(_mm256_packus_epi32(before[0], before[1]), all16(127));
        // The lowest one from there on
        let after = equal.map(|e| {
            let e = _mm256_srli_epi32::<{ BACK as i32 }>(e);
            highest(_mm256_andnot_si256(e, _mm256_add_epi32(e, all32(1))))
        });
        let after = _mm256_sub_epi16(_mm256_packus_epi32(after[0], after[1]), all16(127 - (BACK as u16 - 1)));

        let here = load256(part::<_, 16, _>(start, at, AHEAD));
        let distance = _mm256_sub_epi16(here, load256(part::<_, 16, _>(start, at, AHEAD - 1)));
        let offset = _mm256_sub_epi16(here, load256(part::<_, 16, _>(offsets, at, 0)));
        let near = _mm256_add_epi16(_mm256_slli_epi16::<3>(_mm256_min_epu16(distance, all16(31))), before);
        let nearer = _mm256_shuffle_epi8(nearer, _mm256_srli_epi16::<11>(offset));
        let nearest = _mm256_slli_epi16::<1>(_mm256_cmpgt_epi16(all16(NEAREST), offset));
        let far = _mm256_sub_epi16(_mm256_add_epi16(_mm256_slli_epi16::<3>(after), nearer), nearest);

        store256(part_mut::<_, 16, _>(offsets, at, 0), offset);
        store256(part_mut::<_, 16, _>(both, at, 0), _mm256_add_epi16(near, _mm256_slli_epi16::<8>(far)));
    }
}

/// Puts at least one hit behind the list that is never worth it, and enough of them to fill all lanes. Returns how many each
/// lane has.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[inline]
fn fill(n: usize, lists: &mut Lists) -> usize {
    let rows = (n / (LANES * ROWS) + 1) * ROWS;
    let mut i = n;
    loop {
        no_unrolling();
        store256(part_mut::<_, 16, _>(&mut lists.both, i, 0), _mm256_setzero_si256());
        i += 16;
        if i >= rows * LANES {
            return rows;
        }
    }
}

/// Does what `plain::choose` does.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
pub(super) fn choose(cost: u8, rows: usize, lists: &mut Lists) {
    let Lists { both, rows: next, choice, .. } = lists;
    let zero = _mm256_setzero_si256();
    let (cost, eights) = (all8(cost), all8(!7));
    let mut reach = [zero; 3];
    let mut more = [all8(255); 2];
    for i in 0..rows / ROWS {
        // The next rows of all lanes, from the list, which has all rows of the first lane, then those of the second, and so on
        for (lane, to) in next.iter_mut().enumerate().take(LANES / 2) {
            no_unrolling();
            let part = |lane: usize| load128(part::<_, 8, _>(both, ROWS * i + lane * rows, 0));
            store256(to, _mm256_set_m128i(part(lane + LANES / 2), part(lane)));
        }
        // This takes four steps, and each one puts the first 8 of 16 vectors between the others. After that, the first vector
        // has the first byte of each one, and so on.
        for k in 0..4 * 8 {
            no_unrolling();
            let from = 2 * k - k % 8;
            let (v, w) = (load256(&next[from]), load256(&next[from + 8]));
            store256(&mut next[2 * k + 16], _mm256_unpacklo_epi8(v, w));
            store256(&mut next[2 * k + 17], _mm256_unpackhi_epi8(v, w));
        }
        let choice = part_mut::<_, ROWS, _>(choice, ROWS * i, 0);
        for ([near, far], choice) in next[4 * 16..].as_chunks::<2>().0.iter().zip(choice) {
            let (near, far) = (load256(near), load256(far));
            let distance = _mm256_and_si256(near, eights);
            let from = _mm256_slli_epi16::<3>(_mm256_and_si256(near, all8(7)));
            let r = [
                _mm256_subs_epu8(reach[0], distance),
                _mm256_subs_epu8(reach[1], distance),
                _mm256_subs_epu8(reach[2], distance),
            ];
            let first = _mm256_max_epu8(r[0], from);
            let second = _mm256_adds_epu8(_mm256_max_epu8(r[1], from), more[0]);
            let third = _mm256_adds_epu8(_mm256_max_epu8(r[2], from), more[1]);
            let least = _mm256_min_epu8(first, _mm256_min_epu8(second, third));
            let gain = _mm256_subs_epu8(_mm256_subs_epu8(far, cost), least);
            let not = _mm256_cmpeq_epi8(gain, zero);
            let (is_first, is_second) = (_mm256_cmpeq_epi8(least, first), _mm256_cmpeq_epi8(least, second));
            let way = _mm256_andnot_si256(is_first, _mm256_add_epi8(all8(2), is_second));
            store256(choice, _mm256_or_si256(way, not));

            // `not` is where nothing changes, and there, `gain` is 0.
            let change = |new, old| _mm256_blendv_epi8(new, old, not);
            reach = [change(_mm256_and_si256(far, eights), r[0]), change(r[0], r[1]), change(r[1], r[2])];
            more = [
                _mm256_or_si256(_mm256_and_si256(not, more[0]), gain),
                _mm256_adds_epu8(change(more[0], more[1]), gain),
            ];
        }
    }
}

/// Does what `plain::trace` does.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
pub(super) fn trace(mut row: usize, lists: &mut Lists) {
    let zero = _mm256_setzero_si256();
    let (mut way, mut bits) = (zero, zero);
    while row != 0 {
        row -= 1;
        let choice = load256(&lists.choice[row % (HITS / LANES)]);
        let worth_it = _mm256_cmpgt_epi8(choice, all8(!0));
        let take = _mm256_and_si256(worth_it, _mm256_cmpeq_epi8(way, zero));
        way = _mm256_blendv_epi8(_mm256_add_epi8(way, worth_it), choice, take);
        bits = _mm256_sub_epi8(_mm256_add_epi8(bits, bits), take);
        // This is only complete after every eighth row, but a branch would cost more.
        store256(&mut lists.chosen[row % (HITS / LANES) / 8], bits);
    }
}

/// Does what `plain::collect` does.
#[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
#[cfg_attr(feature = "prof", inline(never))]
pub(super) fn collect(b: &Batch, rows: usize, lists: &mut Lists, found: &mut Found) {
    let Lists { start: starts, both: ends, offset: offsets, chosen, order, long, open, .. } = lists;
    // Moves those that were chosen to the start of the lists, with their first byte and their end so far, and makes a list of
    // those that may go on
    let (mut n, mut count) = (0, 0);
    for lane in 0..LANES {
        let mut row = 0;
        while row < rows {
            let i = lane * rows + row;
            let set = chosen[row / 8 % (HITS / LANES / 8)][lane];
            let both = load128(part::<_, 8, _>(ends, i, 0));
            let at = _mm_add_epi16(load128(part::<_, 8, _>(starts, i, AHEAD)), _mm_set1_epi16(1));
            let start = _mm_add_epi16(at, _mm_and_si128(both, _mm_set1_epi16(7)));
            let length = _mm_srli_epi16::<11>(both);
            let end = _mm_add_epi16(at, length);
            let offset = load128(part::<_, 8, _>(offsets, i, 0));
            let all = _mm_cmpeq_epi16(length, _mm_set1_epi16(31));
            let moves = load128(&order[set as usize]);
            store128(part_mut::<_, 8, _>(starts, n, AHEAD), _mm_shuffle_epi8(start, moves));
            store128(part_mut::<_, 8, _>(ends, n, 0), _mm_shuffle_epi8(end, moves));
            store128(part_mut::<_, 8, _>(offsets, n, 0), _mm_shuffle_epi8(offset, moves));
            let all = _mm_movemask_epi8(_mm_packs_epi16(_mm_shuffle_epi8(all, moves), all)) as u32;
            let all = _bzhi_u32(all, set.count_ones()) as u8;
            // The entries of `order` have the numbers in the upper 7 bits, too.
            let numbers = _mm_srli_epi16::<9>(load128(&order[all as usize]));
            store128(part_mut::<_, 8, _>(open, count, 0), _mm_add_epi16(numbers, _mm_set1_epi16(n as i16)));
            count += all.count_ones() as usize;
            n += set.count_ones() as usize;
            row += 8;
        }
    }

    // The last eight may have more. They are never worth it.
    *part_mut::<_, 8, _>(ends, n, 0) = [0; 8];

    // Follow them to where they really end.
    let load = |at: usize| load256(b.window[at as u16 as usize..].first_chunk::<32>().unwrap());
    let mut done = 0;
    for i in open.iter().take(count) {
        let i = *i as usize % HITS;
        let mut at = ends[i] as usize;
        loop {
            let there = load(at.wrapping_sub(offsets[i] as usize));
            let same = _mm256_movemask_epi8(_mm256_cmpeq_epi8(load(at), there)) as u32;
            at += same.trailing_ones() as usize;
            if same != !0 || at >= b.limit {
                break;
            }
            // Only here, so that most matches don't have to wait for the one before them
            at = at.max(done);
        }
        done = done.max(at);
        ends[i] = at as u16;
    }

    // Each one starts where all before it have ended, if that is later, and is left out if fewer than 3 bytes remain.
    let all16 = |v: usize| _mm_set1_epi16(v as i16);
    // None starts in front of this place.
    let last = found.end[found.count].wrapping_sub(b.shift) as i32;
    let mut done = all16(last.max((b.from - BACK + 1) as i32) as usize);
    let zero = _mm_setzero_si128();
    let mut sum = zero;
    let mut to = found.count + 1;
    let mut i = 0;
    loop {
        let end = _mm_min_epu16(load128(part::<_, 8, _>(ends, i, 0)), all16(b.limit));
        // The largest end of all up to each one
        let most = _mm_max_epu16(end, _mm_bslli_si128::<2>(end));
        let most = _mm_max_epu16(most, _mm_bslli_si128::<4>(most));
        let most = _mm_max_epu16(_mm_max_epu16(most, _mm_bslli_si128::<8>(most)), done);
        let start = _mm_max_epu16(load128(part::<_, 8, _>(starts, i, AHEAD)), _mm_alignr_epi8::<14>(most, done));
        done = _mm_shuffle_epi8(most, all16(0x0f0e));
        let good = _mm_cmpeq_epi16(_mm_max_epu16(end, _mm_add_epi16(start, all16(MIN_MATCH))), end);
        // No match counts for more than 255 bytes, and one with 32768 or more doesn't count.
        let length = _mm_and_si128(_mm_sub_epi16(end, start), good);
        sum = _mm_add_epi64(sum, _mm_sad_epu8(_mm_packus_epi16(length, zero), zero));
        let set = _mm_movemask_epi8(_mm_packs_epi16(good, good)) as u8;
        let order = load128(&order[set as usize]);
        let put = |list: &mut [u32; MATCHES], v, shift: u32| {
            let v = _mm256_cvtepu16_epi32(_mm_shuffle_epi8(v, order));
            store256(list[to..].first_chunk_mut::<8>().unwrap(), _mm256_add_epi32(v, all32(shift)));
        };
        put(&mut found.start, start, b.shift);
        put(&mut found.end, end, b.shift);
        put(&mut found.offset, load128(part::<_, 8, _>(offsets, i, 0)), 0);
        to += set.count_ones() as usize;
        i += 8;
        if i >= n {
            let count = to - 1 - found.count;
            found.count += count;
            *long = _mm_cvtsi128_si64(sum) as usize > average(*long) * count;
            return;
        }
    }
}

#[cfg(test)]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
    /// Does each pass of a batch twice, and compares the results.
    pub(super) fn compare_with_plain(step: usize, b: &Batch, base: u32, fast: (&mut Table, &mut Lists, &mut Found), slow: (&mut Table, &mut Lists, &mut Found), what: &str) -> usize {
        let (table, lists, found) = fast;
        let (plain_table, plain, other) = slow;
        let to = b.limit.min(b.from + BATCH);
        let n = find(step, b, base, to, table, lists);
        assert_eq!(n, plain::find(step, b, base, to, plain_table, plain), "{what}");
        assert!(*table == *plain_table, "{what}");
        assert_eq!(lists.start[AHEAD..][..n], plain.start[AHEAD..][..n], "{what}");
        assert_eq!(lists.offset[..n], plain.offset[..n], "{what}");
        compare(b, n, lists);
        plain::compare(b, n, plain);
        for i in 0..n {
            let hit = |l: &Lists| [l.offset[i], l.both[i]];
            assert_eq!(hit(lists), hit(plain), "{what}, hit {i} of {n}");
        }
        let rows = fill(n, lists);
        plain.both[..rows * LANES].copy_from_slice(&lists.both[..rows * LANES]);
        choose(cost(b), rows, lists);
        plain::choose(cost(b), rows, plain);
        assert!(lists.choice[..rows] == plain.choice[..rows], "{what}");
        trace(rows, lists);
        plain::trace(rows, plain);
        assert!(lists.chosen[..rows / 8] == plain.chosen[..rows / 8], "{what}");
        let last = found.count;
        other.count = last;
        other.end[last] = found.end[last];
        collect(b, rows, lists, found);
        plain::collect(b, rows, plain, other);
        let matches = |f: &Found| (last..=f.count).map(|i| [f.start[i], f.end[i], f.offset[i]]).collect::<alloc::vec::Vec<_>>();
        assert_eq!(matches(found)[1..], matches(other)[1..], "{what}");
        assert_eq!(lists.long, plain.long, "{what}");
        to
    }
}
