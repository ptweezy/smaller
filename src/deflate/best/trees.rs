//! Finds the nearest match of every length for each position.
//!
//! There is a binary tree for each hash value of 3 bytes. In a tree, everything on the left of a position comes before it in
//! the order of the bytes that begin there, and everything on the right comes after it. What is further down is always
//! older. A new position becomes the root, so the way down to where it belongs has to be split into its two sides. This way
//! passes the last position with the same first n bytes, for each n, because that one is above all others with these bytes.
use super::*;
use crate::deflate::batches::equal;

const HASH_BITS: u32 = 16;
/// No way down gets longer than this. It only matters for unusual data.
const DEPTH: usize = 300;
zeroable! {
    pub(super) struct Trees {
        /// The last position with each hash value. 0 is too far away from all others.
        pub(super) roots: [u32; 1 << HASH_BITS],
        /// What is on the left and on the right of each position in the window. There is room for twice as many, because the farthest one
        /// would have the same place as the new one.
        links: [u32; 4 * WINDOW_SIZE],
        /// The next one
        pub(super) position: u32,
        /// The longest match for each symbol of offsets, from 1 on. A match that is farther away than others of the same length can be worth
        /// it, because its offset may have a shorter codeword.
        matches: [u32; 32],
    }
}

/// A match: its length, the symbol of its offset, and the offset minus 1
pub(super) const fn encode(len: usize, offset: usize) -> u32 {
    (len << 20 | offset_symbol(offset as u32 - 1) << 15 | (offset - 1)) as u32
}

impl Best {
    /// Finds the matches of all positions from one on, up to the end or until there are enough. Returns where that is.
    pub(super) fn search(&mut self, input: &[u8], from: usize) -> usize {
        let Best { trees, way, .. } = self;
        // No offset has this symbol, so that the first match gets the next place.
        trees.matches[0] = !0;
        // At the end of a segment, the last two positions have too few bytes for a match, so they aren't in the trees yet.
        let mut at = from.saturating_sub(2);
        let (mut count, mut position) = (0, trees.position.wrapping_sub((from - at) as u32));
        // If the region is as large as it can be, this is the place of its last position, and then the first one has no options.
        way.ends[REGION - 1] = 0;
        loop {
            let rest = input.get(at..).unwrap_or_default();
            if rest.is_empty() || at == from + REGION || count + MAX_MATCH > way::OPTIONS {
                trees.position = position;
                return at;
            }
            let most = rest.len().min(MAX_MATCH);
            if let Some(&[a, b, c]) = rest.first_chunk() {
                let hash = u32::from_le_bytes([0, a, b, c]).wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS);
                let mut next = core::mem::replace(&mut trees.roots[hash as usize % (1 << HASH_BITS)], position);
                // Where the next one on the left and on the right belongs
                let link = |position: u32, side: u32| (position << 1 | side) as usize % (4 * WINDOW_SIZE);
                let mut open = [link(position, 0), link(position, 1)];
                let (mut n, mut longest, mut last, mut links) = (0, MIN_MATCH, 0, [0; 2]);
                for _ in 0..DEPTH {
                    // Offsets grow on the way down, until one is too large. That always ends it, also where positions have wrapped around
                    // and 0 is a real one.
                    let offset = position.wrapping_sub(next) as usize;
                    if offset.wrapping_sub(last + 1) >= at.min(WINDOW_SIZE) - last {
                        break;
                    }
                    last = offset;
                    // This doesn't rely on the order of the tree: a match is always one, whatever is in the tables.
                    let len = equal(input, at + most, at, offset);
                    if len >= longest {
                        longest = len;
                        // Matches come in the order of their offsets. The longest one of those with the same symbol is enough.
                        let match_ = encode(len, offset);
                        n += ((trees.matches[n % 32] ^ match_) >> 15 & 31 != 0) as usize;
                        trees.matches[n % 32] = match_;
                    }
                    let below = [link(next, 0), link(next, 1)].map(|link| trees.links[link]);
                    if len == most {
                        // Nothing can tell the two apart, so the new one takes the other one's place.
                        links = below;
                        break;
                    }
                    let side = (input.get(at + len - offset) > input.get(at + len)) as usize;
                    trees.links[open[side]] = next;
                    open[side] = link(next, side as u32 ^ 1);
                    next = below[side ^ 1];
                }
                for (link, to) in open.into_iter().zip(links) {
                    no_unrolling();
                    trees.links[link] = to;
                }
                // Long matches don't get options for their shortest lengths. All lengths are minus 3 here.
                let mut low = (longest - MIN_MATCH).pow(2) >> 8;
                for i in 1..n + 1 {
                    no_unrolling();
                    // For each symbol of lengths, from the longest on, a power of two of the longest lengths that have it. What the matches
                    // before have already isn't needed again, but this one has another offset, so it gets one option at least.
                    let match_ = trees.matches[i % 32];
                    let mut len = (match_ >> 20) as usize - MIN_MATCH;
                    let next = len + 1;
                    loop {
                        no_unrolling();
                        let extra = slot(len).1;
                        let first = len >> extra << extra;
                        let level = (len + 1 - first).max(1).ilog2();
                        way.options[count % way::OPTIONS] =
                            ((len + 1 - (1 << level)) << 23) as u32 | level << 20 | match_ % (1 << 20);
                        count += 1;
                        if first <= low {
                            break;
                        }
                        len = first - 1;
                    }
                    low = next;
                }
            }
            way.ends[at.wrapping_sub(from) % REGION] = count as u32;
            at += 1;
            position = position.wrapping_add(1);
        }
    }
}
