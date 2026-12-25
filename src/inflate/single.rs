//! Decodes the symbols of a block one after the other.
use super::DecompressError::{self, BadData, NoSpace, Truncated};
use super::input::Input;
use super::tables::*;
use crate::common::*;

/// Why [`fast`] has stopped
#[derive(PartialEq)]
pub(super) enum Stop {
    /// There isn't enough input or room for the output left.
    Limit,
    /// The block has ended.
    End,
    /// The next symbol needs [`one_step`].
    Rare,
}
const IN_MARGIN: usize = 32;
const OUT_MARGIN: usize = MAX_MATCH + 8 + 128;

/// Decodes up to the end of the block.
pub(super) fn decode(t: &Tables, s: &mut Input, out: &mut [u8], at: &mut usize) -> Result<(), DecompressError> {
    loop {
        if fast(t, s, out, at) == Stop::End {
            return Ok(());
        }
        if !s.can_peek() && !s.enter_tail() {
            return Err(Truncated);
        }
        if one_step(t, s, out, at)? {
            return Ok(());
        }
    }
}

/// Decodes one litlen entry, so one or two symbols, with all checks. Returns whether the block has ended.
#[inline(never)]
fn one_step(t: &Tables, s: &mut Input, out: &mut [u8], at: &mut usize) -> Result<bool, DecompressError> {
    let bad = |pos: u64| if pos + MAX_CODELEN as u64 > s.end { Truncated } else { BadData };
    let x = t.step(s.peek()).map_err(|n| bad(s.pos + n as u64))?;
    let pos = s.pos + x.bits as u64;
    if pos > s.end {
        return Err(Truncated);
    }
    s.pos = pos;
    if x.end {
        return Ok(true);
    }
    if x.offset > *at + x.num_literals {
        return Err(BadData);
    }
    let room = out.get_mut(..*at + x.num_literals + x.len).ok_or(NoSpace)?;
    room[*at..*at + x.num_literals].copy_from_slice(&x.literals[..x.num_literals]);
    for i in *at + x.num_literals..room.len() {
        room[i] = room[i - x.offset];
    }
    *at = room.len();
    Ok(false)
}

/// Decodes as long as there is so much input and room for output that nothing has to be checked.
fn fast(t: &Tables, s: &mut Input, out: &mut [u8], at_: &mut usize) -> Stop {
    let data = s.data;
    let in_limit = data.len().min((s.end >> 3) as usize).saturating_sub(IN_MARGIN);
    let out_limit = out.len().saturating_sub(OUT_MARGIN);
    let mut at = *at_;
    let mut stop = Stop::Limit;

    while ((s.pos >> 3) as usize) < in_limit && at < out_limit {
        let b = s.peek();
        let e = t.litlen[b as usize & ((1 << LITLEN_BITS) - 1)];
        let mut literals = (e >> 6 & 3) as usize;
        if e & NO_OFFSET != 0 {
            if literals == 3 {
                stop = if e & LONG != 0 { Stop::Rare } else { Stop::End };
                s.pos += (e & 63) as u64;
                break;
            }
            put(out, at, ((e >> 16) as u16).to_le_bytes());
            at += literals;
            s.pos += (e & 63) as u64;
            continue;
        }
        let c = b >> (e & 63);
        let o = t.offset_info[c as u8 as usize];
        if e & LONG != 0 || o == 0 {
            stop = Stop::Rare;
            break;
        }
        let mut len = (e >> 24) as usize;
        if literals == 3 {
            len += 3;
            literals = 0;
        }
        let offset = (o >> 16 & 0xffff) as usize + (c >> (o >> 8 & 63) & o >> 48) as usize;
        if offset > at + literals {
            stop = Stop::Rare;
            break;
        }
        out[at] = (e >> 16) as u8;
        at += literals;
        copy_match(out, at, offset, len);
        at += len;
        s.pos += (e & 63) as u64 + (o & 63);
    }
    *at_ = at;
    stop
}

/// Copies a match, and may write up to 31 bytes too many.
#[inline(always)]
fn copy_match(out: &mut [u8], at: usize, offset: usize, len: usize) {
    if likely(offset >= 32) {
        for i in (0..len).step_by(32) {
            let part: [u8; 32] = *out[at - offset + i..].first_chunk().unwrap();
            put(out, at + i, part);
        }
    } else {
        for i in at..at + len {
            out[i] = out[i - offset];
        }
    }
}
