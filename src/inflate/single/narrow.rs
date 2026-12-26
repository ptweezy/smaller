//! The loop for CPUs whose registers only have 32 bits. With 64 bits of the input, every shift would take six instructions there.
use super::*;

/// The bytes of the input for a round. (The compiler thinks that each of three entries could use 63 bits.)
const INPUT: usize = 28;

/// See [`fast`].
#[inline(never)]
pub(super) fn fast_narrow(t: View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    let View { litlen, offset: offsets, .. } = t;
    let Output { data: out, at, max } = out;
    let (mut pos, mut at) = (s.pos, *at);
    // In the last bytes of a piece, `careful` does the rest.
    let Some(data) = s.data.get(..s.near) else { return (pos, at) };
    let (Some(last), Some(limit)) = (data.len().checked_sub(INPUT), out.len().checked_sub(ROUND)) else {
        return (pos, at);
    };
    let Some(mask) = litlen.len().checked_sub(1) else { return (pos, at) };
    let last_from = out.len() - 16;
    let limit = limit.min(*max);
    loop {
        // A round starts at one of the lowest 8 bits of this byte.
        let mut next = (pos >> 3) as usize;
        let mut bit = pos as u32 & 7;
        // An entry that the loop can't decode
        let e = loop {
            if next > last || at > limit {
                return (8 * next as u64 + bit as u64, at);
            }
            let input: &[u8; INPUT] = data[next..].first_chunk().unwrap();
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            // This gets 25 bits or more: enough for the index of a second entry, or for all of an entry and its extra bits, which are
            // 17 at most, or 21 for an offset.
            let load = |bit: u32| load32(input, (bit >> 3) as usize) >> (bit & 7);
            let mut b = load32(input, 0) >> bit;
            let mut e = litlen[b as usize & mask];
            let mut literals = (e >> 6 & 3) as usize;
            let mut first = 0;
            if e & (NO_OFFSET | LONG) != 0 {
                put(window, 0, ((e >> 16) as u16).to_le_bytes());
                if unlikely(literals == 3) {
                    break e;
                }
                bit += e & 63;
                b >>= e & 31;
                first = literals;
                e = litlen[b as usize & mask];
                literals = (e >> 6 & 3) as usize;
                if e & (NO_OFFSET | LONG) != 0 {
                    put(window, first, ((e >> 16) as u16).to_le_bytes());
                    at += first;
                    if unlikely(literals == 3) {
                        break e;
                    }
                    bit += e & 63;
                    at += literals;
                    next += (bit >> 3) as usize;
                    bit &= 7;
                    continue;
                }
                b = load(bit);
            }
            // Without a literal in front of the match, two bytes go where nobody has to wait for them.
            let (done, text) = if literals == 3 { (first, first + 16) } else { (first + literals, first) };
            put(window, text, ((e >> 16) as u16).to_le_bytes());
            let to = at + done;
            let end = at + first + literals + (e >> 24) as usize + extra(b, e);
            let start = bit;
            bit += e & 63;
            b = load(bit);
            let o = offsets[b as u8 as usize];
            let offset = (o >> 16) as usize + extra(b, o);
            let from = to.wrapping_sub(offset); // too large if the offset is
            if unlikely(from > last_from) || unlikely(o & LONG != 0) {
                at += first;
                bit = start;
                break 0;
            }
            bit += o & 63;
            next += (bit >> 3) as usize;
            bit &= 7;
            let part: [u8; 16] = *out[from..].first_chunk().unwrap();
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            put(window, done, part);
            if end > to + offset.min(16) {
                cold_path();
                copy_plain(out, to, offset, end - to);
            }
            at = end;
        };
        cold_path();
        pos = 8 * next as u64 + bit as u64;
        if e & UNKNOWN == END_OF_BLOCK {
            return (pos + (e & 63) as u64 | ENDED, at);
        }
        let Some(bytes) = data.get((pos >> 3) as usize..).and_then(|d| d.first_chunk()) else { return (pos, at) };
        match step(&t, u64::from_le_bytes(*bytes) >> (pos & 7), 64, out, at, out.len()) {
            Ok((bits, end)) if end != at => (pos, at) = (pos + bits as u64, end),
            _ => return (pos, at),
        }
    }
}

/// The extra bits of an entry
#[inline(always)]
fn extra(b: u32, e: u32) -> usize {
    ((b & ((1 << (e & 31)) - 1)) >> (e >> 9 & 31)) as usize
}
