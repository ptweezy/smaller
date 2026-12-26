//! Ways in registers with 64 bits
use super::*;

/// A way from a position to the end of its part: what it costs in bits << 40 | 256 - the length of the match at its start << 32 | where
/// that comes from in the window, less 1 << 16 | how many bytes it has, or 1 for a literal. So the smaller number is the better way:
/// if two cost the same, that's the literal, and then the longest match. And one byte more in front is an addition.
pub(super) type Way = u64;
/// What a step of a way adds to it
pub(super) type Price = u64;
pub(super) const BIT: Price = 1 << 40;
/// The bits for the cost
const COST: Price = BIT.wrapping_neg();
/// No match. That's worse than any way, and nothing gets added to it.
pub(super) const NONE: Way = COST;
pub(super) const LITERAL: Price = 1;
/// With one byte more in front, a match also comes from one place less in the window.
pub(super) const FRONT: Price = 1 << 16;

/// What a match with so many bytes costs
pub(super) fn price(bits: u32, len: usize) -> Price {
    bits as Price * BIT + ((256 - len as Price) << 32) + len as Price
}

/// A way that begins at a place in the window, with a match from `back` places behind it, modulo 1 << 16
#[inline(always)]
pub(super) fn new(price: Price, at: usize, back: usize) -> Way {
    price + ((at.wrapping_add(back) as u16 as Way) << 16)
}

/// How many bytes the match has at the start of a way, or 1, and its offset
#[inline(always)]
pub(super) fn read(way: Way, at: usize) -> (usize, usize) {
    (way as u8 as usize, at.wrapping_sub((way as u32 >> 16) as usize + 1) % PLACES)
}

/// Where a part begins that should begin at a place in the window: maybe a bit earlier, so that there are [`LIST`] bytes behind it.
/// If only half of the positions get looked up, these have odd numbers, so this keeps it odd or even.
pub(super) fn first(from: usize) -> usize {
    from.min(size_of::<Window>() - LIST - 2 + from % 2)
}

impl Work {
    /// Finds the cheapest way from each position of the parts to their ends.
    #[inline(never)]
    pub(super) fn find(&self, half: bool, window: &Window, parts: &mut [Part; 2]) {
        let texts = [0, 1].map(|n| parts[n].text(window));
        let counts = [0, 1].map(|n| (parts[n].to - parts[n].from).min(LIST));
        let (mut first, mut second) = (Lane { cost: 0, last: NONE }, Lane { cost: 0, last: NONE });
        // The longer part begins, while the other lane goes through memory that nobody uses.
        let [shorter, mut i] = [counts[0].min(counts[1]), counts[0].max(counts[1])];
        while i != 0 {
            no_unrolling();
            if counts[0] == i {
                first = parts[0].lane();
            }
            if counts[1] == i {
                second = parts[1].lane();
            }
            let stop = if i > shorter { shorter } else { 0 };
            for i in (stop..i).rev() {
                no_unrolling();
                let own = !half || i % 2 == 1;
                first.go_on(self, window, texts[0], &mut parts[0].ways, i, own);
                second.go_on(self, window, texts[1], &mut parts[1].ways, i, own);
            }
            i = stop;
        }
    }
}

impl Part {
    /// The bytes at its positions
    fn text<'a>(&self, window: &'a Window) -> &'a [u8; LIST] {
        window[self.from.min(size_of::<Window>() - LIST)..].first_chunk().unwrap()
    }
}

impl Lane {
    /// Goes to the position in front, which has the number `i` in its part. `own` says whether it was looked up.
    #[inline(always)]
    fn go_on(
        &mut self,
        work: &Work,
        window: &Window,
        text: &[u8; LIST],
        ways: &mut [Way; LIST + 256],
        i: usize,
        own: bool,
    ) {
        let i = i % LIST;
        let byte = text[i];
        // The last match, with one byte more
        let there = window[(self.last as u32 >> 16) as usize];
        self.last = pick(there == byte, self.last.wrapping_add(work.longer[self.last as u8 as usize]), NONE);
        let better = |a: Way, b: Way| pick(a < b, a, b);
        if own {
            let own = ways[i];
            // The match behind this one can often begin where this one has its last byte.
            let shorter = own.wrapping_add(work.shorter[own as u8 as usize]);
            let all = |way: Way| way.wrapping_add(ways[i + way as u8 as usize] & COST);
            self.last = better(better(self.last, all(own)), all(shorter));
        }
        let way = better(self.last, self.cost.wrapping_add(work.literal[byte as usize]));
        self.cost = way & COST;
        ways[i] = way;
    }
}
