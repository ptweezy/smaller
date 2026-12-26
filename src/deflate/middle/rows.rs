//! For a level above these: the nearest match of every length from 3 to 18 for each position, and the longest one.
//!
//! Each length has a pass of its own over a region and the 32 KB in front of it. The hash value of so many bytes says where in a
//! table a position belongs, and 14 more bits of it are in the entry, above the position. So the difference between an entry and
//! the one that was there before says at once whether the bytes are the same and how far away they are, without looking at them.
//! It's wrong for one of 2^30 different strings, so whoever takes a match has to compare its bytes.
use super::find::List;
use super::path::{Tile, turn};
use super::simd::*;
use super::*;
use crate::deflate::best::{encode, same};

/// The lengths that have a list each
const SHORT: usize = 16;
/// Then there are lists for strings that are so many bytes longer than the ones before them.
const LONGER: &[usize] = match setting(option_env!("LONGER"), 0) {
    0 => &[14, 28],
    1 => &[4, 10, 28],
    2 => &[4, 6, 8, 24],
    3 => &[3, 3, 4, 4, 8, 24],
    4 => &[2, 2, 2, 4, 4, 8, 24],
    5 => &[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 6, 24],
    6 => &[6, 24],
    7 => &[],
    8 => &[8],
    9 => &[8, 16],
    10 => &[4, 8, 16, 32],
    11 => &[14, 28, 60],
    12 => &[14, 28, 60, 120],
    13 => &[18, 36, 72, 100],
    14 => &[28, 74, 120],
    _ => &[14],
};
const LISTS: usize = SHORT + LONGER.len();
/// The passes work on so many positions at a time.
const PIECE: usize = 2048;
const fn setting(x: Option<&str>, or: u32) -> u32 {
    match x {
        Some(x) => x.as_bytes()[0] as u32 - b'a' as u32,
        None => or,
    }
}
/// The table has 2^BITS entries, in sets of WAYS.
const BITS: u32 = setting(option_env!("BITS"), 16);
const WAYS: usize = setting(option_env!("WAYS"), 1) as usize;
/// Leaves out lists: 0 = none, 1 = odd lengths from 5 on, 2 = odd lengths from 9 on, 3 = 11, 13, 14, 15, 17
const LEAVE: u32 = setting(option_env!("LEAVE"), 0);
const fn is_left_out(list: usize) -> bool {
    let len = list + 3;
    list < SHORT && match LEAVE {
        0 => false,
        1 => len >= 5 && len % 2 == 1,
        2 => len >= 9 && len % 2 == 1,
        3 => len == 11 || len == 13 || len == 14 || len == 15 || len == 17,
        _ => len == 7 || len == 9 || len == 11 || len == 13 || len == 14 || len == 15 || len == 17,
    }
}
/// 1 = each pass only looks at positions whose strings are there twice, 2 = with two ways up to 5 bytes, 3 = up to 8 bytes
const GROUPS: u32 = setting(option_env!("GROUPS"), 0);
/// Only these lengths have tables, which keep the four last places of each string. The lengths between them come from places that
/// are next to each other.
const SETS: &[usize] = match setting(option_env!("SETS"), 0) {
    0 => &[],
    1 => &[3, 4, 6, 9, 13, 18],
    2 => &[3, 5, 8, 12, 18],
    3 => &[3, 4, 5, 7, 10, 14, 18],
    4 => &[3, 6, 12, 18],
    5 => &[3, 4, 5, 6, 8, 10, 13, 18],
    6 => &[3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18],
    7 => &[3, 4, 6, 8, 12, 18],
    8 => &[3, 5, 9, 18],
    _ => &[3, 4, 5, 6, 8, 11, 18],
};
/// The most positions of a region
pub(crate) const REGION: usize = 1 << (17 + setting(option_env!("REGIONS"), 0));
/// The most positions that have hash values: also the history, and some behind the region
const ALL: usize = WINDOW_SIZE + REGION + PIECE;
/// An entry has so many bits for its position. The first one is so large that an empty entry is too far away for all.
const PLACE: u32 = 18 + setting(option_env!("REGIONS"), 0);
const FIRST: u32 = WINDOW_SIZE as u32 + 1;
const _: () = assert!(ALL + (FIRST as usize) < 1 << PLACE);
/// Makes a hash value one byte longer.
const FACTOR: u32 = 0x9e37_79b1;
/// If a match has so many bytes, nobody looks for a longer one.
const ENOUGH: usize = match setting(option_env!("ENOUGHS"), 0) {
    0 => 64,
    1 => 258,
    2 => 128,
    _ => 32,
};
/// 1 = only the match of the longest string that comes again is compared.
const ONE: u32 = setting(option_env!("ONE"), 0);
/// Where a match begins, so many of those with the same string are compared.
const WALK: u32 = setting(option_env!("WALK"), 0);
const NEARER: bool = setting(option_env!("NEARER"), 0) > 0;

