//! What the fast match finders have around their passes. They get the input in batches of about 16 KB, with a window around
//! each, and the encoder gets the matches of each batch.
use super::NoSpace;
use super::block::{BLOCK_MAX, HISTORY, Matches, PADDING, Segment, Stream};
use super::table::Constants;
use crate::common::*;
#[cfg(test)]
use crate::mem::{Junk, spoil};

/// The part of the input that the passes see. Places in it have 16 bits, so accesses don't need a check.
pub(super) type Window = [u8; (1 << 16) + 192];
/// So many bytes of a window are in use at most: nothing that gets added to a place may make it too large for 16 bits.
pub(super) const REACH: usize = (1 << 16) - (2 << 10);
/// Then there are only zeros, if the input doesn't go on. Since they are the ones that a segment can have behind it, its last
/// window needs no copy.
const _: () = assert!(size_of::<Window>() - REACH == PADDING);
/// No batch starts earlier in the stream. So the passes can always compare this many bytes in front of a place.
pub(super) const FRONT: usize = HISTORY - WINDOW_SIZE;

/// Room for the matches of a batch. The lists are a bit longer, because 8 matches are written at once.
pub(super) const MATCHES: usize = 8 << 10;

/// Where a batch starts, and what is around it. All places are in the window.
pub(super) struct Batch<'a> {
    /// It has [`HISTORY`] bytes in front of the batch, or else all that there are.
    pub(super) window: &'a Window,
    /// The position of the window in the stream
    pub(super) base: usize,
    pub(super) from: usize,
    /// The end of the segment, or of the window. Matches end here at the latest.
    pub(super) limit: usize,
    /// Whether it is from a table of numbers, see [`is_table`]
    #[allow(dead_code)] // The finders without SIMD don't need it.
    pub(super) table: bool,
    /// The bits of a hash that count. The table has 2^14 entries, but a short message only gets one or two of them for each byte:
    /// that's enough for it, the others needn't get into the cache, and new memory for them would have to be cleared first.
    #[allow(dead_code)]
    pub(super) hash: u32,
    #[allow(dead_code)]
    pub(super) constants: &'a Constants,
}

zeroable! {
    /// The matches of a batch, with places in the window. The first entry stands for what is in front of the batch: it ends at 0
    /// and has the offset of the last match, so that there always is one.
    pub(super) struct Found {
        /// How many there are, and so the number of the last one
        pub(super) count: usize,
        pub(super) start: [u32; MATCHES + 16],
        pub(super) end: [u32; MATCHES + 16],
        pub(super) offset: [u32; MATCHES + 16],
    }
}
zeroable! {
    /// Memory for [`compress`]
    pub(super) struct Space {
        found: Found,
        /// A copy of the end of the input, and how long the last one was. Behind that, there are only zeros.
        copy: Window,
        used: usize,
        /// For [`is_table`]
        places: [u8; 256],
    }
}

#[cfg(test)]
impl Space {
    /// Puts junk into all that an earlier stream may have changed.
    pub(super) fn spoil(&mut self, junk: &mut Junk) {
        let Space { found, copy, used, places } = self;
        assert!(found.end[0] == 0 && copy.iter().skip(*used).all(|&byte| byte == 0));
        spoil(found, junk);
        spoil(copy, junk);
        spoil(used, junk);
        spoil(places, junk);
        found.end[0] = 0;
        *used %= copy.len() + 1;
        copy[*used..].fill(0);
    }
}

/// Compresses a segment in batches.
///
/// `passes` goes through one batch of up to 16 KB, and returns where it ends. It puts its matches into the list, in their
/// order. None may start in front of the batch. If the last one goes on behind it, then the next batch starts there.
///
/// If it looks up `all` positions anyway, tables of numbers take less time than for the others, so it looks for them with more care.
#[inline(never)]
pub(super) fn compress(
    all: bool,
    stream: &mut Stream,
    space: &mut Space,
    passes: &mut dyn FnMut(&Batch, &mut Found, &mut Stream) -> usize,
) -> Result<(), NoSpace> {
    let Segment { input, from, .. } = stream.segment;
    let Space { found, copy, used, places } = space;
    let mut copied = input.len() + 1; // where the part of the input in `copy` starts
    let mut at = from.max(FRONT).min(input.len());
    if from == 0 {
        found.offset[0] = 1;
    }
    // This looks like text. For small ones, looking for a table would take 2 to 3% of the time.
    if let Some(1..128) = input.get(at + 7) {
        stream.table = 0;
    }
    loop {
        let Segment { input, padded, base: before, .. } = stream.segment;
        let (mut start, last) = (at, found.offset[0]);
        found.count = 0;
        if input.len() - at < 8 {
            at = input.len(); // The passes would look up more behind the end than in front of it.
        } else {
            // The last match may have been cut at the end of a window or segment. The passes might not find it again, because
            // they don't know what is inside of long ones. In a new stream, the encoder also gets the bytes in front of `FRONT`.
            let more = equal(input, at + (BLOCK_MAX - FRONT), at, last as usize);
            if more >= MIN_MATCH {
                found.count = 1;
                (found.start[1], found.end[1], found.offset[1]) = (0, more as u32, last);
            } else {
                start = at.saturating_sub(HISTORY).min(input.len().saturating_sub(REACH));
                let window = match padded[start..].first_chunk() {
                    Some(window) => window,
                    None => {
                        // One copy is enough for the last few batches.
                        if copied != start {
                            copied = start;
                            let rest = &padded[start..];
                            copy[..rest.len()].copy_from_slice(rest);
                            // The passes may look at all of it, but that must not make a difference.
                            if let Some(old) = copy.get_mut(rest.len()..*used) {
                                old.fill(0);
                            }
                            *used = rest.len();
                        }
                        &*copy
                    }
                };
                let (from, limit) = (at - start, REACH.min(input.len() - start));
                let table = stream.table != 0 && is_table(window, from, places, all as usize * stream.table as usize);
                stream.table = table as u8;
                let constants = stream.constants;
                let whole = stream.segment.from == 0 && stream.segment.last;
                let hash = !0 >> if whole { (limit as u32).leading_zeros().saturating_sub(18) } else { 0 };
                let batch = Batch { window, base: before + start, from, limit, table, hash, constants };
                at = start + passes(&batch, found, stream);
            }
        }
        let Found { count, start: starts, end: ends, offset: offsets } = &mut *found;
        let last = *count % MATCHES;
        offsets[0] = offsets[last];
        at = at.max(start + ends[last] as usize);
        let matches = Matches { base: start, count: last, start: &starts[1..], end: &ends[1..], offset: &offsets[1..] };
        prof!(encode, stream.add(at, &matches))?;
        if at == stream.segment.input.len() || stream.long {
            return Ok(());
        }
    }
}

