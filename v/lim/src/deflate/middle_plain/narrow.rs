//! Ways in registers with 32 bits
use super::*;

zeroable! {
    /// A way from a position to the end of its part
    #[derive(Clone, Copy)]
    pub(super) struct Way {
        /// What it costs in bits << 8 | 256 - the length of the match at its start, or 0 for a literal. So the smaller number is the
        /// better way: if two cost the same, that's the literal, and then the longest match.
        cost: Price,
        /// Where the match comes from: minus the offset, modulo 1 << 16
        back: u32,
    }
}
/// What a step of a way adds to its cost
pub(super) type Price = u32;
pub(super) const BIT: Price = 1 << 8;
/// The bits for the cost
const COST: Price = BIT.wrapping_neg();
/// No match. That's worse than any way, and nothing gets added to it.
pub(super) const NONE: Way = Way { cost: COST, back: 0 };
pub(super) const LITERAL: Price = 0;
/// With one byte more in front, a match has the same offset.
pub(super) const FRONT: Price = 0;

/// What a match with so many bytes costs
pub(super) fn price(bits: u32, len: usize) -> Price {
    bits * BIT | (len as u8).wrapping_neg() as Price
}

/// A way that begins with a match from `back` places behind it, modulo 1 << 16
#[inline(always)]
pub(super) fn new(cost: Price, _: usize, back: usize) -> Way {
    Way { cost, back: back as u16 as u32 }
}

/// How many bytes the match has at the start of a way, or 1, and its offset
#[inline(always)]
pub(super) fn read(way: Way, _: usize) -> (usize, usize) {
    ((way.cost as u8).wrapping_neg().max(1) as usize, way.back.wrapping_neg() as usize % PLACES)
}

/// Where a part begins that should begin at a place in the window
pub(super) fn first(from: usize) -> usize {
    from
}

impl Work {
    /// Finds the cheapest way from each position of the parts to their ends. There are too few registers for two at once.
    #[inline(never)]
    pub(super) fn find(&self, half: bool, window: &Window, parts: &mut [Part; 2]) {
        for part in parts {
            no_unrolling();
            let mut lane = part.lane();
            for i in (0..(part.to - part.from).min(LIST)).rev() {
                lane.go_on(self, window, part, i, !half || i % 2 == 1);
            }
        }
    }
}

impl Lane {
    /// Goes to the position in front, which has the number `i` in its part. `own` says whether it was looked up.
    #[inline(always)]
    fn go_on(&mut self, work: &Work, window: &Window, part: &mut Part, i: usize, own: bool) {
        let ways: &mut [Way; 257] = part.ways[i % LIST..].first_chunk_mut().unwrap();
        let Way { mut cost, mut back } = self.last;
        let byte = window[(part.from + i) % PLACES];
        // The last match, with one byte more
        let there = window[(part.from + i + back as usize) % PLACES];
        cost = pick(there == byte, cost.wrapping_add(work.longer[cost as u8 as usize]), COST);
        if own {
            let all = |cost: Price| cost.wrapping_add(ways[256 - cost as u8 as usize].cost & COST);
            let own = ways[0].cost;
            // The match behind this one can often begin where this one has its last byte.
            let (own, shorter) = (all(own), all(own.wrapping_add(work.shorter[own as u8 as usize])));
            let own = pick(shorter < own, shorter, own);
            let better = own < cost;
            (cost, back) = (pick(better, own, cost), pick(better, ways[0].back, back));
        }
        self.last = Way { cost, back };
        let literal = self.cost.wrapping_add(work.literal[byte as usize]);
        let way = pick(literal < cost, literal, cost);
        self.cost = way & COST;
        ways[0] = Way { cost: way, back };
    }
}