/// The symbols of the nearest offsets for 16 lengths, or 31
pub(crate) type Symbols = [u8; 16];
pub(super) const NONE: u8 = 31;
/// So many positions behind a region have entries, too.
const BEHIND: usize = 512;

/// What is found for each position: the symbols for lengths from 3 to 18, and the longest match if it has more bytes, or 0
pub(crate) struct Spread<'a> {
    pub(crate) short: &'a mut [Symbols],
    pub(crate) long: &'a mut [u32],
}

zeroable! {
    pub(crate) struct Rows {
        /// The history and the region, and zeros behind them
        bytes: [u8; ALL + 64],
        /// The hash values of the strings that begin there
        hash: [u32; ALL + 32],
        table: [u32; 1 << BITS],
        /// The entries of a piece, and those that they have replaced
        new_entries: [u32; PIECE],
        old_entries: [u32; PIECE],
        /// How far away the same string was last - 1, or something above 32767
        near: [[u16; ALL + LAG]; LISTS],
        /// The positions that a pass looks at, with their hash values above them, and whether the next pass needs them
        list: [u64; ALL],
        marks: [u8; ALL],
        /// How far away the last four places in the same set are - 1, or 65535 if they have other strings
        sets: Sets,
        /// Where in the input the lists begin
        start: usize,
        /// The symbols of 32 positions for each length, and then for each position
        columns: List<u8>,
        tile: Tile,
        /// One bit for each position from which on another long match is possible
        pub(crate) new: [u64; (REGION + BEHIND) / 64 + 1],
    }
}

simd! {
    /// Makes the strings of a piece one byte longer.
    #[inline(never)]
    fn lengthen(cpu, hash: &mut [u32; PIECE], entries: &mut [u32; PIECE], bytes: &[u8; PIECE], first: u32) {
        for (i, ((hash, entry), &byte)) in hash.iter_mut().zip(entries).zip(bytes).enumerate() {
            *hash = hash.wrapping_add(byte as u32).wrapping_mul(FACTOR);
            *entry = *hash << PLACE | (first + i as u32);
        }
    }
}

simd! {
    /// Joins the hash values of strings with those that begin `by` bytes farther on.
    #[inline(never)]
    fn join(cpu, hash: &mut [u32], by: usize) {
        for i in 0..hash.len() - by {
            hash[i] = hash[i].wrapping_mul(FACTOR).wrapping_add(hash[i + by]);
        }
    }
}

simd! {
    /// Puts the entries of a piece into the table, and finds out how far away the ones before were.
    #[inline(never)]
    fn look_up(cpu, table: &mut [u32; 1 << BITS], hash: &[u32; PIECE], new: &[u32; PIECE], old: &mut [u32; PIECE], near: &mut [u16; PIECE]) {
        for ((old, &new), &hash) in old.iter_mut().zip(new).zip(hash) {
            if WAYS == 1 {
                *old = core::mem::replace(&mut table[(hash >> (32 - BITS)) as usize], new);
            } else if WAYS == 4 {
                // The newest one comes first, and the oldest one goes. The least difference is the nearest one with the same tag.
                let set = &mut table.as_chunks_mut::<4>().0[(hash >> (34 - BITS)) as usize];
                *old = cpu.push_4(set, new);
            } else {
                let set = &mut table.as_chunks_mut::<2>().0[(hash >> (33 - BITS)) as usize];
                let [a, b] = *set;
                let is_same = (a ^ new) < 1 << PLACE;
                *old = core::hint::select_unpredictable(is_same, a, b);
                *set = [new, core::hint::select_unpredictable(is_same, b, a)];
            }
        }
        for ((near, &new), &old) in near.iter_mut().zip(new).zip(&*old) {
            let by = if WAYS == 4 { old } else { new.wrapping_sub(old) };
            *near = by.wrapping_sub(1).min(0xffff) as u16;
        }
    }
}

