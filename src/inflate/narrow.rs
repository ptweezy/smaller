//! The loop of `single.rs` for CPUs whose registers have 32 bits. With 64 bits in the buffer, every shift would take several instructions.
use super::input::Input;
use super::single::{ENDED, Output, ROUND, copy_plain};
use super::tables::*;
use crate::common::*;
use core::hint::cold_path;

/// So many bits an offset can use if there is a [`Large`] table: then the next index is still there of the 32 in the buffer.
pub(super) const OFFSET_MAX: u32 = 32 - LITLEN_BITS as u32;
/// So many bytes are copied at once.
const UNIT: usize = if cfg!(target_feature = "sse2") { 16 } else { 4 };

/// The same as `fast` in `single.rs`. Each kind of table has a loop of its own: with a [`Large`] one, the compiler knows how many bits the
/// index has, and it contains all extra bits of a length, unless the entry is `SPECIAL` anyway.
#[inline(never)]
pub(super) fn fast(t: &View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    if let Some(litlen) = t.litlen.first_chunk::<{ 1 << LITLEN_BITS }>() {
        return fast_loop::<true>(|b| litlen[b as usize % (1 << LITLEN_BITS)], t, s, out);
    }
    let Some(mask) = t.litlen.len().checked_sub(1) else { return (s.pos, out.at) };
    fast_loop::<false>(|b| t.litlen[b as usize & mask], t, s, out)
}

/// The extra bits of an entry (see [`extra`])
#[inline(always)]
fn extra_bits(b: u32, e: u32) -> usize {
    ((b & !(!0 << (e & 31))) >> (e >> 9 & 31)) as usize
}

/// This leaves what isn't in the tables to `careful`, and the last bytes of the input, too. Doing that in here would take registers from
/// the usual symbols.
#[inline(always)]
fn fast_loop<const LARGE: bool>(
    look_up: impl Fn(u32) -> u32,
    t: &View,
    s: &mut Input,
    out: &mut Output,
) -> (u64, usize) {
    let offsets = &t.small.offset;
    let Output { data: out, at, max } = out;
    let mut at = *at;
    let nothing = (s.pos, at);
    // The position counts from here on, so that it has 32 bits, too.
    let start = (s.pos >> 3) as usize;
    let mut pos = s.pos as u32 & 7;
    let end = s.near.min(start.saturating_add(1 << 28));
    let Some(data @ [_, behind @ ..]) = s.data.get(start..end) else { return nothing };
    // The last one of these bytes can be behind the end, so the loop doesn't read it.
    let (Some(first), Some(last), Some(limit)) =
        (data.first_chunk(), behind.len().checked_sub(5), out.len().checked_sub(ROUND))
    else {
        return nothing;
    };
    let limit = limit.min(*max);

    let mut buf = u32::from_le_bytes(*first) >> pos;
    let mut e = look_up(buf);
    while at <= limit {
        /// Makes all 32 bits of `buf` valid. The lowest ones already are, up to the end of their byte.
        macro_rules! refill {
            ($pos:expr) => {
                let next = ($pos >> 3) as usize;
                if unlikely(next > last) {
                    break;
                }
                buf |= load32(behind, next) << (8 - ($pos & 7));
            };
        }
        refill!(pos);
        let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
        put(window, 0, ((e >> 16) as u16).to_le_bytes());
        let (n, used) = ((e >> 6 & 3) as usize, e & 31);
        if e & LITERALS != 0 {
            buf >>= used;
            pos += used;
            at += n;
            e = look_up(buf);
            continue;
        }
        let mut len = (e >> 24) as usize + if LARGE { 0 } else { extra_bits(buf, e) };
        buf >>= used; // up to 11 + 5 bits, which leaves enough for the index
        let o = offsets[buf as u8 as usize];
        refill!(pos + used);
        let offset = (o >> 16) as usize + extra_bits(buf, o);
        let mut to = at + n;
        let from = to.wrapping_sub(offset); // too large if the offset is
        let right = if UNIT == 4 { offset >= 4 } else { offset >= len };
        if likely(n != 3) && likely(right && from <= limit) {
            macro_rules! copy {
                ($start:literal) => {
                    for i in ($start..$start + 16).step_by(UNIT) {
                        let part: [u8; UNIT] = *chunk(out[from..].first_chunk::<ROUND>().unwrap(), i);
                        put(out[at..].first_chunk_mut::<ROUND>().unwrap(), n + i, part);
                    }
                };
            }
            copy!(0);
            if len > 16 {
                copy!(16);
            }
        } else {
            cold_path();
            if n == 3 {
                if e & (LONG | NO_OFFSET) != 0 {
                    break;
                }
                (to, len) = (at, len + MIN_MATCH);
            }
            if offset.wrapping_sub(1) >= to {
                break; // It isn't in the table, or is invalid.
            }
            copy_plain(out, to, offset, len);
        }
        buf >>= o & 31;
        pos += used + (o & 31);
        at = to + len;
        e = look_up(buf);
    }
    let pos = 8 * start as u64 + pos as u64;
    // Behind the end of the room, nothing counts as done, not even the end of the block. The next call stops in front of it.
    if at <= limit && e & UNKNOWN == END_OF_BLOCK {
        return (pos + (e & 31) as u64 | ENDED, at);
    }
    (pos, at)
}
