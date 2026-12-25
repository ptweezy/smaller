//! The steps that work on several numbers at once: with the instructions that all 64-bit x86 and ARM CPUs have, with
//! AVX2, and without any
use super::block::Matches;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use crate::cpu::Neon;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use crate::cpu::{Avx2, Sse2};
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
use crate::mem::*;
#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
use core::arch::aarch64::*;
#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
use core::arch::x86_64::*;

/// Defines a function twice on x86: also for CPUs with BMI2, which can shift by any number in one step, and AVX2.
macro_rules! for_all_cpus {
    ($(#[$m:meta])* fn $name:ident($($a:ident: $t:ty),*) -> $r:ty $body:block) => {
        $(#[$m])*
        fn $name($($a: $t),*) -> $r {
            #[inline(always)]
            fn all($($a: $t),*) -> $r $body
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt"; fn avx2($($a: $t),*) -> $r { all($($a),*) } }
            #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
            if let Some(cpu) = crate::cpu::Avx2::get() {
                return avx2(cpu, $($a),*);
            }
            all($($a),*)
        }
    };
}

/// What the CPU can do that not all others of its kind can
#[derive(Clone, Copy)]
pub(super) struct Cpu {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    pub(super) avx2: Option<Avx2>,
}
impl Cpu {
    pub(super) const PLAIN: Cpu = Cpu {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        avx2: None,
    };
}

/// Matches are looked at in batches of this size, and in groups of 16.
pub(super) const BATCH: usize = 64;
const LANES: usize = 16;
pub(super) const LONG: u32 = 1 << 31;
const _: () = assert!(Matches::SLACK >= LANES);

zeroable! {
    /// What the next step needs to know about a batch of matches
    pub(super) struct Batch {
        /// `(end - start) << 21`, plus `offset - 1` as a float (0.75 for 0) shifted right by 6, plus a constant.
        /// There is room behind them, because 8 are read at once.
        pub(super) tokens: [[u32; LANES]; BATCH / LANES + 1],
        /// The number of literals before the next match, plus [`LONG`] if this one is too long for a row of the table
        pub(super) literals: [[u32; LANES]; BATCH / LANES],
        /// The end of the match
        pub(super) end: [[u32; LANES]; BATCH / LANES],
    }
}

/// 16 matches, and the start of the one behind them
type Group<'a> = (&'a [u32; LANES + 1], &'a [u32; LANES], &'a [u32; LANES]);
#[inline(always)]
fn group<'a>(m: &Matches<'a>, first: usize) -> Group<'a> {
    let [start, end, offset] = [&m.start[first..], &m.end[first..], &m.offset[first..]];
    (start.first_chunk().unwrap(), end.first_chunk().unwrap(), offset.first_chunk().unwrap())
}

