//! What the versions with SIMD instructions share.
//!
//! They find out for a group of records at once where its output goes and where the matches come from, so that no record has to
//! wait for the one before. Then every record does the same: it writes four bytes for the literals and copies a few bytes for the
//! match, needed or not. What this writes too much is overwritten by the next records. Groups with longer matches need something
//! else. To know that in time, the versions look at each group before they write the output of the one before.
use super::super::single::REPEAT;
use super::*;
use core::hint::black_box;

/// How many bytes behind the first 64 of a match get copied if it is longer than that: always the same number, because the CPU
/// couldn't guess it
const REST: usize = (MAX_MATCH - 64).next_multiple_of(32);
/// Behind the output of whole groups, there has to be room for this many bytes: for the last ones of those, which start before the
/// output ends.
const MARGIN: usize = REST;

/// The part of the output that is worked on. Positions in it are 16-bit numbers, and what they can't leave needs no checks.
pub(in super::super) type Window = [u8; (1 << 16) + MARGIN];

/// N bytes from there on, or `None` if they aren't there
#[inline(always)]
pub(super) fn read<const N: usize>(w: &Window, from: usize) -> Option<[u8; N]> {
    w.get(from..)?.first_chunk().copied()
}
/// Room for N bytes there, or `None` if it isn't there
#[inline(always)]
pub(super) fn room<const N: usize>(w: &mut Window, to: usize) -> Option<&mut [u8; N]> {
    w.get_mut(to..)?.first_chunk_mut()
}

/// Copies N bytes in steps of STEP, which come from at least that many bytes in front of where they go. If the ends of both aren't
/// in the window, it does nothing and returns `None`.
#[inline(always)]
fn copy<const STEP: usize, const N: usize>(w: &mut Window, to: usize, from: usize) -> Option<()> {
    let part = w.get_mut(from..to + N)?;
    let distance = part.len().checked_sub(N)?;
    for i in (0..N).step_by(STEP) {
        let bytes: [u8; STEP] = *part.get(i..)?.first_chunk()?;
        *part.get_mut(distance + i..)?.first_chunk_mut()? = bytes;
    }
    Some(())
}

/// Copies what is behind the first 64 bytes of a match that comes from at least 32 bytes in front of it. Up to 288 bytes can change.
#[inline(always)]
pub(super) fn copy_rest(w: &mut Window, to: usize, from: usize) -> Option<()> {
    copy::<32, REST>(w, to + 64, from.wrapping_add(64))
}

/// The output of a record
pub(super) struct Piece {
    /// Its literals, and where they go
    pub(super) text: u32,
    pub(super) start: usize,
    /// Where its match goes, how long it is, and how far back, or 0 if there is none, or if that is in front of all output
    pub(super) to: usize,
    pub(super) len: usize,
    pub(super) offset: usize,
}

/// Writes the output of the first `count` records of a group, one after the other, however near and long their matches are. If the
/// group is `short`, none has more than 16 bytes. `shuffle` takes 16 bytes by their numbers, and `rest` is [`copy_rest`].
#[inline(always)]
pub(super) fn one_by_one(
    w: &mut Window,
    count: usize,
    short: bool,
    piece: impl Fn(usize) -> Piece,
    shuffle: impl Fn([u8; 16], &[u8; 16]) -> [u8; 16],
    rest: impl Fn(&mut Window, usize, usize) -> Option<()>,
) -> Option<usize> {
    for k in 0..count {
        no_unrolling();
        let Piece { text, start, to, len, offset } = piece(k);
        *room(w, start)? = text.to_le_bytes();
        // Without a match, the bytes come from a place that nobody has to wait for.
        let from = if offset == 0 { 0 } else { to.wrapping_sub(offset) };
        // The first 16 bytes: what is there of the match, again and again
        let by = &REPEAT[offset.min(16)];
        let bytes: [u8; 16] = shuffle(read(w, from)?, by);
        *room(w, to)? = bytes;
        // (Without this, the compiler would make a loop for each case.)
        if black_box(short) {
            continue;
        }
        // Up to byte 64, they come from a multiple of the offset that is at least 16,
        let from = from.wrapping_sub(15 - by[15] as usize);
        copy::<16, 48>(w, to + 16, from.wrapping_add(16))?;
        // and then from one that is at least 32.
        if len > 64 {
            rest(w, to, if offset < 32 { from.wrapping_mul(2).wrapping_sub(to) } else { from })?;
        }
    }
    Some(count)
}

/// Calls `work` for one part of the output after the other. It writes the output of whole groups of G records: of all, or up
/// to a record that needs something else. Its arguments are the part, a position that no group may end behind, the records, and where
/// their output starts, which becomes where it ends. It returns how many records are done. There are at least [`MARGIN`] bytes
/// behind that position. (`few` is only some memory.)
#[inline(always)]
pub(super) fn drive<const G: usize>(
    records: Records,
    out: &mut Output,
    few: &mut [[u32; G]; PARTS],
    mut work: impl FnMut(&mut Window, usize, &Records, &mut usize) -> usize,
) -> (usize, End) {
    let n = records.len();
    let last = out.data.len().saturating_sub(size_of::<Window>());
    let mut i = 0;
    let mut done = G; // by the last call
    let end = loop {
        match records.0[0].get(i) {
            None => break End::Done,
            Some(e) if e & UNKNOWN == END_OF_BLOCK => break End::Block,
            Some(_) if done == 0 => break End::Other,
            _ => {}
        }
        // The part of the output that has everything that matches can refer to, and as much room as there is
        let base = out.at.saturating_sub(WINDOW_SIZE).min(last);
        let Some(w) = out.data[base..].first_chunk_mut() else { break End::Other };
        let limit = (out.max - base).min(size_of::<Window>() - MARGIN - 1);
        let mut pos = out.at - base;
        let mut part = records.skip(i);
        if n - i < G {
            // With others that have no output behind them, the last few records are a whole group.
            for (k, to) in few.as_flattened_mut().iter_mut().enumerate() {
                no_unrolling();
                *to = part.0[k / G].get(k % G).copied().unwrap_or(0);
            }
            part = Records(few.each_ref().map(|part| &part[..]));
        }
        done = work(w, limit, &part, &mut pos).min(n - i);
        i += done;
        out.at = base + pos;
    };
    (i, end)
}
