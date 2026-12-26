//! What a CPU does for 16 lengths of matches at once
use crate::common::*;

/// 16 numbers of 16 bits, and what to do with them. Costs are relative to one near by, so that they fit.
pub(super) trait Lanes: Copy {
    type Row: Copy;
    /// 32 numbers of 16 bits, for [`least`](Lanes::least)
    type Table: Copy;
    fn row(self, x: &[u16; 16]) -> Self::Row;
    fn table(self, x: &[u16; 32]) -> Self::Table;
    /// Moves each number to the next place, and puts another one in the first.
    fn push(self, row: Self::Row, first: u16) -> Self::Row;
    /// The smallest sum of the numbers of two rows and one from the table, times 2^16, plus its place. A place has the number
    /// below 32 of its entry in the table. A sum that is too large is 65535.
    fn least(self, a: Self::Row, b: Self::Row, table: &Self::Table, entries: &[u8; 16]) -> u32;
}

/// For all CPUs
#[derive(Clone, Copy)]
pub(super) struct Loops;

impl Lanes for Loops {
    type Row = [u16; 16];
    type Table = [u16; 32];
    #[inline(always)]
    fn row(self, x: &[u16; 16]) -> [u16; 16] {
        *x
    }
    #[inline(always)]
    fn table(self, x: &[u16; 32]) -> [u16; 32] {
        *x
    }
    #[inline(always)]
    fn push(self, mut row: [u16; 16], first: u16) -> [u16; 16] {
        row.copy_within(..15, 1);
        row[0] = first;
        row
    }
    #[inline(always)]
    fn least(self, a: [u16; 16], b: [u16; 16], table: &[u16; 32], entries: &[u8; 16]) -> u32 {
        let mut least = !0;
        for i in 0..16 {
            no_unrolling();
            let sum = a[i].wrapping_add(b[i]).saturating_add(table[entries[i] as usize % 32]);
            least = least.min((sum as u32) << 16 | i as u32);
        }
        least
    }
}

