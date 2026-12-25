//! Writes the codewords of a list of tokens.
use super::bits::{BitWriter, Tail, Window};
use super::table::Table;
use super::tokens::*;

/// Appends all tokens of a list that has some more words behind its `end`. There has to be room for them.
pub(crate) fn write(
    table: &Table,
    list: &[[u8; 4]],
    end: usize,
    block: &[u8],
    out: &mut BitWriter,
    spare: &mut Window,
) {
    for part in parts(list, end, block) {
        // The longest have 45 bits: 15 + 2 for the length and 15 + 13 for the offset.
        const BATCH: usize = Tail::BITS / 45 / 3 * 3;
        let mut words = part.tokens;
        while words.len() > HEAD {
            let now = &words[..words.len().min(HEAD + BATCH)];
            words = &words[now.len() - HEAD..];
            let state = write_tokens(table, now, out.tail(spare));
            out.advance(state, spare);
        }
        if part.repeats != 0 {
            repeat(table, part.tokens, part.repeats, out, spare);
        }
        for groups in part.literals.chunks(Tail::BITS / (15 * GROUP)) {
            let state = write_literals(table, groups, out.tail(spare));
            out.advance(state, spare);
        }
    }
}

for_all_cpus! {
/// Appends the tokens after the first 4 words, whose number is a multiple of 3. Returns the state of the tail.
#[inline(never)]
fn write_tokens(table: &Table, words: &[[u8; 4]], tail: Tail) -> (u64, u64) {
    let mut tail = tail;
    if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
        // The extra bits get into the highest 16 bits without a shift, of which many of these CPUs can do only two per
        // cycle, by reading what begins 6 bytes before them.
        let bytes = words.as_flattened();
        let (before, tokens) = (bytes[4 * HEAD - 6..].as_chunks::<12>().0, bytes[4 * HEAD..].as_chunks::<12>().0);
        let not_extra = core::hint::black_box(!0 >> 16);
        for (before, tokens) in before.iter().zip(tokens) {
            let extra = |b: &[u8]| u64::from_le_bytes(*b.first_chunk().unwrap()) & !not_extra;
            let entry = |i: usize| table[index(tokens[4 * i..].first_chunk().unwrap())];
            let extra = [extra(before), extra(&before[4..]), extra(&tokens[2..])];
            tail.append_all([entry(0) | extra[0], entry(1) | extra[1], entry(2) | extra[2]]);
        }
    } else {
        for tokens in words[HEAD..].as_chunks::<3>().0 {
            tail.append_all(tokens.map(|token| whole_entry(table, token)));
        }
    }
    tail.state()
}}

for_all_cpus! {
/// Appends groups of literals. Returns the state of the tail.
#[inline(never)]
fn write_literals(table: &Table, groups: &[[u8; GROUP]], tail: Tail) -> (u64, u64) {
    let mut tail = tail;
    for group in groups {
        let (a, b) = group.split_first_chunk().unwrap();
        let (a, b) = (u32::from_le_bytes(*a), u16::from_le_bytes(*b.first_chunk().unwrap()));
        let byte = |i: usize| match i {
            // Shifts are cheaper than six loads, but many x86 CPUs can do only two per cycle.
            _ if cfg!(any(target_arch = "x86_64", target_arch = "x86")) => group[i],
            0..4 => (a >> (8 * i)) as u8,
            _ => (b >> (8 * (i - 4))) as u8,
        };
        tail.append_all(core::array::from_fn::<_, GROUP, _>(|i| table[byte(i) as usize]));
    }
    tail.state()
}}

/// The entry of a token with its extra bits
#[inline(always)]
fn whole_entry(table: &Table, token: [u8; 4]) -> u64 {
    let token = u32::from_le_bytes(token);
    table[(token >> ENTRY) as usize % ENTRIES] | (token as u64) << 48
}

/// Appends the last two tokens some more times.
#[inline(never)]
fn repeat(table: &Table, tokens: &[[u8; 4]], mut times: u32, out: &mut BitWriter, spare: &mut Window) {
    let Some(&[length, offset]) = tokens.last_chunk() else { return };
    let (length, offset) = (whole_entry(table, length), whole_entry(table, offset));
    let word = (length >> (offset & 63) | offset) & !63;
    let bits = length.wrapping_add(offset) & 63;
    // As often as it fits in one word
    let (mut words, mut all, mut n) = (word, bits, 1);
    while all + bits <= Tail::MOST {
        words = words >> bits | word;
        all += bits;
        n += 1;
    }
    while times != 0 {
        let mut tail = out.tail(spare);
        let mut room = Tail::BITS / Tail::MOST as usize;
        while times != 0 && room != 0 {
            let whole = times >= n;
            tail.append(if whole { words } else { word }, if whole { all } else { bits });
            times -= if whole { n } else { 1 };
            room -= 1;
        }
        let state = tail.state();
        out.advance(state, spare);
    }
}
