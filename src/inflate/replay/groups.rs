//! What the versions with SIMD instructions share.
//!
//! They find out for a group of records at once where its output goes and where the matches come from, so that no record has to
//! wait for the one before. Then every record does the same: it writes four bytes for the literals and copies a few bytes for the
//! match, needed or not. What this writes too much is overwritten by the next records. Groups with longer matches need something
//! else. To know that in time, the versions look at each group before they write the output of the one before.
use super::super::store::GROUP;
use super::*;

/// Behind the output of whole groups, there has to be room for this many bytes.
pub(super) const MARGIN: usize = 64;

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

/// Why the work on groups has stopped
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Stop {
    /// There aren't enough records.
    Done,
    /// There may not be enough room.
    Room,
    /// The next record is something else than literals or a match.
    Other,
}

/// Copies what is behind the first 64 bytes of a match that comes from at least 32 bytes in front of it. Up to 288 bytes can change.
/// If there isn't room for that, it does nothing and returns `None`.
#[inline(always)]
pub(super) fn copy_end(w: &mut Window, to: usize, from: usize) -> Option<()> {
    // Always the same number of steps, because the CPU couldn't guess it.
    const STEPS: usize = (MAX_MATCH - 64).div_ceil(32);
    // (One check here costs less than one for each step.)
    const LAST: usize = size_of::<Window>() - 64 - 32 * STEPS;
    if to > LAST || from > LAST {
        return None;
    }
    for i in 0..STEPS {
        *room::<32>(w, to + 64 + 32 * i)? = read(w, from + 64 + 32 * i)?;
    }
    Some(())
}

/// Copies a match of any length and offset that ends at `end`. Up to 64 bytes behind it can change, too.
#[inline(always)]
pub(super) fn copy_any(w: &mut Window, mut to: usize, mut from: usize, end: usize) -> Option<()> {
    // What is there of the match repeats itself, so each step can copy twice as much as the one before.
    while to - from < 32 {
        let offset = to - from;
        *room::<32>(w, to)? = read(w, from)?;
        to += offset;
    }
    while to < end {
        *room::<32>(w, to)? = read(w, from)?;
        (to, from) = (to + 32, from + 32);
    }
    Some(())
}

/// Writes the output of whole groups: of all records, or up to one that needs something else. The arguments are a part of the
/// output, a position that no record of a group may end behind, the records, and where their output starts, which becomes where it
/// ends. Returns how many records are done, and why it has stopped. There are at least [`MARGIN`] bytes behind that position.
pub(super) type Work<'a> = &'a dyn Fn(&mut Window, usize, Records, &mut usize) -> (usize, Stop);

/// Calls `work` for one part of the output after the other, and does what is left over one by one. The number of records in a group
/// divides [`GROUP`].
#[inline(never)]
pub(super) fn drive(t: &Large, records: Records, out: &mut Output, work: Work) -> (usize, End) {
    let n = records.entry.len();
    let last = out.data.len().saturating_sub(size_of::<Window>());
    let mut i = 0;
    while i < n {
        // The part of the output that has everything that matches can refer to, and as much room as there is (and one byte more,
        // because position 0 stands for something else)
        let base = out.at.saturating_sub(WINDOW_SIZE + 1).min(last);
        let mut few = GROUP.min(n - i);
        if let Some(w) = out.data[base..].first_chunk_mut() {
            let limit = (out.max - base).min(size_of::<Window>() - MARGIN - 1);
            let mut pos = out.at - base;
            let (done, stop) = if few == GROUP {
                work(w, limit, records.part(i, n), &mut pos)
            } else {
                // Records that do nothing fill up the group.
                let mut full = [NO_OFFSET, 0, offset_x(DUMMY_OFFSET as u32, 0, 0)].map(|v| [v; GROUP]);
                full[0][..few].copy_from_slice(&records.entry[i..]);
                full[1][..few].copy_from_slice(&records.rest[i..]);
                #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
                full[2][..few].copy_from_slice(&records.x[i..]);
                let full = Records {
                    entry: &full[0],
                    rest: &full[1],
                    #[cfg(not(all(target_arch = "x86_64", target_feature = "sse2")))]
                    x: &full[2],
                };
                let (done, stop) = work(w, limit, full, &mut pos);
                // It looks as if each of them had another literal, if the code for bits of 0 is one.
                pos -= done.saturating_sub(few) * (x_of(t, full, GROUP - 1) >> 24 & 1) as usize;
                (done.min(few), stop)
            };
            i += done;
            out.at = base + pos;
            match stop {
                Stop::Done => continue,
                // There is more output behind this window, if it isn't at the end.
                Stop::Room if base < last && done != 0 => continue,
                Stop::Room => few = GROUP.min(n - i),
                Stop::Other => few = 1,
            }
        }
        for _ in 0..few {
            match one(t, records, i, &mut out.data[..out.max], &mut out.at) {
                End::Done => i += 1,
                end => return (i, end),
            }
        }
    }
    (n, End::Done)
}
