//! The replay for AVX2, with groups of 16 records
use super::super::store::GROUP;
use super::groups::*;
use super::*;
use crate::mem::*;
use core::arch::x86_64::*;

const G: usize = 16;
/// If more than so many of 2^15 symbols are matches of more than 16 or 32 bytes, all groups get the longer copies, because the CPU
/// can't guess which ones need them.
const OFTEN: [u32; 2] = [(1 << 15) / 14, (1 << 15) / 20];
/// Bits of `List::short`: for copies of 32 bytes, and of 16
const OVER: [u32; 2] = [0x00ff_00ff, 0xff00_ff00];

/// Where the output of a group goes, and where it comes from
#[repr(C, align(64))]
struct List {
    /// For each record: where its match comes from, and where it goes
    moves: [[u16; 2]; G],
    /// The literals
    text: [u32; G],
    /// Where they go, and the lengths of the matches. These are for records 0, 8, 1, 9, 2, 10 ... 7, 15.
    start: [u16; G],
    len: [u16; G],
    /// One bit for each record: whether it needs more than one copy of 32 bytes, or of 16 (see [`OVER`])
    short: u32,
}

/// Where record k is in a vector of 16-bit numbers. In this order, two vectors of 32-bit numbers, for records 0 to 7 and 8 to 15,
/// can be split and put together at the least cost.
const fn place(k: usize) -> usize {
    (if k < 8 { 2 * k } else { 2 * k - 15 }) % 16
}

macro_rules! features {
    ($($f:item)*) => {$(
        #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
        $f
    )*};
}

