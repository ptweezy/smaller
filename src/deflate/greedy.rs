//! A simple match finder that takes the first match it finds, in a hash table with one position per entry.
//! It only stands in for the real one of the fast levels.
use super::NoSpace;
use super::block::{Matches, Scratch, Stream};
use crate::common::*;
use crate::mem::zeroed;
use alloc::boxed::Box;

const BLOCK: usize = 65535;
const HASH_BITS: u32 = 14;
/// Matches have at least 4 bytes.
const LIST: usize = BLOCK / 4 + 1 + Matches::SLACK;

zeroable! {
    pub(crate) struct Greedy {
        /// The last position of each hash value, modulo 2^32
        table: [u32; 1 << HASH_BITS],
        start: [u32; LIST],
        end: [u32; LIST],
        offset: [u32; LIST],
        scratch: Scratch,
    }
}

impl Greedy {
    pub(crate) fn new() -> Option<Box<Greedy>> {
        zeroed()
    }

    pub(crate) fn compress(&mut self, input: &[u8], output: &mut [u8]) -> Result<usize, NoSpace> {
        let mut stream = Stream::new(input, output, &mut self.scratch);
        self.table.fill(0);
        let (mut at, mut from) = (0, 0);
        loop {
            let to = input.len().min(from + BLOCK);
            let mut count = 0;
            while at + 8 <= to {
                let bytes = load32(input, at);
                let entry = &mut self.table[(bytes.wrapping_mul(0x9e37_79b1) >> (32 - HASH_BITS)) as usize];
                let offset = (at as u32).wrapping_sub(*entry) as usize;
                *entry = at as u32;
                if !(1..=WINDOW_SIZE.min(at)).contains(&offset) || load32(input, at - offset) != bytes {
                    at += 1;
                    continue;
                }
                let mut len = 4;
                while at + len + 8 <= to {
                    let differs = load64(input, at + len) ^ load64(input, at + len - offset);
                    len += differs.trailing_zeros() as usize / 8;
                    if differs != 0 {
                        break;
                    }
                }
                self.start[count] = (at - from) as u32;
                self.end[count] = (at + len - from) as u32;
                self.offset[count] = offset as u32;
                count += 1;
                at += len;
            }
            let (start, end, offset) = (&self.start, &self.end, &self.offset);
            stream.block(to, &Matches { base: from, count, start, end, offset })?;
            if to == input.len() {
                return Ok(stream.finish());
            }
            (from, at) = (to, to);
        }
    }
}