/// Whether this is from a table of numbers. The fast match finders look for strings of 4 bytes. In tables, few of them come again, but
/// many of 3 bytes do, with another byte behind them, and mostly some records of the same size away. So this counts how many are as far
/// away as the last one that did, or a multiple of 8 bytes, and takes off those that aren't. With 1 for `care`, a multiple of 4 is
/// enough, and with 2, which is for data that hardly gets smaller, such as samples of 16 bits, one of 2. Then it also looks at more.
///
/// It doesn't matter what is in the list of `places` before: each string gets there before it can come again.
#[inline(never)]
fn is_table(window: &Window, from: usize, places: &mut [u8; 256], care: usize) -> bool {
    let (mut count, mut distance) = (0, 0);
    for i in 0..128 + 64 * care {
        no_unrolling();
        let load = |i: usize| load32(window, (from + i) as u16 as usize);
        let string = load(i);
        let hash = (string << 8).wrapping_mul(0x9e37_79b1) >> 24;
        let old = core::mem::replace(&mut places[hash as usize], i as u8) as usize;
        let differs = string ^ load(old);
        if differs != 0 && differs << 8 == 0 && old < i {
            let before = core::mem::replace(&mut distance, i - old);
            count += if distance == before || distance & 7 >> care == 0 { 1 } else { -(care as i32 | 1) };
        }
    }
    count > 5 >> care
}

/// What a match costs in a batch, in eighths of a literal, from a sample of its bytes. If the batch has fewer than `size`, that would
/// say too little.
#[cfg(any(
    all(target_arch = "x86_64", target_feature = "sse2"),
    all(target_arch = "aarch64", target_endian = "little", target_feature = "neon")
))]
#[inline(always)]
pub(super) fn cost(b: &Batch, size: usize) -> u8 {
    // That's always enough for 2 literals, so all matches that are worth it have 3 bytes or more.
    const LEAST: i32 = 29;
    // In tables of numbers, literals cost more, so a match costs this much less.
    const LESS: i32 = 8;
    // If there are only a few different bytes, literals have short codes, and a match costs as much as more of them: with `n`
    // different ones, this minus `n`.
    const FEW: i32 = 55;
    let to = b.limit.min(b.from + size);
    let mut seen = if to - b.from < size { !0u64 } else { 0 };
    let (mut i, mut runs) = (b.from, 0);
    loop {
        no_unrolling();
        let [byte, next] = [i, i + 1].map(|i| b.window[i as u16 as usize]);
        // Letters, digits and what is between them only have different numbers in the lowest 6 bits.
        seen |= 1 << (byte & 63);
        runs += (byte == next) as i32;
        i += size / 128 | 1; // This is odd, so that it sees all columns of a table.
        if i >= to {
            // Runs are worth a match however short the codes are. The finder with AVX2 does better without this.
            let mostly_runs = cfg!(target_arch = "aarch64") && runs > 64;
            let cost = if mostly_runs { LEAST } else { (FEW - seen.count_ones() as i32).max(LEAST) };
            return (cost - LESS * b.table as i32) as u8;
        }
    }
}

/// How many bytes from `at` on, but in front of the place `limit`, are the same as those that begin `offset` bytes earlier
#[inline(never)]
pub(super) fn equal(bytes: &[u8], limit: usize, at: usize, offset: usize) -> usize {
    let (limit, mut end) = (limit.min(bytes.len()), at);
    if let Some(last) = limit.checked_sub(16) {
        let load = |at: usize| u128::from_le_bytes(*bytes[at.min(last)..].first_chunk().unwrap());
        while end <= last {
            let differs = load(end) ^ load(end.wrapping_sub(offset));
            if differs != 0 {
                return end + differs.trailing_zeros() as usize / 8 - at;
            }
            end += 16;
        }
    }
    while end < limit && bytes[end] == bytes[end.wrapping_sub(offset)] {
        no_unrolling();
        end += 1;
    }
    end - at
}