/// Implements [`Lanes`] with functions for the CPUs that a type stands for.
#[allow(unused_macros)]
macro_rules! implement {
    ($cpu:ident = $features:literal, $row:ty, $table:ty; $(fn $name:ident($($a:ident: $t:ty),*) -> $r:ty $body:block)*) => {
        impl Lanes for $cpu {
            type Row = $row;
            type Table = $table;
            $(
                #[inline(always)]
                fn $name(self, $($a: $t),*) -> $r {
                    simd_fn! { $cpu = $features; fn inner($($a: $t),*) -> $r $body }
                    inner(self, $($a),*)
                }
            )*
        }
    };
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod x86 {
    use super::*;
    use crate::cpu::Avx2;
    use crate::mem::*;
    use core::arch::x86_64::*;

    type Row = [__m128i; 2];

    implement! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt", Row, [Row; 2];
    fn row(x: &[u16; 16]) -> Row {
        let x = x.as_chunks::<8>().0;
        [load128(&x[0]), load128(&x[1])]
    }
    fn table(x: &[u16; 32]) -> [Row; 2] {
        // The lower bytes, and then the upper ones
        let half = |shift: u32| {
            let bytes = x.map(|x| (x >> shift) as u8);
            let bytes = bytes.as_chunks::<16>().0;
            [load128(&bytes[0]), load128(&bytes[1])]
        };
        [half(0), half(8)]
    }
    fn push(row: Row, first: u16) -> Row {
        let last = _mm_set1_epi16(first as i16);
        [_mm_alignr_epi8::<14>(row[0], last), _mm_alignr_epi8::<14>(row[1], row[0])]
    }
    fn least(a: Row, b: Row, table: &[Row; 2], entries: &[u8; 16]) -> u32 {
        // An index with the highest bit gives 0: each half of the table is only for its numbers.
        let entries = load128(entries);
        let (first, second) = (_mm_add_epi8(entries, _mm_set1_epi8(112)), _mm_sub_epi8(entries, _mm_set1_epi8(16)));
        let half = |table: Row| _mm_or_si128(_mm_shuffle_epi8(table[0], first), _mm_shuffle_epi8(table[1], second));
        let (low, high) = (half(table[0]), half(table[1]));
        let least = |a, b, c| {
            let sum = _mm_adds_epu16(_mm_add_epi16(a, b), c);
            // The number, and above it its place
            (_mm_cvtsi128_si32(_mm_minpos_epu16(sum)) as u32).rotate_left(16)
        };
        least(a[0], b[0], _mm_unpacklo_epi8(low, high)).min(least(a[1], b[1], _mm_unpackhi_epi8(low, high)) | 8)
    }
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod arm {
    use super::*;
    use crate::cpu::Neon;
    use crate::mem::*;
    use core::arch::aarch64::*;

    type Row = uint16x8x2_t;

    implement! { Neon = "neon", Row, [uint8x16x2_t; 2];
    fn row(x: &[u16; 16]) -> Row {
        let x = x.as_chunks::<8>().0;
        uint16x8x2_t(load128_16(&x[0]), load128_16(&x[1]))
    }
    fn table(x: &[u16; 32]) -> [uint8x16x2_t; 2] {
        // The lower bytes, and then the upper ones
        [0, 8].map(|shift| load256(&x.map(|x| (x >> shift) as u8)))
    }
    fn push(row: Row, first: u16) -> Row {
        uint16x8x2_t(vextq_u16::<7>(vdupq_n_u16(first), row.0), vextq_u16::<7>(row.0, row.1))
    }
    fn least(a: Row, b: Row, table: &[uint8x16x2_t; 2], entries: &[u8; 16]) -> u32 {
        let entries = load128(entries);
        let (low, high) = (vqtbl2q_u8(table[0], entries), vqtbl2q_u8(table[1], entries));
        let first = vqaddq_u16(vaddq_u16(a.0, b.0), vreinterpretq_u16_u8(vzip1q_u8(low, high)));
        let second = vqaddq_u16(vaddq_u16(a.1, b.1), vreinterpretq_u16_u8(vzip2q_u8(low, high)));
        let least = vminvq_u16(vminq_u16(first, second));
        // Where it is: 4 bits for each place
        let equal = |x| vreinterpretq_u8_u16(vceqq_u16(x, vdupq_n_u16(least)));
        let places = vshrn_n_u16::<4>(vreinterpretq_u16_u8(vuzp1q_u8(equal(first), equal(second))));
        let places = vget_lane_u64::<0>(vreinterpret_u64_u8(places));
        (least as u32) << 16 | places.trailing_zeros() / 4
    }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deflate::tests::Random;

    /// Every CPU finds the same.
    fn check<L: Lanes>(lanes: L) {
        let mut random = Random::new(1);
        for round in 0..if cfg!(miri) { 20 } else { 20_000 } {
            let most = [1 << 15, 40, 3][round % 3];
            let mut row = || -> [u16; 16] { core::array::from_fn(|_| random.below(most) as u16) };
            let (a, b, first) = (row(), row(), row()[0]);
            let table: [u16; 32] = core::array::from_fn(|i| if i < 30 { random.below(most) as u16 } else { !0 });
            let entries: [u8; 16] = core::array::from_fn(|_| random.below(32) as u8);
            let wanted = Loops.least(Loops.push(a, first), b, &table, &entries);
            let found = lanes.least(lanes.push(lanes.row(&a), first), lanes.row(&b), &lanes.table(&table), &entries);
            // If all are too large, the place doesn't matter.
            assert!(found == wanted || found >> 16 == 0xffff && wanted >> 16 == 0xffff, "{found:x} {wanted:x}");
        }
    }

    #[test]
    fn same_as_loops() {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        crate::cpu::Avx2::get().into_iter().for_each(check);
        #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
        check(crate::cpu::Neon::get());
        check(Loops);
    }
}