/// Prepares up to 64 matches from `first` on. Returns a bit for each where `literals` isn't 0.
#[inline(always)]
pub(super) fn prepare(
    cpu: Cpu,
    m: &Matches,
    first: usize,
    count: usize,
    longest: u32,
    add: u32,
    to: &mut Batch,
) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = cpu.avx2 {
        return prepare_avx2(cpu, m, first, count, longest, add, to);
    }
    let _ = cpu;
    prepare_plain(m, first, count, longest, add, to)
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
fn prepare_plain(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    prepare_sse2(Sse2::get(), m, first, count, longest, add, to)
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Sse2 = "sse2";
fn prepare_sse2(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    let mut special = 0;
    for k in 0..count.div_ceil(LANES) {
        let (start, end, offset) = group(m, first + LANES * k);
        let k = k % (BATCH / LANES);
        let mut none = [_mm_setzero_si128(); 4];
        for i in 0..4 {
            let load = |a: &[u32; LANES]| load128(&a.as_chunks::<4>().0[i]);
            let store = |a: &mut [u32; LANES], v| store128(&mut a.as_chunks_mut::<4>().0[i], v);
            let end = load(end);
            store(&mut to.end[k], end);
            let len = _mm_sub_epi32(end, load(start.first_chunk().unwrap()));
            let offset = _mm_cvtepi32_ps(_mm_add_epi32(load(offset), _mm_set1_epi32(-1)));
            let bits = _mm_srli_epi32::<6>(_mm_castps_si128(_mm_max_ps(offset, _mm_set1_ps(0.75))));
            let token = _mm_add_epi32(_mm_add_epi32(_mm_slli_epi32::<21>(len), bits), _mm_set1_epi32(add as i32));
            store(&mut to.tokens[k], token);
            let literals = _mm_sub_epi32(load(start.last_chunk().unwrap()), end);
            let literals = _mm_or_si128(literals, _mm_slli_epi32::<31>(_mm_cmpgt_epi32(len, _mm_set1_epi32(longest as i32))));
            store(&mut to.literals[k], literals);
            none[i] = _mm_cmpeq_epi32(literals, _mm_setzero_si128());
        }
        let [a, b, c, d] = none;
        let none = _mm_movemask_epi8(_mm_packs_epi16(_mm_packs_epi32(a, b), _mm_packs_epi32(c, d))) as u16;
        special |= (!none as u64) << (LANES * k);
    }
    special
}}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn prepare_avx2(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    let mut special = 0;
    for k in 0..count.div_ceil(LANES) {
        let (start, end, offset) = group(m, first + LANES * k);
        let k = k % (BATCH / LANES);
        let mut none = [_mm256_setzero_si256(); 2];
        for i in 0..2 {
            let load = |a: &[u32; LANES]| load256(&a.as_chunks::<8>().0[i]);
            let store = |a: &mut [u32; LANES], v| store256(&mut a.as_chunks_mut::<8>().0[i], v);
            let end = load(end);
            store(&mut to.end[k], end);
            let len = _mm256_sub_epi32(end, load(start.first_chunk().unwrap()));
            let offset = _mm256_cvtepi32_ps(_mm256_add_epi32(load(offset), _mm256_set1_epi32(-1)));
            let bits = _mm256_srli_epi32::<6>(_mm256_castps_si256(_mm256_max_ps(offset, _mm256_set1_ps(0.75))));
            let token = _mm256_add_epi32(_mm256_slli_epi32::<21>(len), bits);
            store(&mut to.tokens[k], _mm256_add_epi32(token, _mm256_set1_epi32(add as i32)));
            let literals = _mm256_sub_epi32(load(start.last_chunk().unwrap()), end);
            let literals = _mm256_or_si256(literals, _mm256_slli_epi32::<31>(_mm256_cmpgt_epi32(len, _mm256_set1_epi32(longest as i32))));
            store(&mut to.literals[k], literals);
            none[i] = _mm256_cmpeq_epi32(literals, _mm256_setzero_si256());
        }
        let both = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packs_epi32(none[0], none[1]));
        let bytes = _mm_packs_epi16(_mm256_castsi256_si128(both), _mm256_extracti128_si256::<1>(both));
        special |= (!_mm_movemask_epi8(bytes) as u16 as u64) << (LANES * k);
    }
    special
}}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
fn prepare_plain(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    prepare_neon(Neon::get(), m, first, count, longest, add, to)
}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
fn prepare_neon(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    let mut special = 0;
    for k in 0..count.div_ceil(LANES) {
        let (start, end, offset) = group(m, first + LANES * k);
        let k = k % (BATCH / LANES);
        let mut some = [vdupq_n_u32(0); 4];
        for i in 0..4 {
            let load = |a: &[u32; LANES]| load128_32(&a.as_chunks::<4>().0[i]);
            let store = |a: &mut [u32; LANES], v| store128_32(&mut a.as_chunks_mut::<4>().0[i], v);
            let end = load(end);
            store(&mut to.end[k], end);
            let len = vsubq_u32(end, load(start.first_chunk().unwrap()));
            let offset = vcvtq_f32_s32(vreinterpretq_s32_u32(vsubq_u32(load(offset), vdupq_n_u32(1))));
            let bits = vreinterpretq_u32_f32(vmaxq_f32(offset, vdupq_n_f32(0.75)));
            store(&mut to.tokens[k], vsraq_n_u32::<6>(vaddq_u32(vshlq_n_u32::<21>(len), vdupq_n_u32(add)), bits));
            let literals = vsubq_u32(load(start.last_chunk().unwrap()), end);
            let literals = vorrq_u32(literals, vshlq_n_u32::<31>(vcgtq_u32(len, vdupq_n_u32(longest))));
            store(&mut to.literals[k], literals);
            some[i] = vtstq_u32(literals, literals);
        }
        let [a, b, c, d] = some.map(|v| vreinterpretq_u16_u32(v));
        let bytes = vuzp1q_u8(vreinterpretq_u8_u16(vuzp1q_u16(a, b)), vreinterpretq_u8_u16(vuzp1q_u16(c, d)));
        let bits = vandq_u8(bytes, vreinterpretq_u8_u64(vdupq_n_u64(0x8040_2010_0804_0201)));
        let some = vaddv_u8(vget_low_u8(bits)) as u64 | (vaddv_u8(vget_high_u8(bits)) as u64) << 8;
        special |= some << (LANES * k);
    }
    special
}}

