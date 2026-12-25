//! The replay for NEON, with groups of 8 records, which stay in registers
use super::groups::*;
use super::*;
use crate::mem::*;
use core::arch::aarch64::*;

const G: usize = 8;
/// From how many on, `Large::longer` are many
const OFTEN: [u32; 2] = [(1 << 15) / 24, (1 << 15) / 16];

/// What a group does, without knowing where it starts: 16 bits per record
#[derive(Clone, Copy)]
struct Group {
    /// How many bytes of output there are, and how many of them are literals
    size: uint16x8_t,
    literals: uint16x8_t,
    /// How far back the bytes to copy are. For records without a match, that is some place that can be read.
    offset: uint16x8_t,
    /// The match's offset, or 0 if there is none, or if it is too large
    reach: uint16x8_t,
    /// The literals: 32 bits per record
    text: [uint16x8_t; 2],
    /// One byte for each record: not 0 if it needs more than the usual copy, or if it is something else
    special: u64,
}

/// Where the output of records 0 to 3 and 4 to 7 goes, and where it comes from
#[derive(Clone, Copy)]
struct Places {
    start: [u64; 2],
    to: [u64; 2],
    from: [u64; 2],
}

/// Number k of the eight in two registers (which an index would put in memory)
#[inline(always)]
fn pick(v: [u64; 2], k: usize) -> usize {
    ((if k < 4 { v[0] } else { v[1] }) >> (16 * (k % 4))) as u16 as usize
}

#[target_feature(enable = "neon")]
#[inline]
fn halves(v: uint16x8_t) -> [u64; 2] {
    let v = vreinterpretq_u64_u16(v);
    [vgetq_lane_u64::<0>(v), vgetq_lane_u64::<1>(v)]
}
#[target_feature(enable = "neon")]
#[inline]
fn set(v: u32) -> uint16x8_t {
    vdupq_n_u16(v as u16)
}
/// Which matches are longer than what is copied, or repeat what they have written themselves: one byte for each. The same goes for
/// records that are neither literals nor a match: they have a size, but nothing else.
#[target_feature(enable = "neon")]
#[inline]
fn too_long(size: uint16x8_t, literals: uint16x8_t, reach: uint16x8_t, copied: uint16x8_t) -> u64 {
    bytes(vcgtq_u16(size, vaddq_u16(literals, vminq_u16(reach, copied))))
}
/// How far copies in steps of 32 bytes can be right
#[target_feature(enable = "neon")]
#[inline]
fn in_steps(reach: uint16x8_t) -> uint16x8_t {
    vqaddq_u16(reach, vbicq_u16(reach, set(31)))
}
#[target_feature(enable = "neon")]
#[inline]
fn bytes(v: uint16x8_t) -> u64 {
    vget_lane_u64::<0>(vreinterpret_u64_u8(vmovn_u16(v)))
}

/// `copied` is how many bytes every record gets at first.
#[target_feature(enable = "neon")]
#[inline]
fn prepare(e: &[u32; G], c: &[u32; G], x: &[u32; G], copied: uint16x8_t) -> Group {
    let load = |v: &[u32; 8]| {
        let v = v.as_chunks::<4>().0;
        (load128_32(&v[0]), load128_32(&v[1]))
    };
    let low = |a, b| vuzp1q_u16(vreinterpretq_u16_u32(a), vreinterpretq_u16_u32(b));
    let high = |a, b| vuzp2q_u16(vreinterpretq_u16_u32(a), vreinterpretq_u16_u32(b));
    let ((e0, e1), (c0, c1), (x0, x1)) = (load(e), load(c), load(x));
    let (el, eh, xh) = (low(e0, e1), high(e0, e1), high(x0, x1));

    // The offsets (see `offset_x`)
    let extra = |c, x| {
        let c = vshlq_u32(c, vreinterpretq_s32_u32(vsubq_u32(vdupq_n_u32(32), x)));
        vshlq_u32(c, vreinterpretq_s32_u32(vshrq_n_u32::<8>(x)))
    };
    let offset = vaddq_u16(low(extra(c0, x0), extra(c1, x1)), xh);

    // The number of literals and the length. For a long match, they are 3 and the length - 3. Without a match, there may be another
    // literal: `x` has the bit for that in the same place as the entry has NO_OFFSET.
    let none = vtstq_u16(el, set(NO_OFFSET));
    let num = vandq_u16(vshrq_n_u16::<6>(el), set(3));
    let is_long = vceqq_u16(num, set(3));
    let num = vsraq_n_u16::<8>(num, vandq_u16(vandq_u16(el, xh), set(NO_OFFSET)));
    let size = vsraq_n_u16::<8>(num, vbicq_u16(eh, none));
    let literals = vbicq_u16(num, is_long);
    // That one goes behind the one or two of the entry. (What is behind the last one doesn't matter.)
    let two = vbslq_u16(vtstq_u16(el, set(2 << 6)), eh, vsliq_n_u16::<8>(eh, xh));
    let text = [vzip1q_u16(two, xh), vzip2q_u16(two, xh)];
    let reach = vbicq_u16(offset, none);
    Group { size, literals, offset, reach, text, special: too_long(size, literals, reach, copied) }
}

