//! A decoder that is as simple as possible, written straight from RFC 1950, 1951 and 1952. It says what has to come out of
//! any input, also which error, and it works where there is no zlib. (Where there is one, it is checked against that.)
//!
//! The first thing that goes wrong decides about the error, in the order in which a decoder comes across it:
//! - The parts of a header are only looked at when all of it is there: the block type, the three counts, the code length
//!   code, all the code lengths, the size of a stored block. The same goes for the gzip header's first 10 bytes and the
//!   checksums at the end.
//! - An invalid code counts as invalid if there are 15 more bits. Otherwise the input is truncated.
//! - A match with an offset that is too large is invalid, also if there is no room for it.
//!
//! If there isn't enough room, it can also be true that the input is wrong or ends too early. Fast decoders sometimes find
//! that first.
use zmash::DecompressError::{BadData, NoSpace, Truncated};
use zmash::{DecompressError, Decompressed, Format};

pub struct Verdict {
    pub result: Result<Decompressed, DecompressError>,
    /// Another error that is as true as the first one
    pub or: Option<DecompressError>,
    /// Everything that comes out in front of the end or the first error. If that is the end of the input in a stored block,
    /// what is there of the block counts, too, even if there is no room for it.
    pub output: Vec<u8>,
    /// As many bytes, but each one is wrong. They are what is in a buffer before the output, so what isn't written gets noticed.
    pub wrong: Vec<u8>,
    /// Only the error is known, and not the output in front of it.
    pub only_error: bool,
    /// The number of input bits behind that
    pub left: u64,
}

pub fn decompress(format: Format, input: &[u8], room: usize) -> Verdict {
    let mut d = Decoder { input, pos: 0, room, output: Vec::new() };
    let result = d.wrapped(format);
    let or = match result {
        Err(NoSpace) => {
            let mut d = Decoder { input, pos: 0, room: room + (1 << 20), output: Vec::new() };
            d.wrapped(format).err().filter(|&e| e != NoSpace)
        }
        Err(Truncated) if d.output.len() > room => Some(NoSpace), // in a stored block
        _ => None,
    };
    let wrong = d.output.iter().map(|byte| !byte).collect();
    Verdict { result, or, left: d.end().saturating_sub(d.pos), output: d.output, wrong, only_error: false }
}

/// Where the first byte is that isn't the same, if one of them is longer, only as far as the other one goes. Without optimizations,
/// and above all in Miri, comparing all of it at once is much faster than a loop.
pub fn difference(a: &[u8], b: &[u8]) -> Option<usize> {
    let n = a.len().min(b.len());
    if a[..n] == b[..n] { None } else { a.iter().zip(b).position(|(a, b)| a != b) }
}

/// The tables in RFC 1951, section 3.2.5: the first length or offset, and the number of extra bits
#[rustfmt::skip]
const LENGTHS: [(usize, u32); 29] = [
    (3, 0), (4, 0), (5, 0), (6, 0), (7, 0), (8, 0), (9, 0), (10, 0), (11, 1), (13, 1),
    (15, 1), (17, 1), (19, 2), (23, 2), (27, 2), (31, 2), (35, 3), (43, 3), (51, 3), (59, 3),
    (67, 4), (83, 4), (99, 4), (115, 4), (131, 5), (163, 5), (195, 5), (227, 5), (258, 0),
];
#[rustfmt::skip]
const OFFSETS: [(usize, u32); 30] = [
    (1, 0), (2, 0), (3, 0), (4, 0), (5, 1), (7, 1), (9, 2), (13, 2), (17, 3), (25, 3),
    (33, 4), (49, 4), (65, 5), (97, 5), (129, 6), (193, 6), (257, 7), (385, 7), (513, 8), (769, 8),
    (1025, 9), (1537, 9), (2049, 10), (3073, 10), (4097, 11), (6145, 11), (8193, 12), (12289, 12), (16385, 13), (24577, 13),
];

/// The code lengths of a static block
pub fn static_lengths() -> (Vec<u8>, Vec<u8>) {
    let of = |sym| match sym {
        0..144 => 8,
        144..256 => 9,
        256..280 => 7,
        _ => 8,
    };
    ((0..288).map(of).collect(), vec![5; 32])
}

