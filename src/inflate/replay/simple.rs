//! The simplest replay, which the others are compared to
use super::plain::x_of;
use super::*;

/// Writes the output of the records. Returns how many of them are done, and why it has stopped.
pub(super) fn replay(t: &Large, records: Records, out: &mut Output) -> (usize, End) {
    for i in 0..records.len() {
        let end = one(t, records, i, &mut out.data[..out.max], &mut out.at);
        if end != End::Done {
            return (i, end);
        }
    }
    (records.len(), End::Done)
}

/// What a record stands for: its literals, how many these are, and the match's length (or 0) and offset; or why it is the last one
pub(super) fn fields(t: &Large, records: Records, i: usize) -> Result<([u8; 4], usize, usize, usize), End> {
    let [e, rest] = [0, 1].map(|part| records.0[part][i]);
    let mut literals = (e >> 6 & 3) as usize;
    let mut len = if e & NO_OFFSET != 0 { 0 } else { (e >> 24) as usize };
    if literals == 3 {
        if e & NO_OFFSET != 0 {
            return Err(if e & LONG != 0 { End::Other } else { End::Block });
        }
        (literals, len) = (0, len + MIN_MATCH);
    }
    let mut text = (e >> 16).to_le_bytes();
    let mut offset = 1;
    if MORE_LITERALS && e & NO_OFFSET != 0 {
        let x = x_of(t, records, i);
        if x >> 24 & 1 != 0 {
            text[literals] = (x >> 16) as u8;
            literals += 1;
        }
    }
    if len != 0 {
        if e & LONG != 0 {
            literals = (rest >> 8 & 1) as usize;
            len -= literals;
            offset = (rest >> 16) as usize + 1;
        } else {
            offset = record_offset(t, records, i);
        }
    }
    Ok((text, literals, len, offset))
}

/// Writes the output of record i.
fn one(t: &Large, records: Records, i: usize, out: &mut [u8], at: &mut usize) -> End {
    let (text, literals, len, offset) = match fields(t, records, i) {
        Ok(fields) => fields,
        Err(end) => return end,
    };
    if offset > *at + literals && len != 0 {
        return End::Other;
    }
    let Some(room) = out.get_mut(..*at + literals + len) else { return End::Other };
    room[*at..*at + literals].copy_from_slice(&text[..literals]);
    for k in *at + literals..room.len() {
        room[k] = room[k - offset];
    }
    *at = room.len();
    End::Done
}

/// The offset that a record stands for, unless it has `LONG`
fn record_offset(t: &Large, records: Records, i: usize) -> usize {
    let x = x_of(t, records, i);
    let (total, extra) = (x & 0xff, x >> 8 & 0xff);
    let (total, extra) = if HAS_X { (total, extra - 224) } else { (32 - total, 32 - extra) };
    (x >> 16) as usize + (records.0[1][i] as u64 >> (total - extra) & ((1 << extra) - 1)) as usize
}
