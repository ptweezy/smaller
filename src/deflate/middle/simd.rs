//! Work on a register full of bytes at a time, with AVX2 or NEON
//!
//! So each step of the middle levels is written only once, and doesn't depend on what the compiler makes of its loops.
use super::find::{Bytes, Fours, Half, List, PIECE};
use super::{CHUNK, LANES, Row};
#[allow(unused_imports)]
use super::{no_unrolling, offset_symbol};
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::Avx2;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;

/// What the stages work with. In a build, there is never more than one kind, except for tests, which have loops, too. Where there
/// is none, [`middle_plain`](super::super::middle_plain) stands in.
#[derive(Clone, Copy)]
pub(crate) enum Cpu {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    Avx2(Avx2),
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    Neon(Neon),
    #[cfg(test)]
    Loops,
}

impl Cpu {
    /// Whether that's one of these on every CPU that this is compiled for, so that nobody needs the code for others. Tests do.
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    pub(crate) const ALWAYS: bool = Avx2::ALWAYS && cfg!(not(test));
    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
    #[allow(dead_code)]
    pub(crate) const ALWAYS: bool = false;

    /// What this CPU can do
    #[allow(dead_code)] // On x86-64, only the tests ask this way.
    pub(crate) fn get() -> Option<Cpu> {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        return Avx2::get().map(Cpu::Avx2);
        #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
        return Some(Cpu::Neon(Neon::get()));
        #[cfg(not(any(
            all(target_arch = "x86_64", target_feature = "sse2"),
            all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
        )))]
        None
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
impl From<Avx2> for Cpu {
    #[inline(always)]
    fn from(cpu: Avx2) -> Cpu {
        Cpu::Avx2(cpu)
    }
}
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
impl From<Neon> for Cpu {
    #[inline(always)]
    fn from(cpu: Neon) -> Cpu {
        Cpu::Neon(cpu)
    }
}