/// Finds offsets that are too large for a group that starts at `at`. Without a match, the offset is one that may be too large for
/// this place, too.
#[target_feature(enable = "neon")]
#[inline]
fn at_the_start(g: Group, at: u64) -> Group {
    let start = vdupq_n_u16(at as u16);
    // (A match could also come from what this group writes itself. The plain code finds that out.)
    let bad = vcgtq_u16(g.reach, start);
    Group { offset: vminq_u16(g.offset, start), reach: vbicq_u16(g.reach, bad), special: g.special | bytes(bad), ..g }
}

/// Writes the output of a group, and copies SIZE bytes for every record. All arguments are in registers.
#[target_feature(enable = "neon")]
#[inline]
fn write<const SIZE: usize>(w: &mut Window, text: [uint16x8_t; 2], p: Places) -> Option<()> {
    macro_rules! write {
        ($half:literal: $($k:literal)*) => {$(
            let part = |v: [u64; 2]| (v[$half] >> (16 * $k)) as u16 as usize;
            *room(w, part(p.start))? = vgetq_lane_u32::<$k>(vreinterpretq_u32_u16(text[$half])).to_le_bytes();
            let (to, from) = (part(p.to), part(p.from));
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
    write!(0: 0 1 2 3);
    write!(1: 0 1 2 3);
    Some(())
}

/// Copies what is behind the first 64 bytes of the matches in `long` (one byte for each record). Then the usual copies can follow:
/// those of the records in front of a long match don't reach that far, and those behind it overwrite what this writes too much.
/// That isn't possible for matches that need something that the group writes itself. It starts at `begin`. Returns those, what is
/// no match, and what has no room near the end of the window.
#[target_feature(enable = "neon")]
#[inline]
fn ends(w: &mut Window, g: Group, p: Places, begin: u64, long: u64) -> u64 {
    let from = vreinterpretq_u16_u64(vcombine_u64(vcreate_u64(p.from[0]), vcreate_u64(p.from[1])));
    let end = vaddq_u16(from, vsubq_u16(g.size, g.literals));
    let mut other = long & bytes(vorrq_u16(vcgtq_u16(end, set(begin as u32)), vceqzq_u16(g.reach)));
    let mut far = long & !other;
    while far != 0 {
        let k = far.trailing_zeros() as usize / 8;
        if copy_end(w, pick(p.to, k), pick(p.from, k)).is_none() {
            other |= 1 << (8 * k);
        }
        far &= !(0xff << (8 * k));
    }
    other
}

/// Writes the output of a group in which some match can't be copied like that: those in `other`. It ends at `end`. Returns the first
/// record that is something else than literals or a match, if there is one.
#[target_feature(enable = "neon")]
#[cold]
#[inline(never)]
fn special(w: &mut Window, g: &Group, p: &Places, end: u64, mut other: u64) -> Option<usize> {
    let mut text = [[0u32; 4]; 2];
    store128_32(&mut text[0], vreinterpretq_u32_u16(g.text[0]));
    store128_32(&mut text[1], vreinterpretq_u32_u16(g.text[1]));
    for (k, text) in text.as_flattened().iter().enumerate() {
        *room(w, pick(p.start, k))? = text.to_le_bytes();
        let (to, from) = (pick(p.to, k), pick(p.from, k));
        for i in [0, 32] {
            let Some(bytes) = read::<32>(w, from + i) else { break };
            let Some(room) = room(w, to + i) else { break };
            *room = bytes;
        }
        if other & 1 != 0 {
            if pick(halves(g.reach), k) == 0 {
                return Some(k);
            }
            copy_any(w, to, from, if k == G - 1 { end as usize } else { pick(p.start, k + 1) });
        }
        other >>= 8;
    }
    None
}

/// Writes the output of whole groups (see [`Work`]). It copies 16 bytes for each record of a group if no match among them is longer
/// than `short[0]`, or 32 if none is longer than `short[1]`, or else 64.
#[target_feature(enable = "neon")]
#[inline(never)]
fn work(short: [u32; 2], w: &mut Window, limit: usize, records: Records, at: &mut usize) -> (usize, Stop) {
    // Multiplying by this adds up numbers that are in one register. (There is no carry: all sums are below 2^16.)
    const EACH: u64 = 0x0001_0001_0001_0001;
    let short = short.map(|n| set(n));
    let next = |(e, (c, x)): (&[u32; G], (&[u32; G], &[u32; G]))| prepare(e, c, x, short[0]);
    let (e, c, x) = (records.entry.as_chunks().0, records.rest.as_chunks().0, records.x.as_chunks().0);
    let mut groups = e.iter().zip(c.iter().zip(x)).map(next);
    let mut begin = *at as u64;
    let mut n = 0;
    let mut stop = Stop::Done;
    let mut group = groups.next();
    while let Some(mut g) = group {
        if begin < WINDOW_SIZE as u64 {
            g = at_the_start(g, begin);
        }
        let (size, literals, offset) = (halves(g.size), halves(g.literals), halves(g.offset));
        let sums = size.map(|size| size.wrapping_mul(EACH));
        let middle = begin + (sums[0] >> 48);
        let end = middle + (sums[1] >> 48);
        if end > limit as u64 {
            stop = Stop::Room;
            break;
        }
        let start = [
            (sums[0] << 16).wrapping_add(begin.wrapping_mul(EACH)),
            (sums[1] << 16).wrapping_add(middle.wrapping_mul(EACH)),
        ];
        let to = [start[0].wrapping_add(literals[0]), start[1].wrapping_add(literals[1])];
        let from = [to[0].wrapping_sub(offset[0]), to[1].wrapping_sub(offset[1])];
        let places = Places { start, to, from };
        // The next group is looked at before this one's output is written. So it will be known in time how much that one has to
        // copy, and the CPU loses little time if it has guessed wrong.
        group = groups.next();
        if g.special == 0 {
            write::<16>(w, g.text, places);
        } else if too_long(g.size, g.literals, g.reach, short[1]) == 0 {
            write::<32>(w, g.text, places);
        } else {
            let long = too_long(g.size, g.literals, in_steps(g.reach), set(64));
            let other = if long == 0 { 0 } else { ends(w, g, places, begin, long) };
            if other == 0 {
                write::<64>(w, g.text, places);
            } else if let Some(k) = special(w, &{ g }, &{ places }, end, other) {
                n += k;
                begin = pick(start, k) as u64;
                stop = Stop::Other;
                break;
            }
        }
        begin = end;
        n += G;
    }
    *at = begin as usize;
    (n, stop)
}

simd_fn! { Neon = "neon"; pub(super) fn replay(t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    // If there are many longer matches, the CPU can't guess which groups have some. Then all of them get the longer copies.
    let short = [if t.longer[0] > OFTEN[0] { 0 } else { 16 }, if t.longer[1] > OFTEN[1] { 0 } else { 32 }];
    let window = |w: &mut Window, limit, records: Records, at: &mut usize| work(short, w, limit, records, at);
    drive(t, records, out, &window)
} }
