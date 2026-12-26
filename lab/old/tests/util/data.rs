//! Data to compress, of many kinds
use super::rng::Rng;
use super::stream::{LENGTHS, OFFSETS};
use std::collections::HashSet;

pub const NUM_KINDS: usize = 22;
/// These are always the same. The text of some files in this folder is in others, so they change when those do.
pub const NUM_FIXED: usize = 18;

/// `n` bytes of a random kind
pub fn any(r: &mut Rng, n: usize) -> Vec<u8> {
    let kind = r.below(NUM_KINDS);
    make(r, kind, n)
}

pub fn make(r: &mut Rng, kind: usize, n: usize) -> Vec<u8> {
    let mut v = Vec::with_capacity(n);
    add(r, kind, n, &mut v);
    v
}

fn add(r: &mut Rng, kind: usize, n: usize, v: &mut Vec<u8>) {
    let (start, end) = (v.len(), v.len() + n);
    match kind {
        // one byte
        0 => {
            let b = r.pick(&[0, 0, 255, 97]);
            v.resize(end, b);
        }
        // noise
        1 => {
            v.resize(end, 0);
            r.fill(&mut v[start..]);
        }
        // few symbols, all as common
        2 => {
            let k = r.pick(&[2, 3, 4, 10, 16, 20, 64, 100, 128]);
            v.extend((0..n).map(|_| (48 + r.below(k)) as u8));
        }
        // text
        3 => {
            let words: Vec<Vec<u8>> = (0..r.range(2, 300))
                .map(|_| (0..=r.skewed(12)).map(|_| r.pick(b"etaoinshrdluEcmfw ")).chain(*b" ").collect())
                .collect();
            while v.len() < end {
                let w = r.skewed(words.len());
                v.extend(&words[w]);
                if r.one_in(9) {
                    v.extend(r.pick(&[&b", "[..], b". ", b"\n", b".\r\n\t"]));
                }
            }
        }
        // a period
        4 => {
            let max = r.pick(&[300, 300, 300, 40_000]);
            let period = 1 + r.skewed(max);
            v.extend((0..n.min(period)).map(|_| r.byte()));
            while v.len() < end {
                v.push(v[v.len() - period]);
            }
        }
        // runs
        5 => {
            while v.len() < end {
                let (b, k) = (r.byte(), 1 + r.skewed(1000));
                v.resize(v.len() + k, b);
            }
        }
        // bytes of very different frequency
        6 => v.extend((0..n).map(|_| r.skewed(256) as u8)),
        // records with numbers in them
        7 => {
            let (size, noisy) = (r.range(2, 40), r.below(4));
            let columns: Vec<(usize, usize)> = (0..size).map(|_| (r.below(4), r.below(10))).collect();
            v.extend((0..n).map(|i| match columns[i % size] {
                (0, k) => (i / size >> k) as u8,
                (1, k) => (k * 25) as u8,
                (2, k) if noisy > 0 => r.below(k + 1) as u8,
                _ => (i / size / 7) as u8,
            }));
        }
        // copies from anywhere in the window, with changes
        8 => {
            let (max_len, new) = (r.pick(&[4, 10, 40, 300, 3000]), r.range(1, 30));
            while v.len() < end {
                let done = v.len() - start;
                if done < 64 || r.one_in(new) {
                    v.push(r.byte());
                    continue;
                }
                let d = 1 + if r.one_in(2) { r.skewed(done.min(32768)) } else { r.below(done.min(32768)) };
                for _ in 0..3 + r.skewed(max_len) {
                    v.push(v[v.len() - d]);
                }
            }
        }
        // the same byte nearly everywhere
        9 => {
            let rare = r.pick(&[10, 100, 1000]);
            v.extend((0..n).map(|_| if r.one_in(rare) { r.byte() } else { b'a' }));
        }
        // like Base64: all codes have the same length
        10 => v.extend((0..n).map(|_| r.pick(b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"))),
        // hexadecimal numbers that go up
        11 => {
            let (mut x, step) = (r.next64() >> 32, 1 + r.skewed(100_000));
            while v.len() < end {
                v.extend(format!("{x:08x} ").bytes());
                x += r.below(step) as u64;
            }
        }
        // JSON
        12 => {
            let names = ["id", "name", "value", "timestamp", "description", "x", "enabled"];
            while v.len() < end {
                v.push(b'{');
                for name in &names[..r.range(1, names.len())] {
                    let x = r.skewed(1 << 20);
                    v.extend(match r.below(4) {
                        0 => format!("\"{name}\":{x},").into_bytes(),
                        1 => format!("\"{name}\":\"{x:x}\",").into_bytes(),
                        2 => format!("\"{name}\":true,").into_bytes(),
                        _ => format!("\"{name}\":null,").into_bytes(),
                    });
                }
                v.extend(b"},\n");
            }
        }
        // a long match, then something new, again and again
        13 => {
            while v.len() < end {
                let k = r.pick(&[1, 2, 257, 258, 259, 260, 300, 516, 1000]);
                let b = r.byte();
                v.resize(v.len() + k, b);
                v.push(r.byte());
            }
        }
        // only the high half of the bytes, for codes of 9 bits in static blocks and large checksums
        14 => v.extend((0..n).map(|_| 144 + r.below(112) as u8)),
        // frequencies that make the longest codes possible: every byte is as common as the two next ones together
        15 => {
            let shift = r.byte();
            v.extend((0..n).map(|_| {
                let mut b = shift;
                // The golden ratio's powers do the same as Fibonacci's numbers.
                while r.below(1000) < 618 {
                    b = b.wrapping_add(1);
                }
                b
            }));
        }
        // noise in which some bytes are more common. With up to about 1000 of them, any type of block can be the best.
        16 => {
            let common: Vec<u8> = (0..1 + r.skewed(4)).map(|_| if r.one_in(3) { 0 } else { r.byte() }).collect();
            let (share, first, others) = (r.below(100), r.below(256), r.range(1, 256));
            let mut byte = || if r.below(100) < share { r.pick(&common) } else { (first + r.below(others)) as u8 };
            v.extend((0..n).map(|_| byte()));
        }
        // noise that comes again just inside or outside of the window, or where 16-bit positions start again
        17 => {
            let distance = r.pick(&[32768, 32768, 65536, 32768 - 262, 98304]) + r.range(0, 4) - 2;
            while v.len() < end {
                let k = r.pick(&[3, 4, 5, 8, 20, 258, 1000]);
                for _ in 0..k {
                    v.push(if v.len() - start >= distance { v[v.len() - distance] } else { r.byte() });
                }
                v.extend((0..r.skewed(50)).map(|_| r.byte()));
            }
        }
        // this program's text: something that isn't made up
        18 => {
            const TEXTS: [&str; 3] = [include_str!("data.rs"), include_str!("stream.rs"), include_str!("reference.rs")];
            let text = r.pick(&TEXTS).as_bytes();
            let at = r.below(text.len());
            v.extend(text.iter().cycle().skip(at).take(n));
        }
        // records that are copies of one of the last ones, with something changed now and then
        19 => {
            let (size, back, changes) = (8 + r.skewed(2000), 1 + r.skewed(40), r.below(4));
            v.extend((0..size).map(|_| 32 + r.below(64) as u8));
            while v.len() < end {
                let from = v.len() - (size * (1 + r.below(back))).min(v.len() - start);
                v.extend_from_within(from..from + size);
                let last = v.len() - size;
                (0..changes).for_each(|_| v[last + r.below(size)] = r.byte());
            }
        }
        // text with 16 bits for each letter, as many programs for Windows save it, and now and then a letter that isn't in ASCII
        20 => {
            let (first, others) = (r.below(2), r.pick(&[1000, 100, 10]));
            let letters = make(r, 3, n / 2 + 1);
            v.extend(letters.iter().flat_map(|&letter| {
                let mut two = [0; 2];
                (two[first], two[1 - first]) =
                    if r.one_in(others) { (r.byte(), r.below(8) as u8) } else { (letter, 0) };
                two
            }));
        }
        // a mix of all others
        _ => {
            while v.len() < end {
                let (k, kind) = ((1 + r.skewed(20_000)).min(end - v.len()), r.below(NUM_KINDS - 1));
                add(r, kind, k, v);
            }
        }
    }
    v.truncate(end);
}

/// How often each of 17 symbols is used, so that the best code for them has codes of 16 bits: a bit more often than all those
/// that come before the previous one together.
fn uneven() -> Vec<usize> {
    let mut n = vec![1, 1];
    while n.len() < 17 {
        n.push(n[..n.len() - 1].iter().sum::<usize>() * 103 / 100 + 1);
    }
    n
}
/// The number k as often as `counts[k]` says, in random order. But the most common one comes first, in case that a block
/// begins a bit later than here.
fn mixed(r: &mut Rng, counts: &[usize]) -> Vec<usize> {
    let mut v: Vec<usize> = counts.iter().enumerate().flat_map(|(k, &n)| vec![k; n]).collect();
    v.rotate_right(60);
    r.shuffle(&mut v[60..]);
    v
}
/// Noise that fills the blocks of most compressors, so that something else begins behind it
fn noise(r: &mut Rng) -> Vec<u8> {
    let mut v = vec![0; 65535];
    r.fill(&mut v);
    v
}
/// zlib doesn't look further back.
const FAR: usize = 32768 - 262;

/// Nothing but matches behind the noise, with lengths that need codes of 16 bits, but there are only 15.
pub fn long_lengths(r: &mut Rng) -> Vec<u8> {
    let (mut v, mut after) = (noise(r), None);
    // The first number is for the end of the block. Short matches are more common, or all this would get too long.
    for k in mixed(r, &uneven()[1..]) {
        let len = LENGTHS[17 - k].0 as usize;
        let from = loop {
            // In the noise, and not where the match before could go on
            let from = v.len() - r.range(v.len() - 65535 + len + 1, FAR);
            if Some(v[from]) != after {
                break from;
            }
        };
        after = Some(v[from + len]);
        v.extend_from_within(from..from + len);
    }
    v
}

/// Short matches with noise in between, whose offsets need codes of 16 bits
pub fn long_offsets(r: &mut Rng) -> Vec<u8> {
    const LEN: usize = 5;
    const NEW: usize = 8;
    let mut v = noise(r);
    // Where nothing has been copied from yet. If something came twice, the nearest one would be found.
    let mut unused: HashSet<usize> = (0..v.len() - LEN).step_by(LEN + NEW).collect();
    for k in mixed(r, &uneven()) {
        let (first, extra) = OFFSETS[13 + k];
        let last = (first as usize + (1 << extra) - 1).min(FAR);
        let near = |_| v.len() - r.range(first as usize, last);
        let Some(from) = (0..10_000).map(near).find(|from| unused.remove(from)) else { continue };
        v.extend_from_within(from..from + LEN);
        unused.insert(v.len());
        v.push(!v[from + LEN]); // The match ends here.
        v.extend((1..NEW).map(|_| r.byte()));
    }
    v
}

/// Bytes whose best code has such lengths that the best code for these would need 9 bits, but it can only have 7.
pub fn long_precode(r: &mut Rng) -> Vec<u8> {
    // The numbers of codes with 3, 4, ... 11 bits. One more of 11 bits is for the end of the block.
    const COUNTS: [usize; 9] = [1, 1, 14, 5, 8, 22, 57, 37, 1];
    let mut lens: Vec<usize> = COUNTS.iter().enumerate().flat_map(|(i, &n)| vec![3 + i; n]).collect();
    r.shuffle(&mut lens);
    // Three equal ones in a row could be written as one symbol.
    while let Some(i) = lens.windows(3).position(|w| w == [w[0]; 3]) {
        let other = r.below(lens.len());
        lens.swap(i + 1, other);
    }
    let bytes: Vec<u8> = lens.iter().enumerate().flat_map(|(b, &n)| vec![b as u8; 1 << (11 - n)]).collect();
    // Nothing comes twice, so that there are no matches.
    'again: loop {
        let (mut left, mut v, mut seen) = (bytes.clone(), Vec::<u8>::new(), HashSet::new());
        while !left.is_empty() {
            let next = |i: usize| [v.iter().nth_back(1).copied(), v.last().copied(), Some(left[i])];
            let Some(i) = (0..100).map(|_| r.below(left.len())).find(|&i| !seen.contains(&next(i))) else {
                continue 'again;
            };
            seen.insert(next(i));
            v.push(left.swap_remove(i));
        }
        return v;
    }
}
