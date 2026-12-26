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
const DEPTH: usize = 1000;

zeroable! {
    pub(super) struct Trees {
        /// The last position with each hash value. 0 is too far away from all others.
        pub(super) roots: [u32; 1 << HASH_BITS],
        /// What is on the left and on the right of each position in the window
        links: [u32; 2 * WINDOW_SIZE],
        /// The next one
        pub(super) position: u32,
    }
}

/// A match: its length, the symbol of its offset, and the offset minus 1
pub(crate) const fn encode(len: usize, offset: usize) -> u32 {
    (len << 20 | offset_symbol(offset as u32 - 1) << 15 | (offset - 1)) as u32
}

/// How many bytes are the same as those that begin `offset` bytes earlier, up to `most`
#[inline(never)]
pub(crate) fn same(input: &[u8], at: usize, offset: usize, most: usize) -> usize {
    if most >= 8 {
        return equal(input, at + most, at, offset);
    }
    // That needs 8 bytes.
    let [new, old] = [at, at - offset].map(|at| input.get(at..).unwrap_or_default());
    new.iter().zip(old).take(most).take_while(|(a, b)| a == b).count()
}

impl Best {
    /// Finds the matches of all positions from one on, up to the end or until there are enough. Returns where that is.
    pub(super) fn search(&mut self, input: &[u8], from: usize, most: usize) -> usize {
        let Best { trees, way, .. } = self;
        let (mut at, mut count, mut position) = (from, 0, trees.position);
        loop {
            way.first[(at - from) % way::SIZE] = count as u32;
            let rest = input.get(at..).unwrap_or_default();
            if rest.is_empty() || at - from == most || count + MAX_MATCH > way::FOUND {
                trees.position = position;
                return at;
            }
            let most = rest.len().min(MAX_MATCH);
            if let Some(&[a, b, c]) = rest.first_chunk() {
                let hash = u32::from_le_bytes([0, a, b, c]).wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS);
                let mut next = core::mem::replace(&mut trees.roots[hash as usize % (1 << HASH_BITS)], position);
                // Where the next one on the left and on the right belongs
                let link = |position: u32, side: u32| (position << 1 | side) as usize % (2 * WINDOW_SIZE);
                let mut open = [link(position, 0), link(position, 1)];
                let (mut longest, mut links) = (MIN_MATCH - 1, [0; 2]);
                for _ in 0..DEPTH {
                    let offset = position.wrapping_sub(next) as usize;
                    // The largest offset is one less than it could be.
                    if offset.wrapping_sub(1) >= at.min(WINDOW_SIZE - 1) {
                        break;
                    }
                    // This doesn't rely on the order of the tree: a match is always one, whatever is in the tables.
                    let len = same(input, at, offset, most);
                    if len > longest {
                        longest = len;
                        way.found[count % way::FOUND] = encode(len, offset);
                        count += 1;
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
                    trees.links[link] = to;
                }
            }
            at += 1;
            position = position.wrapping_add(1);
        }
    }
}
