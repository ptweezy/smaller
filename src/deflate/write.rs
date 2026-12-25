//! Writes the codewords of a list of tokens.
use super::bits::{BitWriter, Tail, Window};
use super::table::Table;
use super::tokens::*;

/// Appends all tokens of a list, for which there has to be room. `block` starts at the position `from` of the input.
pub(crate) fn write(
    table: &Table,
    words: &[[u8; 4]],
    block: &[u8],
    from: usize,
    out: &mut BitWriter,
    spare: &mut Window,
) {
    // The most bits of a token are those of the length, 2 more, and 15 + 13 for the offset.
    const TOKEN: usize = LITERAL + 2 + 15 + 13;
    const LITERAL: usize = LITLEN_LIMIT as usize;
    const { assert!(GROUP * LITERAL <= Tail::MOST as usize) };
    let mut tail = out.tail(spare);
    for (mut tokens, mut literals) in parts(words, block, from) {
        while tokens.len() > HEAD || !literals.is_empty() {
            // Half of a window for each of them
            let count = (tokens.len() - HEAD).min(Tail::BITS / 2 / (TRIPLE * TOKEN) * TRIPLE);
            let (now, now_literals);
            (now, tokens) = (&tokens[..HEAD + count], &tokens[count..]);
            let count =
                if tokens.len() > HEAD { 0 } else { literals.len().min(Tail::BITS / 2 / (GROUP * LITERAL) * GROUP) };
            (now_literals, literals) = literals.split_at(count);
            let bits = (now.len() - HEAD) * TOKEN + count * LITERAL;
            if tail.room() < bits {
                let state = tail.state();
                out.advance(state, spare);
                tail = out.tail(spare);
            }
            write_some(table, now, now_literals, &mut tail);
        }
    }
    let state = tail.state();
    out.advance(state, spare);
}

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn write_avx2(table: &Table, words: &[[u8; 4]], literals: &[u8], to: &mut Tail) { write_groups(table, words, literals, to) }}

/// Appends the tokens after the first words, whose number is a multiple of 3, and then groups of literals.
#[inline(never)]
fn write_some(table: &Table, words: &[[u8; 4]], literals: &[u8], to: &mut Tail) {
    #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
    if let Some(cpu) = crate::cpu::Avx2::get() {
        return write_avx2(cpu, table, words, literals, to);
    }
    if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
        // Tokens one after the other: x86 CPUs without AVX2 are rare, and this takes much less code.
        let mut tail = to.copy();
        for token in &words[HEAD..] {
            let entry = whole_entry(table, *token);
            tail.append(entry, entry);
        }
        let state = tail.state();
        to.set(state);
        write_literals(table, literals, to);
    } else {
        write_groups(table, words, literals, to);
    }
}

#[inline(always)]
fn write_groups(table: &Table, words: &[[u8; 4]], literals: &[u8], to: &mut Tail) {
    let mut tail = to.copy();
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
            tail.append_all([entry(0) | extra[0], entry(1) | extra[1], entry(2) | extra[2]], false);
        }
    } else {
        for tokens in words[HEAD..].as_chunks::<3>().0 {
            tail.append_all(tokens.map(|token| whole_entry(table, token)), false);
        }
    }
    let state = tail.state();
    to.set(state);
    write_literals(table, literals, to);
}

#[inline(always)]
fn write_literals(table: &Table, literals: &[u8], to: &mut Tail) {
    let mut tail = to.copy();
    for group in literals.as_chunks::<GROUP>().0 {
        // Shifts are cheaper than four loads, but many x86 CPUs can do only two per cycle.
        let all = u32::from_le_bytes(*group);
        let byte = |i: usize| {
            if cfg!(any(target_arch = "x86_64", target_arch = "x86")) { group[i] } else { (all >> (8 * i)) as u8 }
        };
        tail.append_all(core::array::from_fn::<_, GROUP, _>(|i| table[byte(i) as usize]), true);
    }
    let state = tail.state();
    to.set(state);
}

/// The entry of a token with its extra bits
#[inline(always)]
pub(super) fn whole_entry(table: &Table, token: [u8; 4]) -> u64 {
    let token = u32::from_le_bytes(token);
    table[(token >> ENTRY) as usize % ENTRIES] | (token as u64) << 48
}