#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
#[inline(never)]
fn prepare_plain(m: &Matches, first: usize, count: usize, longest: u32, add: u32, to: &mut Batch) -> u64 {
    let mut special = 0;
    for k in 0..count.div_ceil(LANES) {
        let (start, end, offset) = group(m, first + LANES * k);
        let k = k % (BATCH / LANES);
        for i in 0..LANES {
            let len = end[i].wrapping_sub(start[i]);
            // The float without a float unit
            let x = offset[i].wrapping_sub(1);
            let zeros = x.leading_zeros();
            let bits = if x == 0 { 0xfd_0000 } else { ((158 - zeros) << 17) + (x << zeros << 1 >> 15) };
            to.tokens[k][i] = (len << 21).wrapping_add(bits).wrapping_add(add);
            let literals = start[i + 1].wrapping_sub(end[i]) | if len > longest { LONG } else { 0 };
            (to.end[k][i], to.literals[k][i]) = (end[i], literals);
            special |= ((literals != 0) as u64) << (LANES * k + i);
        }
    }
    special
}

/// A bit for each count that isn't 0
#[inline(always)]
pub(super) fn used(counts: &[u32; 32]) -> u32 {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    return used_sse2(Sse2::get(), counts);
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return used_neon(Neon::get(), counts);
    #[cfg(not(any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
    )))]
    counts.iter().rev().fold(0, |mask, &count| mask << 1 | (count != 0) as u32)
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Sse2 = "sse2";
fn used_sse2(counts: &[u32; 32]) -> u32 {
    let counts = counts.as_chunks::<4>().0;
    let load = |i: usize| load128(&counts[i]);
    let sixteen = |i: usize| {
        let (a, b) = (_mm_packs_epi32(load(i), load(i + 1)), _mm_packs_epi32(load(i + 2), load(i + 3)));
        _mm_movemask_epi8(_mm_cmpeq_epi8(_mm_packs_epi16(a, b), _mm_setzero_si128())) as u32
    };
    !(sixteen(0) | sixteen(4) << 16)
}}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
fn used_neon(counts: &[u32; 32]) -> u32 {
    let counts = counts.as_chunks::<4>().0;
    let load = |i: usize| load128_32(&counts[i]);
    let bits = vreinterpretq_u8_u64(vdupq_n_u64(0x8040_2010_0804_0201));
    let sixteen = |i: usize| {
        let a = vqmovn_high_u32(vqmovn_u32(load(i)), load(i + 1));
        let b = vqmovn_high_u32(vqmovn_u32(load(i + 2)), load(i + 3));
        let all = vqmovn_high_u16(vqmovn_u16(a), b);
        vandq_u8(vtstq_u8(all, all), bits)
    };
    let all = vpaddq_u8(sixteen(0), sixteen(4));
    let all = vpaddq_u8(all, all);
    vgetq_lane_u32::<0>(vreinterpretq_u32_u8(vpaddq_u8(all, all)))
}}

