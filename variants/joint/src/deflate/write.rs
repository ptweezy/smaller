//! Writes the codewords of a list of tokens.
use super::bits::{BitWriter, Tail, join};
use super::table::Table;
use super::tokens::*;
use crate::common::*;

/// Appends all tokens of a list, and the literals of the input that belong to it.
#[inline(never)]
pub(crate) fn write(table: &Table, words: &[[u8; 4]], input: &[u8], out: &mut BitWriter) {
    for part in parts(words, input) {
        #[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
        if let Some(cpu) = crate::cpu::Avx2::get() {
            write_avx2(cpu, table, &part, out);
            continue;
        }
        if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
            // One token after the other: x86 CPUs without AVX2 are rare, and this takes much less code.
            write_each(table, &part.0[HEAD..], out);
            for group in part.1.as_chunks::<GROUP>().0 {
                no_unrolling();
                let (word, bits) = join(group.map(|byte| table[byte as usize]));
                out.append(word & !63 | bits & 63);
            }
        } else {
            write_part(table, &part, out);
        }
    }
}

/// Appends some tokens one after the other.
#[inline(never)]
pub(crate) fn write_each(table: &Table, tokens: &[[u8; 4]], out: &mut BitWriter) {
    for token in tokens {
        no_unrolling();
        out.append(whole_entry(table, *token));
    }
}

/// The words of a part, with the tokens behind its head, and the literals that follow them
type Part<'a> = (&'a [[u8; 4]], &'a [u8]);

#[cfg(all(target_arch = "x86_64", target_feature = "sse2"))]
simd_fn! { Avx2 = "avx2,bmi1,bmi2,lzcnt,popcnt";
fn write_avx2(table: &Table, part: &Part, out: &mut BitWriter) { in_groups(table, part, out) }}
#[inline(never)]
fn write_part(table: &Table, part: &Part, out: &mut BitWriter) {
    in_groups(table, part, out);
}

/// Appends 3 tokens at a time, and then 4 literals at a time.
#[inline(always)]
fn in_groups(table: &Table, part: &Part, out: &mut BitWriter) {
    let not_extra = core::hint::black_box(!0 >> 16);
    let mut words = part.0;
    loop {
        let mut tail = out.tail();
        while let Some(group) = words.first_chunk::<{ HEAD + TRIPLE }>() {
            let tokens: &[_; TRIPLE] = group.last_chunk().unwrap();
            let entries = if cfg!(any(target_arch = "x86_64", target_arch = "x86")) {
                // The extra bits get into the highest 16 bits without a shift, of which many of these CPUs can do only two per
                // cycle, by reading what begins 6 bytes before them.
                let bytes = group.as_flattened();
                let extra = |i: usize| u64::from_le_bytes(*bytes[4 * HEAD - 6 + 4 * i..].first_chunk().unwrap());
                core::array::from_fn(|i| table[index(&tokens[i])] | extra(i) & !not_extra)
            } else {
                tokens.map(|token| whole_entry(table, token))
            };
            let (mut all, mut count) = (join(entries), TRIPLE);
            if unlikely(all.1 as u8 > Tail::MOST as u8) {
                // This also keeps the compiler from using instructions that choose one of two values: the next tokens would have to
                // wait for these.
                no_unrolling();
                (all, count) = ((entries[0], entries[0]), 1);
            }
            if !tail.append(all) {
                break;
            }
            words = &words[count..];
        }
        let state = tail.state();
        out.set(state);
        // One token after the other where the output begins and at the end
        let Some(&[.., token]) = words.first_chunk::<{ HEAD + 1 }>() else { break };
        out.append(whole_entry(table, token));
        words = &words[1..];
    }
    write_literals(table, part.1, out);
}

#[inline(always)]
fn write_literals(table: &Table, mut literals: &[u8], out: &mut BitWriter) {
    const { assert!(GROUP * LITLEN_LIMIT as usize <= Tail::MOST as usize) };
    loop {
        let mut tail = out.tail();
        while let Some(group) = literals.first_chunk::<GROUP>() {
            // Shifts are cheaper than four loads, but many x86 CPUs can do only two per cycle.
            let all = u32::from_le_bytes(*group);
            let byte = |i: usize| {
                if cfg!(any(target_arch = "x86_64", target_arch = "x86")) { group[i] } else { (all >> (8 * i)) as u8 }
            };
            if !tail.append(join(core::array::from_fn::<_, GROUP, _>(|i| table[byte(i) as usize]))) {
                break;
            }
            literals = &literals[GROUP..];
        }
        let state = tail.state();
        out.set(state);
        let Some((&byte, rest)) = literals.split_first() else { break };
        out.append(table[byte as usize]);
        literals = rest;
    }
}

/// The entry of a token with its extra bits
#[inline(always)]
fn whole_entry(table: &Table, token: [u8; 4]) -> u64 {
    let token = u32::from_le_bytes(token);
    table[(token >> ENTRY) as usize % ENTRIES] | (token as u64) << 48
}