struct Code {
    /// The number of codes by length, and the symbols in the order of their codes
    count: [i32; 16],
    symbols: Vec<u16>,
}
impl Code {
    /// Returns `None` if there are more codes than possible, or fewer. Only a single code of one bit, or none, is fine, too.
    fn new(lengths: &[u8]) -> Option<Code> {
        let mut count = [0; 16];
        lengths.iter().for_each(|&n| count[n as usize] += 1);
        let num = lengths.len() - count[0] as usize;
        // A code of n bits takes 2^(15 - n) of the 2^15 possible inputs.
        let taken: i32 = (1..16).map(|n| count[n] << (15 - n)).sum();
        if taken != 1 << 15 && !(num == 0 || num == 1 && count[1] == 1) {
            return None;
        }
        // Where the next symbol of each length goes
        let mut next = [0; 16];
        for n in 2..16 {
            next[n] = next[n - 1] + count[n - 1] as usize;
        }
        let mut symbols = vec![0; num];
        for (sym, &n) in lengths.iter().enumerate().filter(|x| *x.1 != 0) {
            symbols[next[n as usize]] = sym as u16;
            next[n as usize] += 1;
        }
        Some(Code { count, symbols })
    }
    /// The codes of a static block
    fn fixed() -> &'static (Code, Code) {
        static CODES: std::sync::OnceLock<(Code, Code)> = std::sync::OnceLock::new();
        CODES.get_or_init(|| {
            let (litlen, offset) = static_lengths();
            (Code::new(&litlen).unwrap(), Code::new(&offset).unwrap())
        })
    }
}

struct Decoder<'a> {
    input: &'a [u8],
    /// The next bit
    pos: u64,
    room: usize,
    output: Vec<u8>,
}