/// Defines a function for each kind of [`Cpu`]. In its body, the first parameter has the functions of [`Simd`], and `S` is its
/// type.
macro_rules! simd {
    ($(#[$m:meta])* $v:vis fn $name:ident($cpu:ident, $($a:ident: $t:ty),* $(,)?) $(-> $r:ty)? $body:block) => {
        $(#[$m])*
        #[allow(clippy::too_many_arguments, unused_variables)]
        $v fn $name(cpu: Cpu, $($a: $t),*) $(-> $r)? {
            #[inline(always)]
            #[allow(clippy::too_many_arguments)]
            fn all<S: Simd>($cpu: S, $($a: $t),*) $(-> $r)? $body
            match cpu {
                #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
                Cpu::Avx2(cpu) => {
                    simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
                    fn avx2(cpu: crate::cpu::Avx2, $($a: $t),*) $(-> $r)? {
                        all(cpu, $($a),*)
                    } }
                    avx2(cpu, cpu, $($a),*)
                }
                #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
                Cpu::Neon(cpu) => {
                    // This is never a part of another function, which would take registers away.
                    #[inline(never)]
                    #[allow(clippy::too_many_arguments)]
                    fn neon(cpu: crate::cpu::Neon, $($a: $t),*) $(-> $r)? {
                        all(cpu, $($a),*)
                    }
                    neon(cpu, $($a),*)
                }
                #[cfg(test)]
                Cpu::Loops => all(loops::Loops, $($a),*),
            }
        }
    };
}

simd! {
    /// Lists which bits of up to [`CHUNK`] are set, and returns how many there are. It's fastest if there are seldom more than `few`
    /// in a mask.
    #[inline(never)]
    pub(super) fn ones(cpu, masks: &[u64], few: usize, to: &mut [u16; CHUNK + 64]) -> usize {
        let mut count = 0;
        for (i, &mask) in masks.iter().enumerate() {
            let (mut mask, all) = (mask, mask.count_ones() as usize);
            let mut next = || {
                let bit = mask.trailing_zeros();
                mask &= mask.wrapping_sub(1);
                bit
            };
            // How many there are can't be predicted, so it's faster to do this for some that don't exist.
            let to = to[count.min(CHUNK)..].first_chunk_mut::<64>().unwrap().as_chunks_mut().0;
            for to in &mut to[..all.max(few).div_ceil(2).min(32)] {
                no_unrolling();
                // One store for two
                let two = (next() + (next() << 16)).wrapping_add(64 * 0x10001 * i as u32);
                *to = [two as u16, (two >> 16) as u16];
            }
            count += all;
        }
        count.min(CHUNK)
    }
}

const _: () = assert!(LANES == size_of::<Row>());

/// The operations on registers of N bytes. A pair of registers holds N numbers of 16 bits.
pub(super) trait Simd: Copy + Into<Cpu> {
    /// 16 or 32
    const N: usize;
    type V: Copy;
    /// N bytes or numbers of a list from `at` on, which is less than [`CHUNK`]
    fn load(self, from: &List<u8>, at: usize) -> Self::V;
    fn store(self, to: &mut List<u8>, at: usize, v: Self::V);
    fn load_16(self, from: &List<u16>, at: usize) -> [Self::V; 2];
    fn store_16(self, to: &mut List<u16>, at: usize, v: [Self::V; 2]);
    /// A row fills one register, or two.
    fn row(self, from: &Row, part: usize) -> Self::V;
    fn set_row(self, to: &mut Row, part: usize, v: Self::V);
    fn all(self, x: u8) -> Self::V;
    fn all_16(self, x: u16) -> Self::V;
    /// 0, 1, 2 and so on
    fn numbers(self) -> [Self::V; 2];
    /// N bytes from `at` on, which is less than 2 * [`PIECE`]
    fn load_bytes(self, from: &Bytes, at: usize) -> Self::V;
    /// N / 2 numbers of 16 bits from `at` on, which is less than [`PIECE`]
    fn load_half(self, from: &Half, at: usize) -> Self::V;
    fn store_half(self, to: &mut Half, at: usize, v: Self::V);

    fn and(self, a: Self::V, b: Self::V) -> Self::V;
    fn or(self, a: Self::V, b: Self::V) -> Self::V;
    /// The bits of `a` that `b` doesn't have
    fn without(self, a: Self::V, b: Self::V) -> Self::V;
    /// `a` where the mask is 255, and `b` where it's 0
    fn choose(self, mask: Self::V, a: Self::V, b: Self::V) -> Self::V;
    fn max(self, a: Self::V, b: Self::V) -> Self::V;
    fn min(self, a: Self::V, b: Self::V) -> Self::V;
    /// A table of 16 bytes for the next function
    fn table(self, x: &[u8; 16]) -> Self::V;
    /// Replaces each number below 16 by the table's entry for it.
    fn look_up_16(self, table: Self::V, x: Self::V) -> Self::V;
    fn add(self, a: Self::V, b: Self::V) -> Self::V;
    /// `a + b`, but at most 255
    fn plus(self, a: Self::V, b: Self::V) -> Self::V;
    /// `a - b`, but at least 0
    fn minus(self, a: Self::V, b: Self::V) -> Self::V;
    /// 255 where `a` is larger, and 0 elsewhere. Numbers from 128 on count as negative.
    fn above(self, a: Self::V, b: Self::V) -> Self::V;
    /// 255 where they are the same, and 0 elsewhere
    fn equal(self, a: Self::V, b: Self::V) -> Self::V;
    fn add_16(self, a: Self::V, b: Self::V) -> Self::V;
    fn sub_16(self, a: Self::V, b: Self::V) -> Self::V;
    fn equal_16(self, a: Self::V, b: Self::V) -> Self::V;
    /// The lower 16 bits of `a * b`
    fn times_16(self, a: Self::V, b: Self::V) -> Self::V;
    /// Shifts numbers of 16 bits to the right by up to 15.
    fn shifted_16(self, x: Self::V, by: u32) -> Self::V;
    /// 32 times each byte, which is less than 8
    fn times_32(self, x: Self::V) -> Self::V;
    /// 255 where the highest bit is set, and 0 elsewhere
    fn negative(self, x: Self::V) -> Self::V;
    /// `x` where `by` is less than 2^15, and 0 elsewhere
    fn if_small_16(self, x: Self::V, by: Self::V) -> Self::V;

    /// N numbers from `at` on
    fn fours(self, x: &Fours, at: usize) -> [Self::V; 2];
    /// The lower and the upper bytes of N numbers. They come in an order of their own, which the next two know.
    fn packed(self, x: [Self::V; 2]) -> [Self::V; 2];
    /// From the order of [`packed`](Simd::packed) to the usual one, and back
    fn in_order(self, x: Self::V) -> Self::V;
    /// Turns a mask for bytes, in the order of [`packed`](Simd::packed), into one for numbers of 16 bits.
    fn twice(self, x: Self::V) -> [Self::V; 2];
    /// How many ones each byte has from its lowest bit on, up to the first zero
    fn low_ones(self, x: Self::V) -> Self::V;
    /// The symbols of N offsets, which are given minus 1
    fn symbols(self, offsets: [Self::V; 2]) -> Self::V;
    /// Replaces each number below 32 by the table's entry for it.
    fn look_up_32(self, table: &[u8; 32], x: Self::V) -> Self::V;
    /// One bit for each byte of masks that have 64 bytes together. Large registers don't need the last ones.
    fn bits(self, masks: [Self::V; 4]) -> u64;
    /// Which of the bytes are the same, four times
    fn same(self, a: [&[u8; 16]; 4], b: [&[u8; 16]; 4]) -> u64;
    /// Which of the bytes are the same
    fn same_32(self, a: &[u8; 32], b: &[u8; 32]) -> u32;
    /// Adds a number to what the table has for each byte, which is less than 16.
    fn look_up(self, table: &[u8; 256], bytes: &[u8], add: u8, out: &mut [u8]);

    /// 16 bytes of a list from `at` on, and in a large register those from `next` on as its other half
    fn two_parts(self, from: &List<u8>, at: usize, next: usize) -> Self::V;
    /// Mixes the bytes of two registers like cards, each half of a large register alone.
    fn mixed(self, a: Self::V, b: Self::V) -> [Self::V; 2];

    /// The first N numbers
    fn first_16(self, from: &[u16; 32]) -> [Self::V; 2];
    /// How many ones each of the first N numbers has from bit 16 on, and how many from bit 15 down, up to the first zero
    fn runs(self, from: &[u32; 32]) -> [Self::V; 2];

    /// A row of 16 numbers fills one register, or two.
    fn row_16(self, from: &[u16; 16], part: usize) -> Self::V;
    fn set_row_16(self, to: &mut [u16; 16], part: usize, v: Self::V);
    /// The bytes of one half of a row, times 32, for those numbers. 128 and more become the highest ones that there are.
    fn wide(self, from: &Row, half: usize, part: usize) -> Self::V;
    /// Limited sums and differences, and the lower number
    fn plus_16(self, a: Self::V, b: Self::V) -> Self::V;
    fn minus_16(self, a: Self::V, b: Self::V) -> Self::V;
    fn min_16(self, a: Self::V, b: Self::V) -> Self::V;

    /// Puts a number in front of three others, and returns by how much it is above the nearest one of the four that were there.
    fn push_4(self, set: &mut [u32; 4], new: u32) -> u32;
    /// The same, but gives all four distances - 1, or 65535 for larger ones.
    fn push_set(self, set: &mut [u32; 4], new: u32, by: &mut [u16; 4]);
    /// N / 8 sets of four numbers
    fn sets(self, from: &[[u16; 4]; 4]) -> Self::V;
    fn store_sets(self, to: &mut [[u16; 4]; 4], v: Self::V);
    /// The numbers of each set in all other orders that bring each of them to each place once
    fn turned(self, sets: Self::V) -> [Self::V; 3];
    /// The lowest number of each set
    fn lowest(self, sets: [Self::V; 4]) -> Self::V;
}

/// So many entries of a list from `at` on
#[inline(always)]
fn part<T, const M: usize>(list: &List<T>, at: usize) -> &[T; M] {
    const { assert!(M <= 64) };
    list[at % CHUNK..].first_chunk().unwrap()
}
#[inline(always)]
pub(super) fn part_mut<T, const M: usize>(list: &mut List<T>, at: usize) -> &mut [T; M] {
    const { assert!(M <= 64) };
    list[at % CHUNK..].first_chunk_mut().unwrap()
}

/// The same for a piece of the window, and for every other position of a piece
#[inline(always)]
fn bytes_part<const M: usize>(bytes: &Bytes, at: usize) -> &[u8; M] {
    const { assert!(M <= 32) };
    bytes[at % (2 * PIECE)..].first_chunk().unwrap()
}
#[inline(always)]
fn half_part<const M: usize>(list: &Half, at: usize) -> &[u16; M] {
    const { assert!(M <= 16) };
    list[at % PIECE..].first_chunk().unwrap()
}
#[inline(always)]
fn half_part_mut<const M: usize>(list: &mut Half, at: usize) -> &mut [u16; M] {
    const { assert!(M <= 16) };
    list[at % PIECE..].first_chunk_mut().unwrap()
}

#[allow(dead_code)]
#[inline(always)]
fn four(all: u64) -> [u16; 4] {
    [all as u16, (all >> 16) as u16, (all >> 32) as u16, (all >> 48) as u16]
}

/// For CPUs without a good instruction for it
#[allow(dead_code)]
fn look_up(table: &[u8; 256], bytes: &[u8], add: u8, out: &mut [u8]) {
    let table = table.map(|x| x.wrapping_add(add));
    for (to, &byte) in out.iter_mut().zip(bytes) {
        no_unrolling();
        *to = table[byte as usize];
    }
}

/// Implements [`Simd`] with functions for the CPUs that a type stands for.
#[allow(unused_macros)]
macro_rules! implement {
    ($cpu:ident = $features:literal, $n:literal, $v:ty; $(fn $name:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $body:block)*) => {
        impl Simd for $cpu {
            const N: usize = $n;
            type V = $v;
            $(
                #[inline(always)]
                fn $name(self, $($a: $t),*) $(-> $r)? {
                    simd_fn! { $cpu = $features; fn inner($($a: $t),*) $(-> $r)? $body }
                    inner(self, $($a),*)
                }
            )*
        }
    };
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
mod avx2 {
    use super::*;
    use crate::cpu::Avx2;
    use crate::mem::*;
    use core::arch::x86_64::*;

    type V = __m256i;

    #[inline]
    #[target_feature(enable = "avx2")]
    fn two<T: Plain>(low: &T, high: &T) -> V {
        _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(load128(low)), load128(high))
    }
    #[inline]
    #[target_feature(enable = "avx2")]
    fn both(x: [i8; 16]) -> V {
        two(&x, &x)
    }

    // Most instructions work on each half of a register alone. So numbers that are far apart come together in the right order,
    // and neighbours get mixed up.
    implement! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt", 32, V;
    fn load(from: &List<u8>, at: usize) -> V { load256::<[u8; 32]>(part(from, at)) }
    fn store(to: &mut List<u8>, at: usize, v: V) { store256::<[u8; 32]>(part_mut(to, at), v) }
    fn load_16(from: &List<u16>, at: usize) -> [V; 2] {
        let from = part::<_, 32>(from, at).as_chunks::<16>().0;
        [load256(&from[0]), load256(&from[1])]
    }
    fn store_16(to: &mut List<u16>, at: usize, v: [V; 2]) {
        let to = part_mut::<_, 32>(to, at).as_chunks_mut::<16>().0;
        store256(&mut to[0], v[0]);
        store256(&mut to[1], v[1]);
    }
    fn row(from: &Row, _part: usize) -> V { load256(from) }
    fn set_row(to: &mut Row, _part: usize, v: V) { store256(to, v) }
    fn all(x: u8) -> V { _mm256_set1_epi8(x as i8) }
    fn all_16(x: u16) -> V { _mm256_set1_epi16(x as i16) }
    fn numbers() -> [V; 2] {
        let low = _mm256_setr_epi16(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
        [low, _mm256_add_epi16(low, _mm256_set1_epi16(16))]
    }
    fn load_bytes(from: &Bytes, at: usize) -> V { load256::<[u8; 32]>(bytes_part(from, at)) }
    fn load_half(from: &Half, at: usize) -> V { load256::<[u16; 16]>(half_part(from, at)) }
    fn store_half(to: &mut Half, at: usize, v: V) { store256::<[u16; 16]>(half_part_mut(to, at), v) }
    fn and(a: V, b: V) -> V { _mm256_and_si256(a, b) }
    fn or(a: V, b: V) -> V { _mm256_or_si256(a, b) }
    fn without(a: V, b: V) -> V { _mm256_andnot_si256(b, a) }
    fn choose(mask: V, a: V, b: V) -> V { _mm256_blendv_epi8(b, a, mask) }
    fn max(a: V, b: V) -> V { _mm256_max_epu8(a, b) }
    fn min(a: V, b: V) -> V { _mm256_min_epu8(a, b) }
    fn table(x: &[u8; 16]) -> V { two(x, x) }
    fn look_up_16(table: V, x: V) -> V { _mm256_shuffle_epi8(table, x) }
    fn add(a: V, b: V) -> V { _mm256_add_epi8(a, b) }
    fn plus(a: V, b: V) -> V { _mm256_adds_epu8(a, b) }
    fn minus(a: V, b: V) -> V { _mm256_subs_epu8(a, b) }
    fn above(a: V, b: V) -> V { _mm256_cmpgt_epi8(a, b) }
    fn equal(a: V, b: V) -> V { _mm256_cmpeq_epi8(a, b) }
    fn add_16(a: V, b: V) -> V { _mm256_add_epi16(a, b) }
    fn sub_16(a: V, b: V) -> V { _mm256_sub_epi16(a, b) }
    fn equal_16(a: V, b: V) -> V { _mm256_cmpeq_epi16(a, b) }
    fn times_16(a: V, b: V) -> V { _mm256_mullo_epi16(a, b) }
    fn shifted_16(x: V, by: u32) -> V { _mm256_srl_epi16(x, _mm_cvtsi32_si128(by as i32)) }
    fn times_32(x: V) -> V { _mm256_slli_epi16::<5>(x) }
    fn negative(x: V) -> V { _mm256_cmpgt_epi8(_mm256_setzero_si256(), x) }
    fn if_small_16(x: V, by: V) -> V { _mm256_andnot_si256(_mm256_srai_epi16::<15>(by), x) }
    fn fours(x: &Fours, at: usize) -> [V; 2] {
        let x = x.as_chunks::<8>().0[at / 32 % (PIECE / 32)].as_chunks::<4>().0;
        [load256(&x[0]), load256(&x[1])]
    }
    fn packed(x: [V; 2]) -> [V; 2] {
        let (low, [a, b]) = (_mm256_set1_epi16(255), x);
        [
            _mm256_packus_epi16(_mm256_and_si256(a, low), _mm256_and_si256(b, low)),
            _mm256_packus_epi16(_mm256_srli_epi16::<8>(a), _mm256_srli_epi16::<8>(b)),
        ]
    }
    fn in_order(x: V) -> V { _mm256_permute4x64_epi64::<0xd8>(x) }
    fn twice(x: V) -> [V; 2] { [_mm256_unpacklo_epi8(x, x), _mm256_unpackhi_epi8(x, x)] }
    fn low_ones(x: V) -> V {
        // Only if there is no zero in the lower 4 bits, the number for the upper ones is the lower one.
        let low = both([0, 1, 0, 2, 0, 1, 0, 3, 0, 1, 0, 2, 0, 1, 0, 127]);
        let high = both([4, 5, 4, 6, 4, 5, 4, 7, 4, 5, 4, 6, 4, 5, 4, 8]);
        let half = _mm256_set1_epi8(15);
        let low = _mm256_shuffle_epi8(low, _mm256_and_si256(x, half));
        let high = _mm256_shuffle_epi8(high, _mm256_and_si256(_mm256_srli_epi16::<4>(x), half));
        _mm256_min_epu8(low, high)
    }
    fn symbols(offsets: [V; 2]) -> V {
        let mut out = offsets;
        for i in 0..2 {
            // As with SSE2
            let (x, half) = (offsets[i], _mm256_set1_epi16(-0x8000));
            let low = _mm256_castps_si256(_mm256_cvtepi32_ps(_mm256_unpacklo_epi16(half, x)));
            let high = _mm256_castps_si256(_mm256_cvtepi32_ps(_mm256_unpackhi_epi16(half, x)));
            let symbols = _mm256_packs_epi32(_mm256_srli_epi32::<22>(low), _mm256_srli_epi32::<22>(high));
            out[i] = _mm256_sub_epi16(symbols, _mm256_set1_epi16(286));
        }
        _mm256_permute4x64_epi64::<0xd8>(_mm256_packus_epi16(out[0], out[1]))
    }
    fn look_up_32(numbers: &[u8; 32], x: V) -> V {
        let numbers = numbers.as_chunks::<16>().0;
        let (low, high) = (two(&numbers[0], &numbers[0]), two(&numbers[1], &numbers[1]));
        // An index with the highest bit gives 0: each half of the table is only for its numbers.
        let low = _mm256_shuffle_epi8(low, _mm256_add_epi8(x, _mm256_set1_epi8(112)));
        let high = _mm256_shuffle_epi8(high, _mm256_sub_epi8(x, _mm256_set1_epi8(16)));
        _mm256_or_si256(low, high)
    }
    fn bits(x: [V; 4]) -> u64 {
        _mm256_movemask_epi8(x[0]) as u32 as u64 | (_mm256_movemask_epi8(x[1]) as u64) << 32
    }
    fn same(a: [&[u8; 16]; 4], b: [&[u8; 16]; 4]) -> u64 {
        let first = _mm256_cmpeq_epi8(two(a[0], a[1]), two(b[0], b[1]));
        let last = _mm256_cmpeq_epi8(two(a[2], a[3]), two(b[2], b[3]));
        _mm256_movemask_epi8(first) as u32 as u64 | (_mm256_movemask_epi8(last) as u64) << 32
    }
    fn same_32(a: &[u8; 32], b: &[u8; 32]) -> u32 { _mm256_movemask_epi8(_mm256_cmpeq_epi8(load256(a), load256(b))) as u32 }
    fn look_up(table: &[u8; 256], bytes: &[u8], add: u8, out: &mut [u8]) {
        // The table's numbers have only 4 bits: with two in a byte, 8 parts are enough. The highest bits of a byte say which
        // one is the right one, and one more bit which half of it.
        let mut parts = [_mm256_setzero_si256(); 8];
        for (part, table) in parts.iter_mut().zip(table.as_chunks::<16>().0.as_chunks::<2>().0) {
            no_unrolling();
            let both = _mm_or_si128(load128(&table[0]), _mm_slli_epi16::<4>(load128(&table[1])));
            *part = _mm256_broadcastsi128_si256(both);
        }
        let (low, add) = (_mm256_set1_epi8(15), _mm256_set1_epi8(add as i8));
        let [a, b, c, d, e, f, g, h] = parts;
        for (to, bytes) in out.as_chunks_mut::<32>().0.iter_mut().zip(bytes.as_chunks::<32>().0) {
            let x = load256(bytes);
            let i = _mm256_and_si256(x, low);
            let choose = |shifted, a, b| _mm256_blendv_epi8(_mm256_shuffle_epi8(a, i), _mm256_shuffle_epi8(b, i), shifted);
            let by_32 = _mm256_slli_epi16::<2>(x);
            let (ab, cd, ef, gh) = (choose(by_32, a, b), choose(by_32, c, d), choose(by_32, e, f), choose(by_32, g, h));
            let by_64 = _mm256_slli_epi16::<1>(x);
            let (low_half, high_half) = (_mm256_blendv_epi8(ab, cd, by_64), _mm256_blendv_epi8(ef, gh, by_64));
            let both = _mm256_blendv_epi8(low_half, high_half, x);
            let both = _mm256_blendv_epi8(both, _mm256_srli_epi16::<4>(both), _mm256_slli_epi16::<3>(x));
            store256(to, _mm256_add_epi8(_mm256_and_si256(both, low), add));
        }
    }
    fn two_parts(from: &List<u8>, at: usize, next: usize) -> V { two::<[u8; 16]>(part(from, at), part(from, next)) }
    fn mixed(a: V, b: V) -> [V; 2] { [_mm256_unpacklo_epi8(a, b), _mm256_unpackhi_epi8(a, b)] }
    fn first_16(from: &[u16; 32]) -> [V; 2] {
        let from = from.as_chunks::<16>().0;
        [load256(&from[0]), load256(&from[1])]
    }
    fn row_16(from: &[u16; 16], _part: usize) -> V { load256(from) }
    fn set_row_16(to: &mut [u16; 16], _part: usize, v: V) { store256(to, v) }
    fn wide(from: &Row, half: usize, _part: usize) -> V {
        _mm256_slli_epi16::<5>(_mm256_cvtepi8_epi16(load128(&from.as_chunks::<16>().0[half % 2])))
    }
    fn plus_16(a: V, b: V) -> V { _mm256_adds_epu16(a, b) }
    fn minus_16(a: V, b: V) -> V { _mm256_subs_epu16(a, b) }
    fn min_16(a: V, b: V) -> V { _mm256_min_epu16(a, b) }
    fn push_4(set: &mut [u32; 4], new: u32) -> u32 {
        let (old, new) = (load128(set), _mm_set1_epi32(new as i32));
        store128(set, _mm_alignr_epi8::<12>(old, new));
        let by = _mm_sub_epi32(new, old);
        let by = _mm_min_epu32(by, _mm_unpackhi_epi64(by, by));
        _mm_cvtsi128_si32(_mm_min_epu32(by, _mm_shuffle_epi32::<1>(by))) as u32
    }
    fn push_set(set: &mut [u32; 4], new: u32, by: &mut [u16; 4]) {
        let (old, new) = (load128(set), _mm_set1_epi32(new as i32));
        store128(set, _mm_alignr_epi8::<12>(old, new));
        let all = _mm_sub_epi32(_mm_add_epi32(new, _mm_set1_epi32(-1)), old);
        let all = _mm_min_epu32(all, _mm_set1_epi32(0xffff));
        *by = four(_mm_cvtsi128_si64(_mm_packus_epi32(all, all)) as u64);
    }
    fn sets(from: &[[u16; 4]; 4]) -> V { load256(from.as_flattened().first_chunk::<16>().unwrap()) }
    fn store_sets(to: &mut [[u16; 4]; 4], v: V) { store256(to.as_flattened_mut().first_chunk_mut::<16>().unwrap(), v) }
    fn turned(x: V) -> [V; 3] {
        let a = _mm256_shuffle_epi8(x, both([2, 3, 0, 1, 6, 7, 4, 5, 10, 11, 8, 9, 14, 15, 12, 13]));
        [a, _mm256_shuffle_epi32::<0xb1>(x), _mm256_shuffle_epi32::<0xb1>(a)]
    }
    fn lowest(x: [V; 4]) -> V {
        let [a, b, c, d] = x.map(|x| {
            let x = _mm256_min_epu16(x, _mm256_srli_epi64::<32>(x));
            _mm256_and_si256(_mm256_min_epu16(x, _mm256_srli_epi64::<16>(x)), _mm256_set1_epi64x(0xffff))
        });
        let all = _mm256_packus_epi32(_mm256_packus_epi32(a, b), _mm256_packus_epi32(c, d));
        _mm256_permutevar8x32_epi32(all, _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7))
    }
    fn runs(from: &[u32; 32]) -> [V; 2] {
        // Registers with the first bytes of all numbers, their second ones and so on
        let (from, bytes) = (from.as_chunks::<8>().0, both([0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, 3, 7, 11, 15]));
        let part = |i: usize| _mm256_shuffle_epi8(load256(&from[i]), bytes);
        let (a, b, c, d) = (part(0), part(1), part(2), part(3));
        let (ab, cd) = (_mm256_unpacklo_epi32(a, b), _mm256_unpacklo_epi32(c, d));
        let (first, second) = (_mm256_unpacklo_epi64(ab, cd), _mm256_unpackhi_epi64(ab, cd));
        let (ab, cd) = (_mm256_unpackhi_epi32(a, b), _mm256_unpackhi_epi32(c, d));
        let (third, last) = (_mm256_unpacklo_epi64(ab, cd), _mm256_unpackhi_epi64(ab, cd));
        // Only if the first 4 bits are all ones, the number for the next ones is the lower one.
        let half = _mm256_set1_epi8(15);
        let nibbles = |x: V| (_mm256_and_si256(x, half), _mm256_and_si256(_mm256_srli_epi16::<4>(x), half));
        let run = |[a, b]: [V; 2], tables: [V; 2]| _mm256_min_epu8(_mm256_shuffle_epi8(tables[0], a), _mm256_shuffle_epi8(tables[1], b));
        let up = [both([0, 1, 0, 2, 0, 1, 0, 3, 0, 1, 0, 2, 0, 1, 0, 127]), both([4, 5, 4, 6, 4, 5, 4, 7, 4, 5, 4, 6, 4, 5, 4, 8])];
        let down = [both([0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 127]), both([4, 4, 4, 4, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 7, 8])];
        let more = |a: V, b: V| _mm256_add_epi8(a, _mm256_and_si256(b, _mm256_cmpeq_epi8(a, _mm256_set1_epi8(8))));
        let in_order = |x: V| _mm256_permutevar8x32_epi32(x, _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7));
        let ((a, b), (c, d)) = (nibbles(third), nibbles(last));
        let behind = more(run([a, b], up), run([c, d], up));
        let ((a, b), (c, d)) = (nibbles(second), nibbles(first));
        let front = more(run([b, a], down), run([d, c], down));
        [in_order(behind), in_order(front)]
    }
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
mod neon {
    use super::*;
    use crate::cpu::Neon;
    use crate::mem::*;
    use core::arch::aarch64::*;

    type V = uint8x16_t;

    #[inline]
    #[target_feature(enable = "neon")]
    fn u(x: uint8x16_t) -> uint16x8_t {
        vreinterpretq_u16_u8(x)
    }
    #[inline]
    #[target_feature(enable = "neon")]
    fn b(x: uint16x8_t) -> uint8x16_t {
        vreinterpretq_u8_u16(x)
    }
    /// A different bit for each of 8 bytes
    #[inline]
    #[target_feature(enable = "neon")]
    fn weights() -> uint8x16_t {
        vreinterpretq_u8_u64(vdupq_n_u64(0x8040_2010_0804_0201))
    }

    implement! { Neon = "neon", 16, V;
    fn load(from: &List<u8>, at: usize) -> V { load128::<[u8; 16]>(part(from, at)) }
    fn store(to: &mut List<u8>, at: usize, v: V) { store128::<[u8; 16]>(part_mut(to, at), v) }
    fn load_16(from: &List<u16>, at: usize) -> [V; 2] {
        let from = part::<_, 16>(from, at).as_chunks::<8>().0;
        [load128(&from[0]), load128(&from[1])]
    }
    fn store_16(to: &mut List<u16>, at: usize, v: [V; 2]) {
        let to = part_mut::<_, 16>(to, at).as_chunks_mut::<8>().0;
        store128(&mut to[0], v[0]);
        store128(&mut to[1], v[1]);
    }
    fn row(from: &Row, part: usize) -> V { load128(&from.as_chunks::<16>().0[part % 2]) }
    fn set_row(to: &mut Row, part: usize, v: V) { store128(&mut to.as_chunks_mut::<16>().0[part % 2], v) }
    fn all(x: u8) -> V { vdupq_n_u8(x) }
    fn all_16(x: u16) -> V { b(vdupq_n_u16(x)) }
    fn numbers() -> [V; 2] {
        let low = vmovl_u8(vcreate_u8(0x0706_0504_0302_0100));
        [b(low), b(vaddq_u16(low, vdupq_n_u16(8)))]
    }
    fn load_bytes(from: &Bytes, at: usize) -> V { load128::<[u8; 16]>(bytes_part(from, at)) }
    fn load_half(from: &Half, at: usize) -> V { load128::<[u16; 8]>(half_part(from, at)) }
    fn store_half(to: &mut Half, at: usize, v: V) { store128::<[u16; 8]>(half_part_mut(to, at), v) }
    fn and(x: V, y: V) -> V { vandq_u8(x, y) }
    fn or(x: V, y: V) -> V { vorrq_u8(x, y) }
    fn without(x: V, y: V) -> V { vbicq_u8(x, y) }
    fn choose(mask: V, x: V, y: V) -> V { vbslq_u8(mask, x, y) }
    fn max(x: V, y: V) -> V { vmaxq_u8(x, y) }
    fn min(x: V, y: V) -> V { vminq_u8(x, y) }
    fn table(x: &[u8; 16]) -> V { load128(x) }
    fn look_up_16(table: V, x: V) -> V { vqtbl1q_u8(table, x) }
    fn add(x: V, y: V) -> V { vaddq_u8(x, y) }
    fn plus(x: V, y: V) -> V { vqaddq_u8(x, y) }
    fn minus(x: V, y: V) -> V { vqsubq_u8(x, y) }
    fn above(x: V, y: V) -> V { vcgtq_s8(vreinterpretq_s8_u8(x), vreinterpretq_s8_u8(y)) }
    fn equal(x: V, y: V) -> V { vceqq_u8(x, y) }
    fn add_16(x: V, y: V) -> V { b(vaddq_u16(u(x), u(y))) }
    fn sub_16(x: V, y: V) -> V { b(vsubq_u16(u(x), u(y))) }
    fn equal_16(x: V, y: V) -> V { b(vceqq_u16(u(x), u(y))) }
    fn times_16(x: V, y: V) -> V { b(vmulq_u16(u(x), u(y))) }
    fn shifted_16(x: V, by: u32) -> V { b(vshlq_u16(u(x), vdupq_n_s16(-(by as i16)))) }
    fn times_32(x: V) -> V { vshlq_n_u8::<5>(x) }
    fn negative(x: V) -> V { vcltzq_s8(vreinterpretq_s8_u8(x)) }
    fn if_small_16(x: V, by: V) -> V {
        vbicq_u8(x, vreinterpretq_u8_s16(vshrq_n_s16::<15>(vreinterpretq_s16_u8(by))))
    }
    fn fours(x: &Fours, at: usize) -> [V; 2] {
        let x = x.as_chunks::<4>().0[at / 16 % (PIECE / 16)].as_chunks::<2>().0;
        [load128(&x[0]), load128(&x[1])]
    }
    fn packed(x: [V; 2]) -> [V; 2] { [vuzp1q_u8(x[0], x[1]), vuzp2q_u8(x[0], x[1])] }
    fn in_order(x: V) -> V { x }
    fn twice(x: V) -> [V; 2] { [vzip1q_u8(x, x), vzip2q_u8(x, x)] }
    fn low_ones(x: V) -> V { vclzq_u8(vmvnq_u8(vrbitq_u8(x))) }
    fn symbols(offsets: [V; 2]) -> V {
        // The two highest bits, and two for each bit behind them
        let [x, y] = offsets.map(|x| u(x));
        let [i, j] = [x, y].map(|x| vclzq_u16(vorrq_u16(x, vdupq_n_u16(2))));
        let top = |x, zeros| b(vshlq_u16(x, vreinterpretq_s16_u16(zeros)));
        let (top, zeros) = (vuzp2q_u8(top(x, i), top(y, j)), vuzp1q_u8(b(i), b(j)));
        vsraq_n_u8::<6>(vsubq_u8(vsubq_u8(vdupq_n_u8(28), zeros), zeros), top)
    }
    fn look_up_32(table: &[u8; 32], x: V) -> V { vqtbl2q_u8(load256(table), x) }
    fn bits(x: [V; 4]) -> u64 {
        let ([a, b, c, d], weights) = (x, weights());
        let low = vpaddq_u8(vandq_u8(a, weights), vandq_u8(b, weights));
        let sums = vpaddq_u8(low, vpaddq_u8(vandq_u8(c, weights), vandq_u8(d, weights)));
        vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(sums, sums)))
    }
    fn same(a: [&[u8; 16]; 4], b: [&[u8; 16]; 4]) -> u64 {
        let one = |i: usize| vandq_u8(vceqq_u8(load128(a[i]), load128(b[i])), weights());
        let sums = vpaddq_u8(vpaddq_u8(one(0), one(1)), vpaddq_u8(one(2), one(3)));
        vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(sums, sums)))
    }
    fn same_32(a: &[u8; 32], b: &[u8; 32]) -> u32 {
        let (a, b, weights) = (a.as_chunks::<16>().0, b.as_chunks::<16>().0, weights());
        let low = vandq_u8(vceqq_u8(load128(&a[0]), load128(&b[0])), weights);
        let sums = vpaddq_u8(low, vandq_u8(vceqq_u8(load128(&a[1]), load128(&b[1])), weights));
        let sums = vpaddq_u8(sums, sums);
        vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(sums, sums)))
    }
    fn look_up(table: &[u8; 256], bytes: &[u8], add: u8, out: &mut [u8]) {
        // The table's numbers have only 4 bits: with two in a byte, 8 registers are enough. The upper half is for bytes from 128 on.
        let table = table.as_chunks::<16>().0;
        let both = |i: usize| vsliq_n_u8::<4>(load128(&table[i]), load128(&table[i + 8]));
        let part = |i: usize| uint8x16x4_t(both(i), both(i + 1), both(i + 2), both(i + 3));
        let (low, high, add) = (part(0), part(4), vdupq_n_u8(add));
        for (to, bytes) in out.as_chunks_mut::<16>().0.iter_mut().zip(bytes.as_chunks::<16>().0) {
            let x = load128(bytes);
            // Numbers that are too large give 0, or in the second part what there was before.
            let i = vandq_u8(x, vdupq_n_u8(127));
            let both = vqtbx4q_u8(vqtbl4q_u8(low, i), high, veorq_u8(i, vdupq_n_u8(64)));
            let shift = vandq_u8(vcgezq_s8(vreinterpretq_s8_u8(x)), vdupq_n_u8(4));
            store128(to, vsraq_n_u8::<4>(add, vshlq_u8(both, vreinterpretq_s8_u8(shift))));
        }
    }
    fn two_parts(from: &List<u8>, at: usize, _next: usize) -> V { load128::<[u8; 16]>(part(from, at)) }
    fn mixed(x: V, y: V) -> [V; 2] { [vzip1q_u8(x, y), vzip2q_u8(x, y)] }
    fn first_16(from: &[u16; 32]) -> [V; 2] {
        let from = from.as_chunks::<8>().0;
        [load128(&from[0]), load128(&from[1])]
    }
    fn row_16(from: &[u16; 16], part: usize) -> V { load128(&from.as_chunks::<8>().0[part % 2]) }
    fn set_row_16(to: &mut [u16; 16], part: usize, v: V) { store128(&mut to.as_chunks_mut::<8>().0[part % 2], v) }
    fn wide(from: &Row, half: usize, part: usize) -> V {
        let from = u64::from_le_bytes(from.as_chunks().0[(2 * half + part) % 4]);
        self::b(vreinterpretq_u16_s16(vshll_n_s8::<5>(vcreate_s8(from))))
    }
    fn plus_16(x: V, y: V) -> V { self::b(vqaddq_u16(u(x), u(y))) }
    fn minus_16(x: V, y: V) -> V { self::b(vqsubq_u16(u(x), u(y))) }
    fn min_16(x: V, y: V) -> V { self::b(vminq_u16(u(x), u(y))) }
    fn push_4(set: &mut [u32; 4], new: u32) -> u32 {
        let (old, new) = (load128_32(set), vdupq_n_u32(new));
        store128_32(set, vextq_u32::<3>(new, old));
        vminvq_u32(vsubq_u32(new, old))
    }
    fn push_set(set: &mut [u32; 4], new: u32, by: &mut [u16; 4]) {
        let (old, new) = (load128_32(set), vdupq_n_u32(new));
        store128_32(set, vextq_u32::<3>(new, old));
        let all = vget_lane_u64::<0>(vreinterpret_u64_u16(vqmovn_u32(vaddq_u32(new, vmvnq_u32(old)))));
        *by = four(all);
    }
    fn sets(from: &[[u16; 4]; 4]) -> V { load128(from.as_flattened().first_chunk::<8>().unwrap()) }
    fn store_sets(to: &mut [[u16; 4]; 4], v: V) { store128(to.as_flattened_mut().first_chunk_mut::<8>().unwrap(), v) }
    fn turned(x: V) -> [V; 3] {
        let a = self::b(vrev32q_u16(u(x)));
        let swap = |x| vreinterpretq_u8_u32(vrev64q_u32(vreinterpretq_u32_u8(x)));
        [a, swap(x), swap(a)]
    }
    fn lowest(x: [V; 4]) -> V {
        let [a, b, c, d] = x.map(|x| u(x));
        self::b(vpminq_u16(vpminq_u16(a, b), vpminq_u16(c, d)))
    }
    fn runs(from: &[u32; 32]) -> [V; 2] {
        let from = from.as_chunks::<4>().0;
        let part = |i: usize| u(load128(&from[i]));
        let (a, b, c, d) = (part(0), part(1), part(2), part(3));
        // The upper halves of all numbers with their bits in reverse, and then the lower ones
        let behind = |a, b| vclzq_u16(vmvnq_u16(u(vrev16q_u8(vrbitq_u8(self::b(vuzp2q_u16(a, b)))))));
        let front = |a, b| vclzq_u16(vmvnq_u16(vuzp1q_u16(a, b)));
        [vuzp1q_u8(self::b(behind(a, b)), self::b(behind(c, d))), vuzp1q_u8(self::b(front(a, b)), self::b(front(c, d)))]
    }
    }
}

