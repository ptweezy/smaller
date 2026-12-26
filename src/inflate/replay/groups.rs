//! What the versions with SIMD instructions share.
//!
//! They find out for a group of records at once where its output goes and where the matches come from, so that no record has to
//! wait for the one before. Then every record does the same: it writes four bytes for the literals and copies a few bytes for the
//! match, needed or not. What this writes too much is overwritten by the next records. Groups with longer matches need something
//! else. To know that in time, the versions look at each group before they write the output of the one before.
use super::super::copy::{repeat, up_to_16};
use super::super::single::MATCH_ROOM;
use super::*;
use core::hint::black_box;

/// Behind the output of whole groups, there has to be room for this many bytes: for the last ones of those that
/// [`copy_rest`] writes. They start before the output ends.
const MARGIN: usize = MATCH_ROOM - 64;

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

/// What the records of a group do (see [`one_by_one`] for their order)
#[repr(C, align(64))]
pub(super) struct List<const G: usize> {
    /// Where the literals go, where the match goes, and where it comes from. Without a match, that is some place that can be read.
    pub(super) start: [u16; G],
    pub(super) to: [u16; G],
    pub(super) from: [u16; G],
    pub(super) text: [u32; G],
    /// How long the match is, and how far back, or 0 if there is no match, or if that is in front of all output
    pub(super) len: [u16; G],
    pub(super) offset: [u16; G],
}
impl<const G: usize> List<G> {
    pub(super) const NEW: List<G> =
        List { start: [0; G], to: [0; G], from: [0; G], text: [0; G], len: [0; G], offset: [0; G] };
}

features! {
    /// Copies what a match can have behind its first 64 bytes, if it comes from at least 32 bytes back.
    #[cfg_attr(target_arch = "x86_64", inline(never))]
    #[cfg_attr(not(target_arch = "x86_64"), inline)]
    pub(super) fn copy_rest(w: &mut Window, to: usize, from: usize) -> Option<()> {
        let offset = to.wrapping_sub(from) as u16 as usize; // So the compiler knows that nothing overflows.
        let part = w.get_mut(from.wrapping_add(64)..)?.get_mut(..offset + 7 * 32)?;
        for i in 0..7 {
            let bytes: [u8; 32] = *part[32 * i..].first_chunk().unwrap();
            *part[offset + 32 * i..].first_chunk_mut().unwrap() = bytes;
        }
        Some(())
    }

    /// Writes the output of the first `count` records of a group, one after the other, however near and long their matches are. Record k
    /// is number `place(k)` in the list. If the group is `short`, no match has more than 16 bytes.
    #[inline]
    pub(super) fn one_by_one<const G: usize>(
        w: &mut Window,
        l: &List<G>,
        place: impl Fn(usize) -> usize,
        count: usize,
        short: bool,
    ) -> Option<usize> {
        for k in 0..count {
            no_unrolling();
            let i = place(k) % G;
            let [start, to, from, len, offset] = [&l.start, &l.to, &l.from, &l.len, &l.offset].map(|v| v[i] as usize);
            // Without literals, these go where nobody has to wait for them.
            *room(w, if to == start { start + 16 } else { start })? = l.text[i].to_le_bytes();
            let bytes: [u8; 16] = repeat(read(w, from)?, offset);
            *room(w, to)? = bytes;
            // (Without this, the compiler would make a loop for each case.)
            if black_box(short) {
                continue;
            }
            // The CPU can't guess all lengths, so everything gets 64 bytes. They come from a multiple of the offset that is at least 16.
            let from = from.wrapping_sub(up_to_16(offset));
            for i in [16, 32, 48] {
                // (These numbers always fit in 16 bits, and then there are no checks.)
                let bytes: [u8; 16] = read(w, from.wrapping_add(16) as u16 as usize + i - 16)?;
                *room(w, to + i)? = bytes;
            }
            if len > 64 {
                copy_rest(w, to, if offset < 32 { from.wrapping_mul(2).wrapping_sub(to) } else { from })?;
            }
        }
        Some(count)
    }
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
