//! Reads the code lengths of a dynamic block.
use crate::common::*;

/// The most bytes that a header can have
pub(super) const HEADER_MAX: usize = 320;
/// The table for the code length code, indexed by the next 7 bits. An entry has:
/// - bits 0–2: bits of the code, 3–7: bits including the extra ones
/// - bits 8–14: mask for the extra bits, 15–18: repeat count without them
/// - bits 24–27: the length to write, unless bit 31 says that it is the previous one
pub(super) type PreTable = [u32; 1 << MAX_PRE_CODELEN];

/// The code lengths of a block, litlen first
#[repr(C)]
pub(super) struct Lengths {
    lens: [u8; NUM_LITLEN + NUM_OFFSET],
    num_litlen: usize,
    num: usize,
}
zeroable! { @check Lengths { lens: [u8; 320], num_litlen: usize, num: usize } }

impl Lengths {
    pub(super) fn litlen(&self) -> &[u8] {
        &self.lens[..self.num_litlen]
    }
    pub(super) fn offset(&self) -> &[u8] {
        &self.lens[self.num_litlen..self.num]
    }

    /// The lengths of a static block
    pub(super) fn set_static(&mut self) {
        self.lens[..144].fill(8);
        self.lens[144..256].fill(9);
        self.lens[256..280].fill(7);
        self.lens[280..288].fill(8);
        self.lens[288..].fill(5);
        (self.num_litlen, self.num) = (NUM_LITLEN, NUM_LITLEN + NUM_OFFSET);
    }

    /// Reads the lengths from bit `*pos` of `data` on. There have to be [`HEADER_MAX`] readable bytes from there. If the
    /// result is false, they are invalid, and `*pos` is behind the bits that show it.
    pub(super) fn read(&mut self, pre: &mut PreTable, data: &[u8], pos: &mut u64) -> bool {
        const ORDER: [u8; NUM_PRECODE] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
        let peek = |p: u64| load64(data, (p >> 3) as usize) >> (p & 7);
        let mut p = *pos;
        let b = peek(p);
        let (litlen, offset, num_pre) =
            (257 + (b & 31) as usize, 1 + (b >> 5 & 31) as usize, 4 + (b >> 10 & 15) as usize);

        p += 14;
        *pos = p;
        if litlen > 286 || offset > 30 {
            return false;
        }
        let b = peek(p); // 57 bits are enough for all 19.
        let mut pre_lens = [0; NUM_PRECODE];
        for (i, &sym) in ORDER[..num_pre].iter().enumerate() {
            pre_lens[sym as usize] = (b >> (3 * i) & 7) as u8;
        }
        p += 3 * num_pre as u64;
        *pos = p;
        if !build_pre(pre, &pre_lens) {
            return false;
        }

        // Each step writes 8 lengths and moves on by as many as there are. A run of zeros can be longer than that, so the
        // array starts out as zeros.
        let num = litlen + offset;
        let mut buf = [0; NUM_LITLEN + NUM_OFFSET + 138 + 8];
        let mut n = 0;
        let mut prev = !0; // marks a repeat without a previous length
        while n < num {
            let mut b = peek(p);
            for _ in 0..4 {
                // at most 14 bits each
                let e = pre[b as usize & 127];
                let same = (e as i32 >> 31) as i64 as u64;
                prev = prev & same | (e >> 24 & 15) as u64 * 0x0101_0101_0101_0101;
                put(&mut buf, n, prev.to_le_bytes());
                n += (e >> 15 & 15) as usize + ((b >> (e & 7)) as u32 & e >> 8 & 127) as usize;
                p += (e >> 3 & 31) as u64;
                b >>= e >> 3 & 31;
                if n >= num {
                    break;
                }
            }
        }
        *pos = p;
        self.lens.copy_from_slice(&buf[..NUM_LITLEN + NUM_OFFSET]);
        (self.num_litlen, self.num) = (litlen, num);
        n == num && buf[0] as usize <= MAX_CODELEN && buf[EOB] != 0
    }
}

fn build_pre(pre: &mut PreTable, lens: &[u8; NUM_PRECODE]) -> bool {
    let space: u32 = lens.iter().map(|&n| if n != 0 { 128 >> n } else { 0 }).sum();
    if space != 128 {
        return false;
    }
    let mut code = 0u32;
    for n in 1..=7 {
        for (sym, _) in lens.iter().enumerate().filter(|x| *x.1 == n) {
            // extra bits, repeat count, and the length to write
            let (x, count, len) = match sym as u32 {
                16 => (2, 3, 1 << 31),
                17 => (3, 3, 0),
                18 => (7, 11, 0),
                len => (0, 1, len << 24),
            };
            let e = n as u32 | (n as u32 + x) << 3 | ((1 << x) - 1) << 8 | count << 15 | len;
            for i in (code as usize..128).step_by(1 << n) {
                pre[i] = e;
            }
            // the next code, with its bits reversed
            let zeros = !code & ((1 << n) - 1);
            let bit = 1 << (31 - (zeros | 1).leading_zeros());
            code = code & (bit - 1) | bit;
        }
    }
    true
}
