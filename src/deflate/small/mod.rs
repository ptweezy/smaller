//! Inputs of up to 16 KB, where whatever has to be done once per input costs as much as the data itself.
//!
//! Each becomes one block. [`find`] looks for matches and chooses among them.
mod find;

use super::NoSpace;
use super::block::{Segment, Stream};
use crate::common::*;
use crate::mem::{Constant, Once};
pub(super) use find::{Finder, LIMIT, MOST};

zeroable! {
    struct Constants {
        /// For each mask of 8 bits, the numbers of the bits that are set, and how many these are
        bits: [[u8; 8]; 256],
        bit_counts: [u8; 256],
    }
}
static CONSTANTS: Once<Constants> = Once::new();

impl Constant for Constants {
    fn make(&mut self) {
        for (i, (bits, count)) in self.bits.iter_mut().zip(&mut self.bit_counts).enumerate() {
            no_unrolling();
            for bit in 0..8 {
                no_unrolling();
                bits[*count as usize % 8] = bit;
                *count += (i >> bit & 1) as u8;
            }
        }
    }
}

/// Compresses a segment with at most [`MOST`] new bytes. What was in front of it in the stream has to have gone through the
/// same `finder` before, or the last [`LIMIT`] bytes of that.
#[inline(never)]
pub(crate) fn compress(finder: &mut Finder, few: usize, stream: &mut Stream) -> Result<(), NoSpace> {
    let Segment { input, from, last, known, .. } = stream.segment;
    finder.append(&input[from..], from == 0);
    let at = finder.len - (input.len() - from);
    finder.way.base = from - at;
    let mut own = None;
    let Some(constants) = CONSTANTS.get(&mut own) else {
        // There is no memory left.
        return if known { Ok(()) } else { stream.store(input.len(), last) };
    };
    finder.find(constants, at, from == 0 && last, known);
    (stream.quick, stream.few) = (true, few);
    stream.add(input.len(), &finder.way.matches())
}
