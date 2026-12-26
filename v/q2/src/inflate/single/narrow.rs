//! The loop for CPUs whose registers only have 32 bits. With 64 bits of the input, every shift would take six instructions there.
use super::*;

/// After each load, so many bits are valid at least. An entry with a length uses up to 17, and an offset up to 21.
const FULL: u32 = 24;

/// See [`fast`].
#[inline(never)]
pub(super) fn fast_narrow(t: View, s: &mut Input, out: &mut Output) -> (u64, usize) {
    let View { litlen, offset: offsets, .. } = t;
    let Output { data: out, at, max } = out;
    let (mut pos, mut at) = (s.pos, *at);
    // A round loads up to three times. In the last bytes of a piece, `careful` does the rest.
    let Some(data) = s.data.get(..s.near) else { return (pos, at) };
    let (Some(last), Some(limit)) = (data.len().checked_sub(12), out.len().checked_sub(ROUND)) else {
        return (pos, at);
    };
    let Some(mask) = litlen.len().checked_sub(1) else { return (pos, at) };
    let last_from = out.len() - 16;
    let limit = limit.min(*max);
    loop {
        let mut next = (pos >> 3) as usize;
        if next > last {
            return (pos, at);
        }
        // The low 5 bits of `left` say how many bits of `buf` are valid at least, and `next` is the byte behind them.
        let mut buf = load32(data, next) >> (pos & 7);
        let mut left = FULL - (pos & 7) as u32;
        next += FULL as usize / 8;
        // An entry that the loop can't decode, and how many of its bits aren't in `buf` any more
        let (e, used) = loop {
            if next > last || at > limit {
                return (8 * next as u64 - (left & 31) as u64, at);
            }
            let input: &[u8; 12] = data[next..].first_chunk().unwrap();
            let mut n = 0;
            let mut refill = |buf: &mut u32, left: &mut u32| {
                *buf |= load32(input, n) << (*left & 31);
                n += (!*left >> 3 & 3) as usize;
                *left |= FULL;
            };
            refill(&mut buf, &mut left);
            let window: &mut [u8; ROUND] = out[at..].first_chunk_mut().unwrap();
            let mut e = litlen[buf as usize & mask];
            let mut literals = (e >> 6 & 3) as usize;
            let mut first = 0;
            if e & (NO_OFFSET | LONG) != 0 {
                put(window, 0, ((e >> 16) as u16).to_le_bytes());
                if unlikely(literals == 3) {
                    next += n;
                    break (e, 0);
                }
                buf >>= e & 31;
                left = left.wrapping_sub(e);
                first = literals;
                e = litlen[buf as usize & mask];
                literals = (e >> 6 & 3) as usize;
                if e & (NO_OFFSET | LONG) != 0 {
                    put(window, first, ((e >> 16) as u16).to_le_bytes());
                    at += first;
                    next += n;
                    if unlikely(literals == 3) {
                        break (e, 0);
                    }
                    buf >>= e & 31;
                    left = left.wrapping_sub(e);
                    at += literals;
                    continue;
                }
                refill(&mut buf, &mut left);
            }
            // Without a literal in front of the match, two bytes go where nobody has to wait for them.
            let (done, text) = if literals == 3 { (first, first + 16) } else { (first + literals, first) };
            put(window, text, ((e >> 16) as u16).to_le_bytes());
            let to = at + done;
            let end = at + first + literals + (e >> 24) as usize + extra(buf, e);
            buf >>= e & 31;
            left = left.wrapping_sub(e);
            refill(&mut buf, &mut left);
            let o = offsets[buf as u8 as usize];
            let offset = (o >> 16) as usize + extra(buf, o);
            let from = to.wrapping_sub(offset); // too large if the offset is
            if unlikely(from > last_from) || unlikely(o & LONG != 0) {
                at += first;
                next += n;
                break (0, e & 63);
            }
            buf >>= o & 31;
            left = left.wrapping_sub(o);
            next += n;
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
        pos = 8 * next as u64 - (left & 31) as u64 - used as u64;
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
