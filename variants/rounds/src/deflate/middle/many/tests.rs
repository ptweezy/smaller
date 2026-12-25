//! The same tests as for the levels before these, but for all matches of each position
use super::super::super::tests::Random;
use super::super::tests::*;
use super::*;
use std::format;

fn some_effort(r: &mut Random) -> &'static Effort {
    &LEVELS[r.below(LEVELS.len())]
}

/// What each round finds really is a match, with the bytes in front of it.
#[test]
fn candidates_are_matches() {
    let mut many = Many::new().unwrap();
    for seed in 0..if cfg!(miri) { 1 } else { 40 } {
        let mut r = Random::new(seed);
        let len = if cfg!(miri) { 900 } else { lens(&mut r) };
        let (input, effort) = (some_input(&mut r, len), some_effort(&mut r));
        for_all_cpus(|cpu| {
            for_all_chunks(seed, &input, |segment, from| {
                let Many { found, tables, known: [known, _], .. } = &mut *many;
                if from == FRONT {
                    found.start(tables, effort.rounds, len);
                }
                let (input, chunk) = (segment.input, known.chunk(cpu, found, tables, effort.rounds, segment, from, 0));
                for (kept, &(used, _)) in known.kept.iter().zip(effort.rounds) {
                    for i in 0..chunk.end() {
                        let at = chunk.from + i;
                        let (offset, bytes, front) = (kept.offset[i], kept.len[i], kept.front[i]);
                        let place = format!("{at} of {len}, offset {offset} + 1, {seed}");
                        if bytes == 0 {
                            assert_eq!(front, 0, "{place}");
                            continue;
                        }
                        let least = if used > 8 { used.min(16) } else { 3 };
                        assert!((least..=24).contains(&bytes), "{place}, length {bytes}");
                        // What is behind the end is cut off later.
                        let same = |k: isize| {
                            let k = at as isize + k;
                            let copy = k - offset as isize - 1;
                            k as usize >= input.len() || copy >= 0 && input[k as usize] == input[copy as usize]
                        };
                        assert!((0..bytes as isize).all(same), "{place}, length {bytes}");
                        let wrong = (0..8).find(|&k| front >> k & 1 != 0 && !same(k as isize - 8));
                        assert!(wrong.is_none(), "{place}, front {front:08b}");
                        assert_eq!(kept.symbol[i] as usize, offset_symbol(offset as u32), "{place}");
                    }
                }
                chunk.size
            });
        });
    }
}

/// Every step that the path takes, from any position, is a match.
#[test]
fn steps_are_matches() {
    let mut many = Many::new().unwrap();
    for seed in 0..if cfg!(miri) { 1 } else { 40 } {
        let mut r = Random::new(seed);
        let len = if cfg!(miri) { 900 } else { lens(&mut r) };
        let (input, effort) = (some_input(&mut r, len), some_effort(&mut r));
        for_all_cpus(|cpu| {
            let mut r = Random::new(seed);
            for_all_chunks(seed, &input, |segment, from| {
                let Many { found, tables, longs, known: [known, _], path, .. } = &mut *many;
                if from == FRONT {
                    found.start(tables, effort.rounds, len);
                }
                let (input, chunk) = (segment.input, &known.chunk(cpu, found, tables, effort.rounds, segment, from, 0));
                long::find(cpu, longs, found, known, effort.rounds, chunk, input.len() - from);
                let (prices, last) = (some_prices(&mut r), last_lengths(effort));
                literals(cpu, &mut path.literal, found, &prices, chunk);
                path::find(cpu, path, known, &last.0[..last.1], &prices);
                for i in 0..chunk.size {
                    let (end, offset) = path.step(known, i);
                    let place = format!("{from} + {i} to {end}, offset {offset} + 1, of {len}, {seed}");
                    assert!(end == i + 1 || end >= i + 3, "{place}");
                    let end = end.min(input.len() - from);
                    assert!(end == i + 1 || found.is_match(chunk.position, i, end, offset), "{place}");
                }
                chunk.size
            });
        });
    }
}