simd! {
    /// Makes the rows of 32 positions, which begin at `at` in the lists.
    #[inline(never)]
    fn make(cpu, near: &[[u16; ALL + LAG]; LISTS], columns: &mut List<u8>, tile: &mut Tile, short: &mut [Symbols; LANES], at: usize) {
        for part in (0..LANES).step_by(S::N) {
            let mut nearest = [cpu.all(255); 2];
            for len in (0..SHORT).rev() {
                no_unrolling();
                // A match of more bytes is one of fewer, too.
                if is_left_out(len) {
                    // The next shorter list that there is, if the match goes on for so many positions with the same offset
                    let mut by = 1;
                    while is_left_out(len - by) {
                        by += 1;
                    }
                    let list = &near[len - by];
                    let now = cpu.first_16(list[at + part..].first_chunk().unwrap());
                    let next = cpu.first_16(list[at + part + by..].first_chunk().unwrap());
                    let mut j = 0;
                    nearest = nearest.map(|v| {
                        let is_same = cpu.equal_16(now[j], next[j]);
                        let other = cpu.or(now[j], cpu.without(cpu.all(255), is_same));
                        j += 1;
                        cpu.min_16(v, other)
                    });
                } else {
                    let now = cpu.first_16(near[len][at + part..].first_chunk().unwrap());
                    nearest = [cpu.min_16(nearest[0], now[0]), cpu.min_16(nearest[1], now[1])];
                }
                cpu.store(columns, len * LANES + part, cpu.symbols(nearest));
            }
        }
        turn(cpu.into(), tile, columns, 0, LANES, 16);
        for (lane, short) in short.iter_mut().enumerate() {
            no_unrolling();
            *short = tile[lane % 16].as_chunks().0[lane / 16];
        }
    }
}

/// Makes the strings at some positions `more` bytes longer, and finds out how far away the ones before were. Returns how many
/// positions have others with the same string.
#[inline(never)]
fn refine<const TWO: bool>(
    list: &mut [u64],
    table: &mut [u32; 1 << BITS],
    near: &mut [u16; ALL + LAG],
    marks: &mut [u8; ALL],
    bytes: &[u8; ALL],
    more: usize,
) -> usize {
    for x in &mut *list {
        let at = *x as u32 as usize;
        let hash = ((*x >> 32) as u32).wrapping_add(bytes[(at + more).min(ALL - 1)] as u32).wrapping_mul(FACTOR);
        *x = (hash as u64) << 32 | at as u64;
        let new = hash << PLACE | (FIRST + at as u32);
        let old = if TWO {
            let set = &mut table.as_chunks_mut::<2>().0[(hash >> (33 - BITS)) as usize];
            let [a, b] = *set;
            let is_same = (a ^ new) < 1 << PLACE;
            *set = [new, core::hint::select_unpredictable(is_same, b, a)];
            core::hint::select_unpredictable(is_same, a, b)
        } else {
            core::mem::replace(&mut table[(hash >> (32 - BITS)) as usize], new)
        };
        let by = new.wrapping_sub(old);
        let same = by.wrapping_sub(1) < WINDOW_SIZE as u32;
        near[at] = by.wrapping_sub(1).min(0xffff) as u16;
        let other = at.wrapping_sub(core::hint::select_unpredictable(same, by, 0) as usize);
        marks[at] = same as u8;
        marks[other.min(ALL - 1)] = same as u8;
    }
    let mut n = 0;
    for k in 0..list.len() {
        let x = list[k];
        list[n.min(k)] = x;
        n += marks[(x as u32 as usize).min(ALL - 1)] as usize;
    }
    n
}

/// Lists of the nearest places begin with so many entries that belong to no position.
const SHIFT: usize = if SETS.is_empty() { 0 } else { LAG };
/// The lists of sets go on for so many positions in front of a piece: each longer length is done for a few fewer of the last ones.
const LAG: usize = 16 * 8;
type Sets = [[u16; 4]; LAG + PIECE + 32];