/// To compare the others with
#[cfg(test)]
pub(super) mod loops {
    use super::*;

    #[derive(Clone, Copy)]
    pub(crate) struct Loops;

    impl From<Loops> for Cpu {
        fn from(_: Loops) -> Cpu {
            Cpu::Loops
        }
    }

    type V = [u8; 16];

    #[inline(always)]
    fn each(f: impl Fn(usize) -> u8) -> V {
        let mut v = [0; 16];
        for (i, x) in v.iter_mut().enumerate() {
            *x = f(i);
        }
        v
    }
    #[inline(always)]
    fn each_16(f: impl Fn(usize) -> u16) -> V {
        let mut v = [0; 16];
        for (i, x) in v.as_chunks_mut().0.iter_mut().enumerate() {
            *x = f(i).to_ne_bytes();
        }
        v
    }
    #[inline(always)]
    fn get(v: &V, i: usize) -> u16 {
        u16::from_ne_bytes(v.as_chunks().0[i % 8])
    }
    #[inline(always)]
    fn pair(f: impl Fn(usize) -> u16) -> [V; 2] {
        [each_16(&f), each_16(|i| f(i + 8))]
    }

    impl Simd for Loops {
        const N: usize = 16;
        type V = V;
        fn load(self, from: &List<u8>, at: usize) -> V {
            *part(from, at)
        }
        fn store(self, to: &mut List<u8>, at: usize, v: V) {
            *part_mut(to, at) = v;
        }
        fn load_16(self, from: &List<u16>, at: usize) -> [V; 2] {
            let from: &[u16; 16] = part(from, at);
            pair(|i| from[i])
        }
        fn store_16(self, to: &mut List<u16>, at: usize, v: [V; 2]) {
            let to: &mut [u16; 16] = part_mut(to, at);
            for (i, to) in to.iter_mut().enumerate() {
                *to = get(&v[i / 8], i);
            }
        }
        fn row(self, from: &Row, part: usize) -> V {
            from.as_chunks().0[part % 2]
        }
        fn set_row(self, to: &mut Row, part: usize, v: V) {
            to.as_chunks_mut().0[part % 2] = v;
        }
        fn all(self, x: u8) -> V {
            [x; 16]
        }
        fn all_16(self, x: u16) -> V {
            each_16(|_| x)
        }
        fn numbers(self) -> [V; 2] {
            pair(|i| i as u16)
        }
        fn load_bytes(self, from: &Bytes, at: usize) -> V {
            let from: &V = bytes_part(from, at);
            each_16(|i| u16::from_le_bytes([from[2 * i], from[2 * i + 1]]))
        }
        fn load_half(self, from: &Half, at: usize) -> V {
            let from: &[u16; 8] = half_part(from, at);
            each_16(|i| from[i])
        }
        fn store_half(self, to: &mut Half, at: usize, v: V) {
            for (i, to) in half_part_mut::<8>(to, at).iter_mut().enumerate() {
                *to = get(&v, i);
            }
        }
        fn and(self, a: V, b: V) -> V {
            each(|i| a[i] & b[i])
        }
        fn or(self, a: V, b: V) -> V {
            each(|i| a[i] | b[i])
        }
        fn without(self, a: V, b: V) -> V {
            each(|i| a[i] & !b[i])
        }
        fn choose(self, mask: V, a: V, b: V) -> V {
            each(|i| a[i] & mask[i] | b[i] & !mask[i])
        }
        fn max(self, a: V, b: V) -> V {
            each(|i| a[i].max(b[i]))
        }
        fn min(self, a: V, b: V) -> V {
            each(|i| a[i].min(b[i]))
        }
        fn table(self, x: &[u8; 16]) -> V {
            *x
        }
        fn look_up_16(self, table: V, x: V) -> V {
            each(|i| table[x[i] as usize % 16])
        }
        fn add(self, a: V, b: V) -> V {
            each(|i| a[i].wrapping_add(b[i]))
        }
        fn plus(self, a: V, b: V) -> V {
            each(|i| a[i].saturating_add(b[i]))
        }
        fn minus(self, a: V, b: V) -> V {
            each(|i| a[i].saturating_sub(b[i]))
        }
        fn above(self, a: V, b: V) -> V {
            each(|i| ((a[i] as i8 > b[i] as i8) as u8).wrapping_neg())
        }
        fn equal(self, a: V, b: V) -> V {
            each(|i| ((a[i] == b[i]) as u8).wrapping_neg())
        }
        fn add_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).wrapping_add(get(&b, i)))
        }
        fn sub_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).wrapping_sub(get(&b, i)))
        }
        fn equal_16(self, a: V, b: V) -> V {
            each_16(|i| ((get(&a, i) == get(&b, i)) as u16).wrapping_neg())
        }
        fn times_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).wrapping_mul(get(&b, i)))
        }
        fn shifted_16(self, x: V, by: u32) -> V {
            each_16(|i| get(&x, i) >> by)
        }
        fn times_32(self, x: V) -> V {
            each(|i| x[i] << 5)
        }
        fn negative(self, x: V) -> V {
            each(|i| (x[i] >> 7).wrapping_neg())
        }
        fn if_small_16(self, x: V, by: V) -> V {
            each_16(|i| get(&x, i) & !((get(&by, i) as i16 >> 15) as u16))
        }
        fn fours(self, x: &Fours, at: usize) -> [V; 2] {
            let x = &x.as_chunks::<4>().0[at / 16 % (PIECE / 16)];
            pair(|i| (x[i / 4] >> (16 * (i % 4))) as u16)
        }
        fn packed(self, x: [V; 2]) -> [V; 2] {
            [each(|i| get(&x[i / 8], i) as u8), each(|i| (get(&x[i / 8], i) >> 8) as u8)]
        }
        fn in_order(self, x: V) -> V {
            x
        }
        fn twice(self, x: V) -> [V; 2] {
            pair(|i| x[i] as u16 * 0x101)
        }
        fn low_ones(self, x: V) -> V {
            each(|i| x[i].trailing_ones() as u8)
        }
        fn symbols(self, offsets: [V; 2]) -> V {
            each(|i| offset_symbol(get(&offsets[i / 8], i) as u32) as u8)
        }
        fn look_up_32(self, table: &[u8; 32], x: V) -> V {
            each(|i| table[x[i] as usize % 32])
        }
        fn bits(self, masks: [V; 4]) -> u64 {
            let bytes = masks.as_flattened().as_chunks().0;
            bytes.iter().rev().fold(0, |all, x| {
                let bits = u64::from_le_bytes(*x) >> 7 & 0x0101_0101_0101_0101;
                all << 8 | bits.wrapping_mul(0x0102_0408_1020_4080) >> 56
            })
        }
        fn same(self, a: [&[u8; 16]; 4], b: [&[u8; 16]; 4]) -> u64 {
            self.bits(core::array::from_fn(|i| self.equal(*a[i], *b[i])))
        }
        fn same_32(self, a: &[u8; 32], b: &[u8; 32]) -> u32 {
            let half = |i: usize| self.equal(a.as_chunks().0[i], b.as_chunks().0[i]);
            self.bits([half(0), half(1), [0; 16], [0; 16]]) as u32
        }
        fn look_up(self, table: &[u8; 256], bytes: &[u8], add: u8, out: &mut [u8]) {
            look_up(table, bytes, add, out);
        }
        fn two_parts(self, from: &List<u8>, at: usize, _next: usize) -> V {
            self.load(from, at)
        }
        fn mixed(self, a: V, b: V) -> [V; 2] {
            [0, 8].map(|half| each(|i| if i % 2 == 0 { a[half + i / 2] } else { b[half + i / 2] }))
        }
        fn first_16(self, from: &[u16; 32]) -> [V; 2] {
            pair(|i| from[i])
        }
        fn row_16(self, from: &[u16; 16], part: usize) -> V {
            each_16(|i| from[part % 2 * 8 + i])
        }
        fn set_row_16(self, to: &mut [u16; 16], part: usize, v: V) {
            for (i, to) in to.as_chunks_mut::<8>().0[part % 2].iter_mut().enumerate() {
                *to = get(&v, i);
            }
        }
        fn wide(self, from: &Row, half: usize, part: usize) -> V {
            each_16(|i| (from[16 * half + 8 * part + i] as i8 as u16) << 5)
        }
        fn plus_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).saturating_add(get(&b, i)))
        }
        fn minus_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).saturating_sub(get(&b, i)))
        }
        fn min_16(self, a: V, b: V) -> V {
            each_16(|i| get(&a, i).min(get(&b, i)))
        }
        fn push_4(self, set: &mut [u32; 4], new: u32) -> u32 {
            let [a, b, c, d] = *set;
            *set = [new, a, b, c];
            [a, b, c, d].map(|old| new.wrapping_sub(old)).into_iter().min().unwrap()
        }
        fn push_set(self, set: &mut [u32; 4], new: u32, by: &mut [u16; 4]) {
            let [a, b, c, d] = *set;
            *by = [a, b, c, d].map(|old| new.wrapping_sub(old).wrapping_sub(1).min(0xffff) as u16);
            *set = [new, a, b, c];
        }
        fn sets(self, from: &[[u16; 4]; 4]) -> V {
            each_16(|i| from[i / 4][i % 4])
        }
        fn store_sets(self, to: &mut [[u16; 4]; 4], v: V) {
            (0..8).for_each(|i| to[i / 4][i % 4] = get(&v, i));
        }
        fn turned(self, x: V) -> [V; 3] {
            [1, 2, 3].map(|by| each_16(|i| get(&x, i ^ by)))
        }
        fn lowest(self, sets: [V; 4]) -> V {
            each_16(|i| (0..4).map(|j| get(&sets[i / 2], i % 2 * 4 + j)).min().unwrap())
        }
        fn runs(self, from: &[u32; 32]) -> [V; 2] {
            [each(|i| (from[i] >> 16).trailing_ones() as u8), each(|i| (from[i] << 16).leading_ones() as u8)]
        }
    }
}
