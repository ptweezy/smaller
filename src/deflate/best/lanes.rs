//! What a CPU does for 16 lengths of matches at once
use crate::common::*;

/// What a CPU does with 16 numbers of 16 bits, or with twice as many
pub(super) trait Lanes: Copy {
    type Row: Copy;
    /// 32 numbers for [`least`](Lanes::least): up to 127, or 255 for one that is always too large
    type Table: Copy;
    fn row(self, x: &[u16; 16]) -> Self::Row;
    fn table(self, x: &[u8; 32]) -> Self::Table;
    /// Moves each number to the next place, and puts another one in the first.
    fn push(self, rows: [Self::Row; 2], first: u16) -> [Self::Row; 2];
    /// Subtracts the same from all numbers, but none gets below 0.
    fn lower(self, row: Self::Row, by: u16) -> Self::Row;
    /// The smallest sum of the numbers of two rows and 32 times one from the table. Each place has the number below 32 of its entry
    /// there. Sums that are too large are 65535.
    fn least(self, a: Self::Row, b: Self::Row, table: &Self::Table, entries: &[u8; 16]) -> u32;
}

/// For all CPUs
#[derive(Clone, Copy)]
pub(super) struct Loops;

impl Lanes for Loops {
    type Row = [u16; 16];
    type Table = [u8; 32];
    #[inline(always)]
    fn row(self, x: &[u16; 16]) -> [u16; 16] {
        *x
    }
    #[inline(always)]
    fn table(self, x: &[u8; 32]) -> [u8; 32] {
        *x
    }
    #[inline(always)]
    fn push(self, mut rows: [[u16; 16]; 2], first: u16) -> [[u16; 16]; 2] {
        let all = rows.as_flattened_mut();
        all.copy_within(..31, 1);
        all[0] = first;
        rows
    }
    #[inline(always)]
    fn lower(self, row: [u16; 16], by: u16) -> [u16; 16] {
        row.map(|x| x.saturating_sub(by))
    }
    #[inline(always)]
    fn least(self, a: [u16; 16], b: [u16; 16], table: &[u8; 32], entries: &[u8; 16]) -> u32 {
        let mut least = !0;
        for i in 0..16 {
            no_unrolling();
            // The sign makes 65504 of 255.
            let price = (table[entries[i] as usize % 32] as i8 as u16) << 5;
            least = least.min(a[i].saturating_add(b[i]).saturating_add(price));
        }
        least as u32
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

    implement! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt", Row, Row;
    fn row(x: &[u16; 16]) -> Row {
        let x = x.as_chunks::<8>().0;
        [load128(&x[0]), load128(&x[1])]
    }
    fn table(x: &[u8; 32]) -> Row {
        let x = x.as_chunks::<16>().0;
        [load128(&x[0]), load128(&x[1])]
    }
    fn push(rows: [Row; 2], first: u16) -> [Row; 2] {
        let ([a, b], [c, d]) = (rows[0], rows[1]);
        let next = |a, b| _mm_alignr_epi8::<14>(b, a);
        [[next(_mm_set1_epi16(first as i16), a), next(a, b)], [next(b, c), next(c, d)]]
    }
    fn lower(row: Row, by: u16) -> Row {
        row.map(|x| _mm_subs_epu16(x, _mm_set1_epi16(by as i16)))
    }
    fn least(a: Row, b: Row, table: &Row, entries: &[u8; 16]) -> u32 {
        // An index with the highest bit gives 0: each half of the table is only for its numbers.
        let entries = load128(entries);
        let first = _mm_shuffle_epi8(table[0], _mm_add_epi8(entries, _mm_set1_epi8(112)));
        let second = _mm_shuffle_epi8(table[1], _mm_sub_epi8(entries, _mm_set1_epi8(16)));
        let prices = _mm_or_si128(first, second);
        // In the upper half of each number, so the shift moves copies of the sign to its place.
        let sum = |a, b, prices| _mm_adds_epu16(_mm_adds_epu16(a, b), _mm_srai_epi16::<3>(prices));
        let first = sum(a[0], b[0], _mm_unpacklo_epi8(_mm_setzero_si128(), prices));
        let second = sum(a[1], b[1], _mm_unpackhi_epi8(_mm_setzero_si128(), prices));
        _mm_cvtsi128_si32(_mm_minpos_epu16(_mm_min_epu16(first, second))) as u32 % (1 << 16)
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

    implement! { Neon = "neon", Row, uint8x16x2_t;
    fn row(x: &[u16; 16]) -> Row {
        let x = x.as_chunks::<8>().0;
        uint16x8x2_t(load128_16(&x[0]), load128_16(&x[1]))
    }
    fn table(x: &[u8; 32]) -> uint8x16x2_t {
        load256(x)
    }
    fn push(rows: [Row; 2], first: u16) -> [Row; 2] {
        let (uint16x8x2_t(a, b), uint16x8x2_t(c, d)) = (rows[0], rows[1]);
        let next = |a, b| vextq_u16::<7>(a, b);
        [uint16x8x2_t(next(vdupq_n_u16(first), a), next(a, b)), uint16x8x2_t(next(b, c), next(c, d))]
    }
    fn lower(row: Row, by: u16) -> Row {
        uint16x8x2_t(vqsubq_u16(row.0, vdupq_n_u16(by)), vqsubq_u16(row.1, vdupq_n_u16(by)))
    }
    fn least(a: Row, b: Row, table: &uint8x16x2_t, entries: &[u8; 16]) -> u32 {
        let prices = vreinterpretq_s8_u8(vqtbl2q_u8(*table, load128(entries)));
        let sum = |a, b, prices| vqaddq_u16(vqaddq_u16(a, b), vreinterpretq_u16_s16(prices));
        let first = sum(a.0, b.0, vshll_n_s8::<5>(vget_low_s8(prices)));
        let second = sum(a.1, b.1, vshll_high_n_s8::<5>(prices));
        vminvq_u16(vminq_u16(first, second)) as u32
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
            let most = [1 << 16, 1 << 14, 40, 3][round % 4];
            let mut row = || -> [u16; 16] { core::array::from_fn(|_| random.below(most) as u16) };
            let (a, b, c, first) = (row(), row(), row(), row()[0]);
            let table: [u8; 32] = core::array::from_fn(|i| if i < 30 { random.below(most.min(128)) as u8 } else { !0 });
            let entries: [u8; 16] = core::array::from_fn(|_| random.below(32) as u8);
            let wanted = Loops.push([a, b], first).map(|row| Loops.least(Loops.lower(row, first), c, &table, &entries));
            let rows = lanes.push([lanes.row(&a), lanes.row(&b)], first);
            let found =
                rows.map(|row| lanes.least(lanes.lower(row, first), lanes.row(&c), &lanes.table(&table), &entries));
            assert_eq!(found, wanted);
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