simd! {
    /// Joins the hash values of strings with those that begin `by` bytes farther on, and makes entries of them.
    #[inline(never)]
    fn join_piece(cpu, hash: &mut [u32; PIECE + 32], entries: &mut [u32; PIECE], first: u32, by: usize) {
        let mut places: [u32; 8] = core::array::from_fn(|k| first + k as u32);
        for (i, entries) in entries.as_chunks_mut::<8>().0.iter_mut().enumerate() {
            let [now, next]: [&[u32; 8]; 2] = [0, by % 16].map(|by| hash[i % (PIECE / 8) * 8 + by..].first_chunk().unwrap());
            let new: [u32; 8] = core::array::from_fn(|k| now[k].wrapping_mul(FACTOR).wrapping_add(next[k]));
            *entries = core::array::from_fn(|k| new[k] << PLACE | places[k]);
            places = places.map(|place| place + 8);
            *hash[i % (PIECE / 8) * 8..].first_chunk_mut().unwrap() = new;
        }
    }
}

simd! {
    /// Puts the entries of a piece into sets of four, and finds out how far away the ones before were.
    #[inline(never)]
    fn look_up_sets(cpu, table: &mut [u32; 1 << BITS], hash: &[u32; PIECE], new: &[u32; PIECE], sets: &mut Sets) {
        for ((to, &new), &hash) in sets[LAG..].iter_mut().zip(new).zip(hash) {
            let set = &mut table.as_chunks_mut::<4>().0[(hash >> (34 - BITS)) as usize];
            cpu.push_set(set, new, to);
        }
    }
}

simd! {
    /// The nearest place of each set. If a string gets longer, only those stay from as far away as the next position has one.
    #[inline(never)]
    fn nearest(cpu, sets: &mut [[u16; 4]; PIECE + 32], near: &mut [u16; PIECE], longer: bool) {
        for (i, near) in near.as_chunks_mut::<16>().0.iter_mut().enumerate() {
            for part in 0..32 / S::N {
                let all = core::array::from_fn(|j| {
                    let at = (16 * i + 8 * part + j * (S::N / 8)) % PIECE;
                    let mut now = cpu.sets(sets[at..].first_chunk().unwrap());
                    if longer {
                        let next = cpu.sets(sets[at + 1..].first_chunk().unwrap());
                        let [a, b, c] = cpu.turned(next).map(|x| cpu.equal_16(now, x));
                        let same = cpu.or(cpu.or(a, b), cpu.or(c, cpu.equal_16(now, next)));
                        now = cpu.or(now, cpu.without(cpu.all(255), same));
                        cpu.store_sets(sets[at..].first_chunk_mut().unwrap(), now);
                    }
                    now
                });
                cpu.set_row_16(near, part, cpu.lowest(all));
            }
        }
    }
}

fn piece_of<T, const N: usize>(list: &mut [T; N], at: usize) -> &mut [T; PIECE] {
    list[at..].first_chunk_mut().unwrap()
}

impl Rows {
    /// Before the first region of a stream
    pub(crate) fn start(&mut self) {}

