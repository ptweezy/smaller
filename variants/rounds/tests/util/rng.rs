//! Random numbers that depend on nothing but the seed, or on what a fuzzer wants.

pub struct Rng {
    state: u64,
    /// The first numbers come from here, so that a fuzzer can change every decision on its own.
    script: Vec<u8>,
    at: usize,
}

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng { state: seed, script: Vec::new(), at: 0 }
    }
    /// Independent numbers for case `number` of the test `name`
    pub fn for_case(seed: u64, name: &str, number: u64) -> Rng {
        let mut r = Rng::new(seed);
        for b in name.bytes().map(u64::from).chain([number]) {
            r.state = r.next64() ^ b;
        }
        r
    }
    pub fn scripted(script: &[u8]) -> Rng {
        Rng { state: script.len() as u64, script: script.to_vec(), at: 0 }
    }

    pub fn next64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.state ^ self.state >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ z >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ z >> 31
    }
    fn next32(&mut self, n: usize) -> u64 {
        if self.at >= self.script.len() {
            return self.next64() >> 32;
        }
        // As few bytes as possible, so that the fuzzer sees what each of them does
        let bytes = match n {
            0..=0x100 => 1,
            0x101..=0x10000 => 2,
            _ => 4,
        };
        let mut v = 0;
        for i in 0..bytes {
            v |= (self.script.get(self.at + i).copied().unwrap_or(0) as u64) << (32 - 8 * (i + 1));
        }
        self.at += bytes;
        v
    }

    /// A number from 0 to n - 1, or 0 if n is 0
    pub fn below(&mut self, n: usize) -> usize {
        debug_assert!(n as u64 <= 1 << 32);
        (self.next32(n) * n as u64 >> 32) as usize
    }
    pub fn range(&mut self, from: usize, to_including: usize) -> usize {
        from + self.below(to_including - from + 1)
    }
    /// Once in n times on average
    pub fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
    /// Like `below`, but small numbers are as common as large ones: every number of bits is as likely as the others.
    pub fn skewed(&mut self, n: usize) -> usize {
        let bits = usize::BITS - n.leading_zeros();
        let shift = self.below(bits as usize + 1);
        self.below(n) >> shift
    }
    pub fn byte(&mut self) -> u8 {
        self.below(256) as u8
    }
    pub fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len())]
    }
    pub fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in 1..v.len() {
            v.swap(i, self.below(i + 1));
        }
    }
    pub fn fill(&mut self, p: &mut [u8]) {
        let (words, rest) = p.as_chunks_mut::<8>();
        for w in words {
            *w = self.next64().to_le_bytes();
        }
        let last = self.next64().to_le_bytes();
        rest.copy_from_slice(&last[..rest.len()]);
    }
}