features! {
    #[inline]
    fn set(v: u32) -> __m256i {
        _mm256_set1_epi16(v as i16)
    }

    /// The lower halves of all numbers in a and b, taking turns, and the upper ones
    #[inline]
    fn low(a: __m256i, b: __m256i) -> __m256i {
        _mm256_blend_epi16::<0xaa>(a, _mm256_slli_epi32::<16>(b))
    }
    #[inline]
    fn high(a: __m256i, b: __m256i) -> __m256i {
        _mm256_blend_epi16::<0xaa>(_mm256_srli_epi32::<16>(a), b)
    }

    /// Finds out what the records of a group do, whose output starts at `at`. Returns how many bytes that is.
    #[inline]
    fn prepare(t: &Large, e: &[u32; G], c: &[u32; G], at: u32, l: &mut List) -> u32 {
        #[rustfmt::skip]
        let second = _mm256_setr_epi8(
            1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1,
            1, -1, -1, -1, 5, -1, -1, -1, 9, -1, -1, -1, 13, -1, -1, -1,
        );
        #[rustfmt::skip]
        let not3 = _mm256_setr_epi8(
            0, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        );
        // `offset_x` for both kinds of records: the one for matches, and the one that tells if there is another literal
        let x = |i: usize| {
            let v = t.offset_x[c[i] as u8 as usize];
            let (a, b) = (v as u32, (v >> 32) as u32);
            (a as u64 | (b as u64) << 32) as i64
        };
        let four = |i: usize| _mm256_castsi256_ps(_mm256_setr_epi64x(x(i), x(i + 1), x(i + 4), x(i + 5)));
        let (a0, a1, b0, b1) = (four(0), four(2), four(8), four(10));
        let first = |a, b| _mm256_castps_si256(_mm256_shuffle_ps::<0x88>(a, b));
        let other = |a, b| _mm256_castps_si256(_mm256_shuffle_ps::<0xdd>(a, b));
        let (x0, x1) = (first(a0, a1), first(b0, b1));
        let third = high(other(a0, a1), other(b0, b1));

        let (e, c) = (e.as_chunks::<8>().0, c.as_chunks::<8>().0);
        let ((e0, e1), (c0, c1)) = ((load256(&e[0]), load256(&e[1])), (load256(&c[0]), load256(&c[1])));
        let (el, eh) = (low(e0, e1), high(e0, e1));

        // The offsets (see `offset_x`)
        let extra = |c, x| {
            let c = _mm256_sllv_epi32(c, _mm256_and_si256(x, _mm256_set1_epi32(0xff)));
            _mm256_srlv_epi32(c, _mm256_shuffle_epi8(x, second))
        };
        let offset = _mm256_add_epi16(low(extra(c0, x0), extra(c1, x1)), high(x0, x1));
        // The number of literals and the length. For a long match, they are 3 and the length - 3,
        let no_offset = _mm256_and_si256(el, set(NO_OFFSET));
        let none = _mm256_cmpgt_epi16(no_offset, _mm256_setzero_si256());
        let num = _mm256_and_si256(_mm256_srli_epi16::<6>(el), set(3));
        let more = _mm256_srli_epi16::<8>(_mm256_and_si256(third, no_offset)); // another literal
        let len = _mm256_andnot_si256(none, _mm256_srli_epi16::<8>(eh));
        let size = _mm256_add_epi16(_mm256_add_epi16(num, len), more);
        // which now become 0 and the length.
        let literals = _mm256_add_epi16(_mm256_shuffle_epi8(not3, num), more);
        // Matches that the tables couldn't resolve
        let stuck = _mm256_srai_epi16::<15>(_mm256_slli_epi16::<2>(el));
        let offset = _mm256_blendv_epi8(offset, _mm256_sub_epi16(high(c0, c1), set(0xffff)), stuck);
        let one_more = _mm256_srli_epi16::<15>(_mm256_and_si256(stuck, _mm256_slli_epi16::<7>(low(c0, c1))));
        let literals = _mm256_or_si256(literals, one_more);

        // The sums of records 0 to 7 and 8 to 15, both at the same time
        let s = _mm256_add_epi16(size, _mm256_bslli_epi128::<4>(size));
        let s = _mm256_add_epi16(s, _mm256_bslli_epi128::<8>(s));
        let s = _mm256_add_epi16(s, _mm256_shuffle_epi32::<0xff>(_mm256_permute2x128_si256::<0x08>(s, s)));
        // and records 0 to 7 in front of the others
        let half = _mm256_slli_epi32::<16>(_mm256_permutevar8x32_epi32(s, _mm256_set1_epi32(7)));
        let s = _mm256_add_epi16(s, half);
        // (The next group waits for this alone.)
        let sum = _mm_extract_epi16::<7>(_mm256_extracti128_si256::<1>(s)) as u32;
        let start = _mm256_add_epi16(s, _mm256_sub_epi16(_mm256_set1_epi16(at as i16), size));
        let to = _mm256_add_epi16(start, literals);
        // 0 if there is no match, or if the offset is too large
        let from = _mm256_andnot_si256(none, _mm256_subs_epu16(to, offset));

        // Matches that are longer than what is copied, or that repeat what they have made themselves. The length is also more than
        // `from` if the offset is too large, and for something that is no match (its size is 3).
        let len = _mm256_sub_epi16(size, literals);
        let most = _mm256_min_epu16(_mm256_min_epu16(offset, from), set(32));
        let over32 = _mm256_cmpgt_epi16(len, most);
        let over16 = _mm256_cmpgt_epi16(len, _mm256_min_epu16(most, set(16)));
        l.short = _mm256_movemask_epi8(_mm256_packs_epi16(over32, over16)) as u32;

        // Another literal goes behind the one or two of the entry. If there is one, the entry has 0 in the second one's place. (What
        // is behind the last one doesn't matter.)
        let one = _mm256_cmpeq_epi16(num, set(1));
        let two = _mm256_or_si256(eh, _mm256_and_si256(_mm256_slli_epi16::<8>(third), one));
        store256(&mut l.start, start);
        store256(&mut l.len, len);
        let moves = l.moves.as_chunks_mut::<8>().0;
        store256(&mut moves[0], low(from, to));
        store256(&mut moves[1], high(from, to));
        let text = l.text.as_chunks_mut::<8>().0;
        store256(&mut text[0], low(two, third));
        store256(&mut text[1], high(two, third));
        sum
    }

    /// Finds the records that need more than two copies of 32 bytes. For each record, there are four bits, of which the lowest one is
    /// used. The second number has those among them whose matches need something that the group writes itself.
    #[inline]
    fn long_ones(l: &List) -> (u64, u64) {
        let moves = l.moves.as_chunks::<8>().0;
        let (a, b, len) = (load256(&moves[0]), load256(&moves[1]), load256(&l.len));
        let (from, to) = (low(a, b), high(a, b));
        let offset = _mm256_sub_epi16(to, from);
        let twice = _mm256_adds_epu16(offset, _mm256_andnot_si256(set(31), offset));
        let most = _mm256_min_epu16(_mm256_min_epu16(twice, from), set(64));
        let long = _mm256_cmpgt_epi16(len, most);
        // The end of what a match needs. Something else has 0 in `from`, and gets the largest number.
        let end = _mm256_adds_epu16(_mm256_adds_epu16(_mm256_sub_epi16(from, set(1)), len), set(1));
        let begin = set(l.start[0] as u32);
        let is_far = _mm256_cmpeq_epi16(_mm256_max_epu16(end, begin), begin);
        let bits = |v| {
            let m = _mm256_movemask_epi8(v) as u32;
            (m & 0x1111_1111) as u64 | ((m >> 2 & 0x1111_1111) as u64) << 32
        };
        (bits(long), bits(_mm256_andnot_si256(is_far, long)))
    }

    /// Copies what is behind the first 64 bytes of the matches in `long`. Then the usual copies can follow: those of the records in
    /// front of a long match don't reach that far, and those behind it overwrite what this writes too much. None of these matches
    /// may need something that the group writes itself. Returns those that have no room near the end of the window.
    #[inline]
    fn ends(w: &mut Window, l: &List, mut long: u64) -> u64 {
        let mut other = 0;
        while long != 0 {
            let [from, to] = l.moves[long.trailing_zeros() as usize / 4].map(|v| v as usize);
            if copy_end(w, to, from).is_none() {
                other |= long.isolate_lowest_one();
            }
            long &= long - 1;
        }
        other
    }

    /// Writes the output of a group, and copies SIZE bytes for every record.
    #[inline]
    fn write<const SIZE: usize>(w: &mut Window, l: &List) -> Option<()> {
        for half in 0..2 {
            macro_rules! write {
                ($($k:literal)*) => {$(
                    *room(w, l.start[2 * $k + half] as usize)? = l.text[8 * half + $k].to_le_bytes();
                    let [from, to] = l.moves[8 * half + $k].map(|v| v as usize);
                    if SIZE == 16 {
                        let bytes = read::<16>(w, from)?;
                        *room(w, to)? = bytes;
                    } else {
                        let bytes = read::<32>(w, from)?;
                        *room(w, to)? = bytes;
                    }
                    if SIZE == 64 {
                        let bytes = read::<32>(w, from + 32)?;
                        *room(w, to + 32)? = bytes;
                    }
                )*};
            }
            write!(0 1 2 3 4 5 6 7);
        }
        Some(())
    }

    /// Writes the output of a group in which some match can't be copied like that: those in `other`. Returns the first record that is
    /// something else than literals or a match, if there is one.
    #[inline(never)]
    fn special(w: &mut Window, l: &List, mut other: u64) -> Option<usize> {
        for k in 0..G {
            *room(w, l.start[place(k)] as usize)? = l.text[k].to_le_bytes();
            let [from, to] = l.moves[k].map(|v| v as usize);
            for p in [0, 32] {
                let Some(bytes) = read::<32>(w, from + p) else { break };
                let Some(room) = room(w, to + p) else { break };
                *room = bytes;
            }
            if other & 1 != 0 {
                if from == 0 {
                    return Some(k);
                }
                copy_any(w, to, from, to + l.len[place(k)] as usize);
            }
            other >>= 4;
        }
        None
    }

    /// See [`Work`]. A group with a match of more than 32 bytes gets copies of 64, one with a match of more than 16 bytes gets 32,
    /// and the others 16. `at_least` are bits of [`OVER`]: all groups are treated as if they had such a match.
    #[inline(never)]
    fn work(t: &Large, at_least: u32, w: &mut Window, limit: usize, records: Records, at: &mut usize) -> (usize, Stop) {
        let (entries, rests) = (records.entry.as_chunks::<GROUP>().0, records.rest.as_chunks::<GROUP>().0);
        let mut lists = [const { List { moves: [[0; 2]; G], text: [0; G], start: [0; G], len: [0; G], short: 0 } }; GROUP / G];
        let mut n = 0;
        for (e, c) in entries.iter().zip(rests) {
            // First, find out what two groups need. By the time that the first one is written, it is known how much there is to copy,
            // so that the CPU loses little time if it has guessed wrong.
            let mut end = *at;
            for (l, (e, c)) in lists.iter_mut().zip(e.as_chunks().0.iter().zip(c.as_chunks().0)) {
                end += prepare(t, e, c, end as u32, l) as usize;
            }
            if end > limit {
                return (n, Stop::Room);
            }
            for l in &lists {
                let short = l.short | at_least;
                if short == 0 {
                    write::<16>(w, l);
                } else if short & OVER[0] == 0 {
                    write::<32>(w, l);
                } else {
                    let (long, near) = long_ones(l);
                    let other = near | ends(w, l, long & !near);
                    if other == 0 {
                        write::<64>(w, l);
                    } else if let Some(k) = special(w, l, other) {
                        *at = l.start[place(k)] as usize;
                        return (n + k, Stop::Other);
                    }
                }
                n += G;
            }
            *at = end;
        }
        (n, Stop::Done)
    }
}

simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt"; pub(super) fn replay(t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    let is_often = |k: usize| if t.longer[k] > OFTEN[k] { OVER[1 - k] } else { 0 };
    let at_least = is_often(0) | is_often(1);
    drive(t, records, out, &|w, limit, r, at| work(t, at_least, w, limit, r, at))
} }