    /// Finds the matches of a region of the input.
    #[inline(never)]
    pub(crate) fn find(&mut self, cpu: Cpu, input: &[u8], [from, to]: [usize; 2], _base: usize, lists: Spread<'_>) {
        let Spread { short, long } = lists;
        let size = to - from;
        self.start = from.saturating_sub(WINDOW_SIZE);
        let history = from - self.start;
        let bytes = &input[self.start..input.len().min(to + 64)];
        self.bytes[..bytes.len()].copy_from_slice(bytes);
        let all = (history + size + 64 + SHIFT).next_multiple_of(PIECE);
        self.bytes[bytes.len()..(all + 64).min(ALL + 64)].fill(0);
        if !SETS.is_empty() {
            // Strings of one byte
            prof!(hash, for (hash, &byte) in self.hash[..all + 32].iter_mut().zip(&self.bytes) {
                *hash = (byte as u32 + 1).wrapping_mul(FACTOR);
            });
            let mut len = 1;
            for (k, &size) in SETS.iter().enumerate() {
                no_unrolling();
                prof!(hash, self.table.fill(0));
                while len < size {
                    // Behind the last piece, hash values stay those of shorter strings.
                    let by = (size - len).min(len);
                    len += by;
                    for at in (0..all).step_by(PIECE) {
                        no_unrolling();
                        let first = FIRST + at as u32;
                        let hash = self.hash[at..].first_chunk_mut().unwrap();
                        prof!(hash, join_piece(cpu, hash, &mut self.new_entries, first, by));
                        if len < size {
                            continue;
                        }
                        self.sets.copy_within(PIECE..PIECE + LAG, 0);
                        let hash = hash.first_chunk().unwrap();
                        prof!(look_up, look_up_sets(cpu, &mut self.table, hash, &self.new_entries, &mut self.sets));
                        let next = *SETS.get(k + 1).unwrap_or(&(size + 1));
                        for i in 0..next - size {
                            no_unrolling();
                            let from = LAG - 16 * i;
                            let near = self.near[size - 3 + i][at + from..].first_chunk_mut().unwrap();
                            let sets = self.sets[from..].first_chunk_mut().unwrap();
                            prof!(rows_fill, nearest(cpu, sets, near, i > 0));
                        }
                    }
                }
            }
        } else if GROUPS > 0 {
            prof!(hash, for (at, x) in self.list[..all].iter_mut().enumerate() {
                let [a, b] = [self.bytes[at] as u32, self.bytes[at + 1] as u32];
                *x = (a.wrapping_mul(FACTOR).wrapping_add(b).wrapping_mul(FACTOR) as u64) << 32 | at as u64;
            });
            let (mut n, mut len) = (all, 2);
            for number in 0..LISTS {
                no_unrolling();
                #[cfg(feature = "prof")]
                crate::internals::ALIVE[number].fetch_add(n as u64, core::sync::atomic::Ordering::Relaxed);
                let near = &mut self.near[number];
                prof!(rows_fill, near[..all].fill(0xffff));
                let mut more = if number < SHORT { 1 } else { LONGER[number - SHORT] };
                let bytes = self.bytes.first_chunk().unwrap();
                while more > 1 {
                    for x in &mut self.list[..n] {
                        let at = *x as u32 as usize;
                        let hash = ((*x >> 32) as u32).wrapping_add(bytes[(at + len).min(ALL - 1)] as u32).wrapping_mul(FACTOR);
                        *x = (hash as u64) << 32 | at as u64;
                    }
                    (more, len) = (more - 1, len + 1);
                }
                let two = number < [0, 0, 3, 6][GROUPS as usize % 4];
                let refine = if two { refine::<true> } else { refine::<false> };
                n = prof!(look_up, refine(&mut self.list[..n], &mut self.table, near, &mut self.marks, bytes, len));
                len += 1;
            }
        } else {
        prof!(hash, self.hash[..all].fill(0));
        for number in 0..LISTS + 2 {
            no_unrolling();
            let list = number.wrapping_sub(2);
            let is_left_out = is_left_out(list);
            if list < LISTS && !is_left_out {
                prof!(hash, self.table.fill(0));
            }
            if let Some(&by) = LONGER.get(list.wrapping_sub(SHORT)) {
                prof!(hash, join(cpu, &mut self.hash[..all], by));
            }
            for at in (0..all).step_by(PIECE) {
                no_unrolling();
                let first = FIRST + at as u32;
                let hash = piece_of(&mut self.hash, at);
                if number < SHORT + 2 {
                    let bytes = self.bytes[at + number..].first_chunk().unwrap();
                    prof!(hash, lengthen(cpu, hash, &mut self.new_entries, bytes, first));
                } else {
                    for (i, (entry, &hash)) in self.new_entries.iter_mut().zip(&*hash).enumerate() {
                        *entry = hash << PLACE | (first + i as u32);
                    }
                }
                if list < LISTS && !is_left_out {
                    let near = piece_of(&mut self.near[list], at);
                    prof!(look_up, look_up(cpu, &mut self.table, hash, &self.new_entries, &mut self.old_entries, near));
                }
            }
        }
        }
        for (i, short) in short[..size.next_multiple_of(LANES)].as_chunks_mut::<LANES>().0.iter_mut().enumerate() {
            prof!(offsets, make(cpu, &self.near, &mut self.columns, &mut self.tile, short, SHIFT + history + i * LANES));
        }
        // The path finder looks a bit farther than the region goes.
        for (short, long) in short[size..].iter_mut().zip(&mut long[size..]).take(BEHIND) {
            (*short, *long) = ([NONE; 16], 0);
        }
        prof!(longs, self.long(input, [from, size], short, long));
    }