/// The sums of all rows and those of all columns, which must not get larger than 65535 all together
#[inline(always)]
pub(super) fn add_up(counts: &[[u16; 32]; 32]) -> ([u16; 32], [u16; 32]) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    return add_up_sse2(Sse2::get(), counts);
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return add_up_neon(Neon::get(), counts);
    #[cfg(not(any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
    )))]
    {
        // Four counts fit in 64 bits.
        let (mut rows, mut columns) = ([0; 32], [0; 8]);
        for (sum, row) in rows.iter_mut().zip(counts) {
            let mut sums = [0; 2];
            for (i, n) in row.as_chunks::<4>().0.iter().enumerate() {
                let counts = n[0] as u64 | (n[1] as u64) << 16 | (n[2] as u64) << 32 | (n[3] as u64) << 48;
                columns[i] += counts;
                sums[i % 2] += counts;
            }
            *sum = ((sums[0] + sums[1]).wrapping_mul(0x0001_0001_0001_0001) >> 48) as u16;
        }
        (rows, core::array::from_fn(|i| (columns[i / 4] >> (i % 4 * 16)) as u16))
    }
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Sse2 = "sse2";
fn add_up_sse2(counts: &[[u16; 32]; 32]) -> ([u16; 32], [u16; 32]) {
    let (mut rows, mut all, mut columns) = ([0; 32], [_mm_setzero_si128(); 4], [0; 32]);
    for (sum, row) in rows.iter_mut().zip(counts) {
        let mut sums = _mm_setzero_si128();
        for i in 0..4 {
            let counts = load128(&row.as_chunks::<8>().0[i]);
            (all[i], sums) = (_mm_add_epi16(all[i], counts), _mm_add_epi16(sums, counts));
        }
        let sums = _mm_add_epi16(sums, _mm_unpackhi_epi64(sums, sums));
        *sum = ((_mm_cvtsi128_si64(sums) as u64).wrapping_mul(0x0001_0001_0001_0001) >> 48) as u16;
    }
    for i in 0..4 {
        store128(&mut columns.as_chunks_mut::<8>().0[i], all[i]);
    }
    (rows, columns)
}}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
fn add_up_neon(counts: &[[u16; 32]; 32]) -> ([u16; 32], [u16; 32]) {
    let (mut rows, mut all, mut columns) = ([0; 32], [vdupq_n_u16(0); 4], [0; 32]);
    for (sum, row) in rows.iter_mut().zip(counts) {
        let mut sums = vdupq_n_u16(0);
        for i in 0..4 {
            let counts = load128_16(&row.as_chunks::<8>().0[i]);
            (all[i], sums) = (vaddq_u16(all[i], counts), vaddq_u16(sums, counts));
        }
        *sum = vaddvq_u16(sums);
    }
    for i in 0..4 {
        store128_16(&mut columns.as_chunks_mut::<8>().0[i], all[i]);
    }
    (rows, columns)
}}

/// A bit for each byte that is the same in both
#[inline(never)]
pub(super) fn equal(a: &[u8; 64], b: &[u8; 64]) -> u64 {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    return equal_sse2(Sse2::get(), a, b);
    #[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
    return equal_neon(Neon::get(), a, b);
    #[cfg(not(any(
        all(target_arch = "x86_64", target_feature = "sse2"),
        all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
    )))]
    a.as_chunks().0.iter().zip(b.as_chunks().0).rev().fold(0, |mask, (&a, &b)| {
        let differs = u64::from_le_bytes(a) ^ u64::from_le_bytes(b);
        // The highest bit of each byte that is 0 now, and then all of them in the highest byte
        let same = !(((differs & !HIGH) + !HIGH) | differs) & HIGH;
        mask << 8 | (same >> 7).wrapping_mul(0x0102_0408_1020_4080) >> 56
    })
}
#[cfg(not(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
)))]
const HIGH: u64 = 0x8080_8080_8080_8080;

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Sse2 = "sse2";
fn equal_sse2(a: &[u8; 64], b: &[u8; 64]) -> u64 {
    let same = |i: usize| {
        let same = _mm_cmpeq_epi8(load128(&a.as_chunks::<16>().0[i]), load128(&b.as_chunks::<16>().0[i]));
        _mm_movemask_epi8(same) as u16 as u64
    };
    same(0) | same(1) << 16 | same(2) << 32 | same(3) << 48
}}

#[cfg(all(target_arch = "aarch64", target_endian = "little", target_feature = "neon"))]
simd_fn! { Neon = "neon";
fn equal_neon(a: &[u8; 64], b: &[u8; 64]) -> u64 {
    let bits = vreinterpretq_u8_u64(vdupq_n_u64(0x8040_2010_0804_0201));
    let same = |i: usize| {
        let same = vceqq_u8(load128(&a.as_chunks::<16>().0[i]), load128(&b.as_chunks::<16>().0[i]));
        vandq_u8(same, bits)
    };
    let all = vpaddq_u8(vpaddq_u8(same(0), same(1)), vpaddq_u8(same(2), same(3)));
    vgetq_lane_u64::<0>(vreinterpretq_u64_u8(vpaddq_u8(all, all)))
}}