impl Decoder<'_> {
    fn end(&self) -> u64 {
        self.input.len() as u64 * 8
    }
    /// Bits from `pos + skip` on, with zeros behind the end of the input
    fn peek(&self, skip: u32, n: u32) -> u32 {
        let from = self.pos + skip as u64;
        let rest = self.input.get((from / 8) as usize..).unwrap_or(&[]);
        let bytes = rest.first_chunk().copied().unwrap_or_else(|| {
            let mut last = [0; 8];
            last[..rest.len()].copy_from_slice(rest);
            last
        });
        (u64::from_le_bytes(bytes) >> (from % 8)) as u32 & ((1 << n) - 1)
    }
    fn skip(&mut self, n: u32) -> Result<(), DecompressError> {
        self.pos += n as u64;
        if self.pos > self.end() { Err(Truncated) } else { Ok(()) }
    }
    fn take(&mut self, n: u32) -> Result<u32, DecompressError> {
        let v = self.peek(0, n);
        self.skip(n).map(|()| v)
    }
    /// The code that starts `skip` bits from here: symbol and length
    fn symbol(&self, code: &Code, skip: u32) -> Result<(usize, u32), DecompressError> {
        let bits = self.peek(skip, 15);
        // The codes of n bits are consecutive numbers, which start behind twice the last one of n - 1 bits.
        let (mut value, mut first, mut index) = (0, 0, 0);
        for n in 1..=15 {
            value = 2 * value + (bits >> (n - 1) & 1) as i32;
            if value - first < code.count[n] {
                return Ok((code.symbols[(index + value - first) as usize] as usize, n as u32));
            }
            index += code.count[n];
            first = 2 * (first + code.count[n]);
        }
        Err(self.invalid(skip))
    }
    fn invalid(&self, skip: u32) -> DecompressError {
        if self.pos + skip as u64 + 15 > self.end() { Truncated } else { BadData }
    }

    fn wrapped(&mut self, format: Format) -> Result<Decompressed, DecompressError> {
        let done = |d: &Self, trailer| {
            Ok(Decompressed { read: d.pos.div_ceil(8) as usize + trailer, written: d.output.len() })
        };
        let header = match format {
            Format::Raw => 0,
            Format::Zlib => zlib_header(self.input)?,
            Format::Gzip => gzip_header(self.input)?,
        };
        self.pos = 8 * header as u64;
        self.blocks()?;
        let trailer = &self.input[self.pos.div_ceil(8) as usize..];
        match format {
            Format::Raw => done(self, 0),
            Format::Zlib => {
                let t = trailer.get(..4).ok_or(Truncated)?;
                if t == adler32(&self.output).to_be_bytes() { done(self, 4) } else { Err(BadData) }
            }
            Format::Gzip => {
                let t = trailer.get(..8).ok_or(Truncated)?;
                let size = self.output.len() as u32;
                if t[..4] == crc32(&self.output).to_le_bytes() && t[4..] == size.to_le_bytes() {
                    done(self, 8)
                } else {
                    Err(BadData)
                }
            }
        }
    }

    fn blocks(&mut self) -> Result<(), DecompressError> {
        loop {
            let header = self.take(3)?;
            match header >> 1 {
                0 => self.stored()?,
                1 => self.symbols(&Code::fixed().0, &Code::fixed().1)?,
                2 => {
                    let (litlen, offset) = self.dynamic_header()?;
                    self.symbols(&litlen, &offset)?;
                }
                _ => return Err(BadData),
            }
            if header & 1 != 0 {
                return Ok(());
            }
        }
    }

    fn stored(&mut self) -> Result<(), DecompressError> {
        let at = self.pos.div_ceil(8) as usize;
        let head = self.input.get(at..at + 4).ok_or(Truncated)?;
        let len = head[0] as usize | (head[1] as usize) << 8;
        if head[0] != !head[2] || head[1] != !head[3] {
            return Err(BadData);
        }
        let there = &self.input[at + 4..];
        let Some(data) = there.get(..len) else {
            self.output.extend_from_slice(there);
            return Err(Truncated);
        };
        if self.output.len() + len > self.room {
            return Err(NoSpace);
        }
        self.output.extend_from_slice(data);
        self.pos = 8 * (at + 4 + len) as u64;
        Ok(())
    }

    fn dynamic_header(&mut self) -> Result<(Code, Code), DecompressError> {
        let counts = self.take(14)?;
        let (litlen, offset, pre) = (257 + (counts & 31), 1 + (counts >> 5 & 31), 4 + (counts >> 10));
        if litlen > 286 || offset > 30 {
            return Err(BadData);
        }
        let mut lengths = [0; 19];
        for sym in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].into_iter().take(pre as usize) {
            lengths[sym] = self.peek(0, 3) as u8;
            self.pos += 3;
        }
        self.skip(0)?;
        let pre = Code::new(&lengths).filter(|c| c.symbols.len() > 1).ok_or(BadData)?;

        let (mut lengths, num) = (Vec::new(), (litlen + offset) as usize);
        let mut valid = true;
        while lengths.len() < num {
            let (sym, n) = self.symbol(&pre, 0).expect("the code is complete");
            self.skip(n)?;
            let (value, count) = match sym {
                16 => {
                    valid &= !lengths.is_empty();
                    (lengths.last().copied().unwrap_or(0), 3 + self.take(2)?)
                }
                17 => (0, 3 + self.take(3)?),
                18 => (0, 11 + self.take(7)?),
                len => (len as u8, 1),
            };
            lengths.extend((0..count).map(|_| value));
        }
        if !valid || lengths.len() != num || lengths[256] == 0 {
            return Err(BadData);
        }
        let (litlen, offset) = lengths.split_at(litlen as usize);
        Ok((Code::new(litlen).ok_or(BadData)?, Code::new(offset).ok_or(BadData)?))
    }

    fn symbols(&mut self, litlen: &Code, offset: &Code) -> Result<(), DecompressError> {
        loop {
            let (sym, n) = self.symbol(litlen, 0)?;
            if sym > 256 {
                let (len, offset, bits) = self.matched(offset, sym, n)?;
                self.skip(bits)?;
                if offset > self.output.len() {
                    return Err(BadData);
                }
                if self.output.len() + len > self.room {
                    return Err(NoSpace);
                }
                for _ in 0..len {
                    self.output.push(self.output[self.output.len() - offset]);
                }
                continue;
            }
            self.skip(n)?;
            if sym == 256 {
                return Ok(());
            }
            if self.output.len() == self.room {
                return Err(NoSpace);
            }
            self.output.push(sym as u8);
        }
    }

    /// The match with the length symbol `sym`, whose code has n bits: length, offset, and all bits that it uses
    fn matched(&self, offset: &Code, sym: usize, n: u32) -> Result<(usize, usize, u32), DecompressError> {
        let &(len, extra) = LENGTHS.get(sym - 257).ok_or_else(|| self.invalid(0))?;
        let len = len + self.peek(n, extra) as usize;
        let at = n + extra;
        let (sym, n) = self.symbol(offset, at)?;
        let &(offset, extra) = OFFSETS.get(sym).ok_or_else(|| self.invalid(at))?;
        Ok((len, offset + self.peek(at + n, extra) as usize, at + n + extra))
    }
}