    /// Finds long matches, from the last position to the first one. Each one goes on in front of the position where it was found.
    #[inline(never)]
    fn long(&mut self, input: &[u8], [from, size]: [usize; 2], short: &mut [Symbols], long: &mut [u32]) {
        let (mut offset, mut len, mut last) = (0, 0, 0);
        self.new.fill(0);
        for i in (0..size).rev() {
            no_unrolling();
            let at = from + i;
            let goes_on = len > 0 && at >= offset && input[at] == input[at - offset];
            let mut is_new = len < MIN_MATCH + 16 || len == MAX_MATCH;
            len = if goes_on { (len + 1).min(MAX_MATCH) } else { 0 };
            // No match goes on behind the region.
            let most = (size - i).min(MAX_MATCH);
            if WALK > 0 {
                let place = at - self.start;
                let near = |list: usize, place: usize| self.near[list][place + SHIFT] as usize + 1;
                if goes_on {
                    // It's the longest one here, too, but if it could be longer still, there may be a nearer one.
                    let other = near(SHORT - 1, place);
                    if is_new && len == MAX_MATCH && other < offset && same(input, at, other, most) == MAX_MATCH {
                        offset = other;
                    } else {
                        is_new = false;
                    }
                } else if near(SHORT - 1, place) <= WINDOW_SIZE {
                    let bound = most.min(last.max(MIN_MATCH + 14) + 1);
                    let mut list = LISTS - 1;
                    while near(list, place) > WINDOW_SIZE {
                        no_unrolling();
                        list -= 1;
                    }
                    let (mut by, mut place) = (0, place);
                    for _ in 0..WALK {
                        let step = near(list, place);
                        by += step;
                        if step > WINDOW_SIZE || by > at.min(WINDOW_SIZE) {
                            break;
                        }
                        #[cfg(feature = "prof")]
                        crate::internals::ALIVE[LISTS].fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                        let new = same(input, at, by, most);
                        if new > len {
                            (offset, len, is_new) = (by, new, true);
                        }
                        if len >= bound {
                            break;
                        }
                        place -= step;
                    }
                }
                last = len;
            } else if ONE > 0 {
                let mut list = LISTS - 1;
                while list >= SHORT && self.near[list][at - self.start + SHIFT] as usize >= WINDOW_SIZE {
                    no_unrolling();
                    list -= 1;
                }
                let other = self.near[list][at - self.start + SHIFT] as usize + 1;
                if other <= WINDOW_SIZE && len < MAX_MATCH && other != offset && other <= at {
                    let new = same(input, at, other, most);
                    if new > len || new == len && other < offset {
                        (offset, len, is_new) = (other, new, true);
                    }
                }
            } else {
            for list in SHORT - 1..LISTS {
                let other = self.near[list][at - self.start + SHIFT] as usize + 1;
                if other <= WINDOW_SIZE && len < ENOUGH && other != offset && other <= at {
                    let new = same(input, at, other, most);
                    if new > len || NEARER && new == len && other < offset {
                        (offset, len, is_new) = (other, new, true);
                    }
                }
            }
            }
            long[i] = 0;
            if len >= MIN_MATCH + 16 {
                long[i] = encode(len, offset);
                let symbol = offset_symbol(offset as u32 - 1) as u8;
                short[i] = short[i].map(|other| other.min(symbol));
                self.new[i / 64] |= (is_new as u64) << (i % 64);
            }
        }
    }

    /// The offset - 1 of the match at this position of the input that has this length and symbol
    #[inline(never)]
    pub(crate) fn offset(&self, input: &[u8], at: usize, len: usize, symbol: u32) -> Option<u32> {
        let mut first = len.checked_sub(MIN_MATCH)?;
        while is_left_out(first) {
            first -= 1;
        }
        for list in (first..SHORT).filter(|&list| !is_left_out(list)) {
            let offset = self.near[list][at - self.start + SHIFT] as usize;
            let is_right = offset < WINDOW_SIZE.min(at)
                && offset_symbol(offset as u32) as u32 == symbol
                && same(input, at, offset + 1, len) >= len;
            if is_right {
                return Some(offset as u32);
            }
        }
        None
    }
}