/// Checks the header and returns its size.
fn zlib_header(input: &[u8]) -> Result<usize, DecompressError> {
    let h = input.get(..2).ok_or(Truncated)?;
    let deflate = h[0] & 15 == 8;
    let window = h[0] >> 4 <= 7;
    let dictionary = h[1] & 32 != 0;
    let check = (h[0] as u32 * 256 + h[1] as u32).is_multiple_of(31);
    if deflate && window && !dictionary && check { Ok(2) } else { Err(BadData) }
}
fn gzip_header(input: &[u8]) -> Result<usize, DecompressError> {
    let h = input.get(..10).ok_or(Truncated)?;
    let flags = h[3];
    if h[..3] != [0x1f, 0x8b, 8] || flags >= 32 {
        return Err(BadData);
    }
    let mut at = 10;
    let bytes = |at: usize, n: usize| input.get(at..at + n).ok_or(Truncated);
    if flags & 4 != 0 {
        let size = bytes(at, 2)?;
        let size = size[0] as usize + 256 * size[1] as usize;
        bytes(at + 2, size)?;
        at += 2 + size;
    }
    for text in [8, 16] {
        if flags & text != 0 {
            while bytes(at, 1)? != [0] {
                at += 1;
            }
            at += 1;
        }
    }
    if flags & 2 != 0 {
        if bytes(at, 2)? != (crc32(&input[..at]) as u16).to_le_bytes() {
            return Err(BadData);
        }
        at += 2;
    }
    Ok(at)
}

/// Continues a CRC-32, bit by bit
pub fn crc32_from(crc: u32, data: &[u8]) -> u32 {
    !data
        .iter()
        .fold(!crc, |crc, &b| (0..8).fold(crc ^ b as u32, |c, _| c >> 1 ^ if c & 1 != 0 { 0xedb88320 } else { 0 }))
}
pub fn adler32_from(adler: u32, data: &[u8]) -> u32 {
    let (a, b) = data.iter().fold((adler & 0xffff, adler >> 16), |(a, b), &v| {
        let a = (a + v as u32) % 65521;
        (a, (a + b) % 65521)
    });
    b << 16 | a
}
pub fn crc32(data: &[u8]) -> u32 {
    // Four bits at a time are fast enough for everything here.
    const TABLE: [u32; 16] = {
        let mut t = [0u32; 16];
        let mut i = 0;
        while i < 16 {
            let (mut c, mut bit) = (i as u32, 0);
            while bit < 4 {
                c = c >> 1 ^ (c & 1) * 0xedb88320;
                bit += 1;
            }
            t[i] = c;
            i += 1;
        }
        t
    };
    !data.iter().fold(!0, |c, &b| {
        let c = c ^ b as u32;
        let c = c >> 4 ^ TABLE[c as usize & 15];
        c >> 4 ^ TABLE[c as usize & 15]
    })
}
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u64, 0u64);
    for part in data.chunks(1 << 16) {
        for &v in part {
            a += v as u64;
            b += a;
        }
        (a, b) = (a % 65521, b % 65521);
    }
    (b << 16 | a) as u32
}
