# zmash: design

Status: being built. The [README](../README.md) says what works today. This document is the plan, with the experiments behind it. A decoder in C came first, which is now being moved to Rust (see [The library](#the-library)). All experiments (`lab/`) and that decoder are in the Git history, at commit `4807407`.

zmash is a DEFLATE, zlib and gzip library. The goal is to beat every existing library by a clear margin, in both directions, at every level and size (see [the README](../README.md) for all goals). This document shows where today's best libraries spend their time, what limits them, which ideas should win, and in which order they will be built.

There are three kinds of numbers:

- **Measured**: timed on the machine named, with the output checked by another decoder.
- **Prototype**: measured too, but with an experiment from `lab/` or with the decoder in C, not with the library. Where a number is from the library itself, the text says so.
- **Estimate**: calculated from measured parts. It can be wrong, and several of the earlier estimates were (see [Ideas that lost](#ideas-that-lost)).

## Where zmash would win

"Best other library" includes two open pull requests for libdeflate: [#488](https://github.com/ebiggers/libdeflate/pull/488) for decoding, and [#501](https://github.com/ebiggers/libdeflate/pull/501) for level 1. No release contains them yet. On whole files, nothing else that was measured is faster at the same output size. The tables below also show the released libdeflate.

| Area | Best other library | The library today, on Alder Lake and the M4 | Goal (estimate) |
|---|---|---|---|
| Decoding, whole files | #488, or libdeflate where that has no lanes | 1.6× and 1.4× the speed of the best other one | 1.7× and 1.5×, 1.9× on Zen 5 |
| Decoding, up to 4 KB | libdeflate, at 64 bytes zlib-ng | 1.7× at 64 bytes, 1.2× and 1.3× at 1 KB | 1.5× |
| Compression, 64 bytes | #501 -1 | 1.8× and 2.0× at the same size. A prototype inside the registers reached 2.7× and 3.0×, and 5.1× on Zen 5 | the prototype's speed |
| Compression, 256 bytes and 1 KB | #501 -1 for speed, libdeflate -12 for size | At 256 bytes, level 1 is as fast as #501 -1 on Alder Lake and 1.3× as fast on the M4, at the same size. At 1 KB it is slower (0.57× and 0.75×), with 4% less output. From level 3 on, the output is smaller than that of libdeflate -12, at 7 to 11 times its speed | 1.5× at level 1 |
| Levels 1 to 3 | #501 -1, ISA-L -3, libdeflate -2 | Level 1 is 1.2× and 1.4× as fast as #501 -1, with 1% less output. Levels 2 and 3 are 3.4× to 3.9× as fast as the best other one | 1.5× at level 1 |
| Levels 4 to 8 | libdeflate -7 to -10 | 3.6× to 14× | the same with less code |
| High levels | libdeflate -10 to -12 | none: level 9 makes the smallest output, but it is slower than these | 2× |
| Smallest output | ECT -9, 0.6 to 0.9 MB/s | none | ECT's size, several times faster |
| CRC-32, 512 KB | libdeflate, 84 GB/s on Zen 5 | the best known methods. A prototype for AVX-512 that reached 126 GB/s isn't in it yet | 1.5× on Zen 5, a tie elsewhere |
| Adler-32, 64 KB | libdeflate, 252 GB/s on Zen 5 | the best known methods | a tie |

"The best other one" is the fastest library whose output is at least as small. In short: decoding and the levels from 2 to 8 win clearly on these machines. Not good enough yet are level 1 with inputs of 1 KB, level 1 on ARM servers (Neoverse N2 and V3), which is only 4 to 10% faster than #501 there, files of very long matches at level 1, with which other libraries can be faster (see [section 5](#5-long-matches-one-finder-for-all-levels)), and CPUs without AVX2 or NEON, where the lead is smaller. A level that is nearly as small as level 9 and much faster is missing. And the library is larger than it should be (see [The library](#the-library)).

## What was measured

**Machines**

| | CPU | SIMD | Clock |
|---|---|---|---|
| Zen 5 | Ryzen 7 9800X3D | AVX-512 | 5.2 GHz |
| Alder Lake | Core i5-12400T | AVX2 | 4.2 GHz |
| M4 | Apple M4 | NEON | 4.5 GHz |

**Other libraries**, each at its newest commit when the measurements were made ([bench/setup.sh](../bench/setup.sh) lists them), and built for the CPU at hand (`-march=native`) with gcc or clang, whichever was faster: libdeflate, ISA-L, zlib-ng, zlib-rs, zlib, Cloudflare zlib, Chromium zlib, miniz_oxide, libslz, Intel QPL (software path), 7-Zip, Zopfli and ECT. Also tested: miniz, zultra, klauspost/compress, Wuffs, zune-inflate, fdeflate, dougallj's zlib, AOCL-Compression, Apple's zlib and libcompression, crc32fast, simd-adler32 and crc-fast.

**Data**: the Silesia files, 20 other kinds (JSON, CSV, logs, HTML, DNA, base64, executables, already compressed data and so on), and pieces of 64 bytes to 64 KB. "Whole files" below means 1 MiB from the middle of each of the 12 Silesia files. Speeds are total bytes divided by total time, so slow files count most.

**Limits of the numbers**
- QPL only supports a 4 KB window, so it can't read normal streams of whole files.
- Other programs used about 3.5% of one core on the Zen 5 machine.
- Tables with a prototype come from runs of their own, in which the prototype and the other libraries took turns. That is why a library can have two slightly different numbers.
- The AVX-512 prototypes only ran on Zen 5. No Intel server was tested.

## Where today's best libraries stand

**Compression, whole files** (measured, MB/s). None of the others is faster than these at the same or a smaller size, with one exception: ECT beats Zopfli, which is listed because many people know it. libslz is up to 11% faster than #501, but its output is 32% bigger.

| | Ratio | Zen 5 | Alder Lake | M4 |
|---|---|---|---|---|
| libdeflate + #501, level 1 | 2.490 | 910 | 682 | 830 |
| ISA-L, level 2 | 2.503 | 843 | 635 | slower than #501 |
| ISA-L, level 3 | 2.537 | 546 | 319 | slower than libdeflate |
| libdeflate, level 1 | 2.585 | 333 | 246 | 327 |
| libdeflate, level 2 | 2.677 | 247 | 184 | 252 |
| libdeflate, level 6 | 2.813 | 169 | 123 | 165 |
| libdeflate, level 9 | 2.844 | 85 | 63 | 76 |
| libdeflate, level 10 | 2.928 | 25 | 18 | 25 |
| libdeflate, level 12 | 2.934 | 16 | 11 | 16 |
| ECT, level 5 | 2.938 | 6.7 | 4.7 | 5.7 |
| Zopfli, 15 iterations | 2.940 | 0.49 | 0.37 | 0.54 |
| ECT, level 9 | 2.943 | 0.92 | 0.62 | 0.75 |

There are two cliffs: speed drops to a third right after level 1, and to a third again between levels 9 and 10. Those are the best places to attack.

**Decoding zlib -6 streams** (measured, MB/s)

| | Zen 5 | Alder Lake | M4 |
|---|---|---|---|
| libdeflate + #488 | 1626 | 1123 | 2037 |
| libdeflate | 1394 | 1122 | 1423 |
| ISA-L | 1313 | 975 | 417 |

#488 switches its lanes off on Alder Lake, so there it equals libdeflate. When streaming in 4 KB pieces, ISA-L leads on x86 (1239 MB/s on Zen 5), and zlib-ng on the M4 (866 MB/s).

**Small inputs** (measured, MB/s, Zen 5)

| | 64 B | 256 B | 1 KB | 4 KB |
|---|---|---|---|---|
| Compression, #501 -1 | 152 | 198 | 387 | 641 |
| Decoding, libdeflate | 314 | 293 | 440 | 721 |
| Decoding, zlib-ng | 328 | 274 | 375 | 657 |

libslz compresses 256 bytes to 1 KB about twice as fast as #501, but its output is 14 to 26% bigger.

## Where the time goes

Profiles are from Alder Lake, where hardware counters are available, on four of the files (`dickens`, `mozilla`, `samba`, `x-ray`).

| | Main cost | Instructions per cycle | Cycles between mispredictions |
|---|---|---|---|
| libdeflate decoding | 89% main loop, 2% building tables | 2.3 | 65 |
| ISA-L decoding | 80% main loop and copies, 4% headers | 2.7 | 73 |
| #501 level 1 | 87% finding matches, 11% writing | 2.5 | 93 |
| ISA-L level 1 | at least 64% finding matches, 16% writing | 2.7 | 104 |
| libdeflate -6 | 89% searching | 2.9 | 66 |
| libdeflate -9 | 95% searching | 3.3 | 103 |
| libdeflate -10 | 70% binary trees, 26% choosing the best path | 2.3 | 60 |
| libdeflate -12 | 52% binary trees, 44% choosing the best path | 2.6 | 67 |

Small inputs are different. Decoding 64 bytes spends 45% of the time building tables, and 1 KB still 23%. Compressing 1 KB spends 44% on building Huffman codes and the block header.

## What the limits are

These CPUs can run 6 or more instructions per cycle. The best libraries reach 2 to 3, for three reasons:

1. **One thing at a time.** A Huffman decoder must finish one symbol to know where the next one starts. That takes 17 to 20 cycles per symbol, whatever else the CPU could do meanwhile. With several known starting points at once, it takes 3.1 to 4.5 cycles, so finding the symbols could be four to five times as fast. Writing the output comes on top.
2. **Unpredictable branches.** One misprediction every 60 to 100 cycles costs roughly a fifth of the time.
3. **Work per byte.** Once waiting and mispredictions are gone, only the number of instructions counts. This was the main lesson of the experiments: running several searches side by side made the CPU busy, but it executed twice as many instructions and lost.

CRC-32 has a different limit: the carry-less multiplier. Every fast library reaches the same 82 to 84 GB/s on Zen 5, exactly 16 bytes per cycle.

## The ideas

### 1. Decoding: several lanes per block, then several blocks

Lanes start at guessed bit positions in one block. DEFLATE decoders that start in the wrong place fall into step with the right one after 8 to 15 symbols on average (99% within 66, or 117 on `samba`, measured). Each lane only finds symbols and records them. The lanes are then joined where they meet, and the records are replayed to write the output.

#488 already works this way, in short rounds, with 5 lanes on x86 and 6 on the M4. The prototype estimates how long the block is and gives every lane one long stretch of it. Less work is repeated where lanes meet, and more lanes pay off: 7 on Zen 5 and the M4, 8 on Alder Lake.

| GB/s | Zen 5 | Alder Lake | M4 |
|---|---|---|---|
| Prototype | 1.75 | 1.45 | 2.14 |
| Best other library, measured beside it | 1.62 | 1.12 | 2.11 |

The prototype left out reading block headers and building tables. In libdeflate and ISA-L, these take 2 to 4% of the time on whole files, but about 10% with this design's larger tables. The complete decoder in C that followed has all of that, and faster kernels:

| GB/s | Zen 5 | Alder Lake | M4 |
|---|---|---|---|
| Decoder in C | 2.39 | 1.58 | 2.57 |
| libdeflate + #488 | 1.66 | 1.13 | 2.34 |
| libdeflate | 1.41 | 1.13 | 1.64 |

It still lost to #488 on two of the 12 files on Alder Lake (`nci` and `xml`), and on three on the M4 (those and `mr`).

**Block ends.** In the prototype, 10 to 17% of the lanes' steps were wasted (30% on `samba`, 42% on `xml`), partly because no lane knew where the block ends. The decoder in C looks for the end-of-block code followed by a valid block header, with SIMD. The library doesn't have to search. The end comes up once in a block, so a code of n bits for it says that there are about 2ⁿ symbols. That, and how many the last two blocks had, tells the lanes how far to go, and the first one that comes to the end stops those behind it.

**In the library**, ten lanes run side by side, on 64-bit ARM and on x86-64 CPUs with AVX2. One step takes up to three literals, or a literal and a match, and has no branch. A lane that comes to something that the tables can't resolve stays there until the batch of steps is over. That is mostly the offset code of a rare distance, about once in 400 steps. On average of 25 files, 87% of the steps are useful. In 7%, a lane waits for the end of the batch, in 3% it has nothing to do, and 3% are for nothing: where two lanes meet, and behind the end of a block. So lanes that go on into the next block, as planned before, could save at most 2% of the time, and aren't worth their code.

| | Zen 5 | Alder Lake | M4 | M1 |
|---|---|---|---|---|
| Cycles per step, of all lanes together | 2.9 | 3.2 | 2.5 | 2.5 |

**Writing the output.** A lane doesn't know where its output goes. So for each step, it only leaves a record: what the tables say, and the bits of the offset. When it is clear which records are part of the block, SIMD instructions find out for 8 or 16 of them at once where their output goes and where their matches come from, so that no record has to wait for the one before. Then each one does the same, needed or not: it writes four bytes for its literals, and copies 16, 32 or 64 bytes for its match. How many is chosen for a whole group of records, or for the whole block if its codes say that longer matches are frequent, because the CPU couldn't guess it. On average of 20 files, this takes 1,013 cycles per KB of output on Alder Lake, and 594 on the M4. Only the loop of the lanes on x86-64 is in assembly. Everything else in the decoder is safe code, on top of small wrappers for SIMD loads and stores.

### 2. Tiny inputs: compress inside the registers

Up to 64 bytes fit in one to four registers, depending on the CPU. The prototype compares the block with all its shifted copies at once, so it needs no hash table at all, and then writes static Huffman codes.

| 64 bytes, MB/s | Prototype | #501 | ISA-L | libdeflate |
|---|---|---|---|---|
| Zen 5, AVX-512 | 717 | 140 | 52 | 28 |
| Zen 5, AVX2 version | 522 | 140 | 52 | 28 |
| Alder Lake | 274 | 101 | 38 | 15 |
| M4 | 476 | 157 | 51 | 14 |

Its output is within 0.2% of #501's size. At 32 bytes, libdeflate and #501 store the data uncompressed, which is faster, but the result is 25% bigger.

**In the library**, inputs of up to 1 to 4 KB, depending on the level, have a match finder of their own, on all CPUs and without AVX-512. There, everything that has to be done once per input costs as much as the data itself, and branches are hardly ever predicted. So nothing is cleared that isn't used, and the finder works in stages, with a dynamic program over all matches. Blocks with only a few literals and matches are written with static codes right from the list of matches, without counting symbols first.

| Ratio: MB/s on Alder Lake, M4 | 64 bytes | 256 bytes | 1 KB | 4 KB |
|---|---|---|---|---|
| **Level 1** | 1.17: 225, 306 | 1.50: 169, 272 | 1.92: 184, 287 | 2.05: 494, 759 |
| **Level 3** | 1.17: 221, 309 | 1.55: 115, 192 | 1.94: 176, 278 | 2.17: 401, 628 |
| **Level 8** | 1.17: 223, 306 | 1.55: 113, 193 | 1.94: 177, 279 | 2.24: 131, 170 |
| libslz | 1.12: 65, 88 | 1.32: 220, 282 | 1.45: 523, 641 | 1.55: 772, 929 |
| #501, level 1 | 1.17: 122, 154 | 1.50: 165, 204 | 1.84: 322, 383 | 2.09: 515, 597 |
| libdeflate, level 6 | 1.17: 16, 15 | 1.52: 47, 46 | 1.90: 96, 113 | 2.22: 128, 174 |
| libdeflate, level 12 | 1.17: 6, 6 | 1.53: 15, 18 | 1.92: 21, 29 | 2.26: 17, 25 |

### 3. Fast levels: a pipeline of SIMD passes

Other compressors handle one position at a time: look up, compare, decide, write. What comes next depends on what they have just found, so the CPU guesses wrong about once per match, and that takes longer than the work itself. zmash runs each of those steps over a whole batch of 16 KB before the next one starts, and hardly any branch depends on the data:

1. **Look up** one position out of 3, one out of 2, or all of them, which makes three levels. Of 2 or 3 positions, it is the one whose next 4 bytes are the largest number. Equal text mostly has that in the same place, so matches are still found. An entry of the hash table has the position and 10 bits of what is there, so wrong candidates drop out without a look at the input. Of hits in a row with the same offset, only the first one counts.
2. **Compare** 7 bytes in front of each hit, and 24 from there on.
3. **Choose** with a small dynamic program over the hits. It keeps the best three ways up to each one. Costs fit in 8 bits, so it works on 32 parts of the list at once. A match costs as much as 2.8 to 3.6 literals, depending on its offset, and more in data such as DNA, where literals have short codes.
4. **Follow** the chosen matches to their real ends, and hand them to the block encoder.

After a batch with long matches, only one position out of 3 is looked up in the next one, at every level. That makes the search faster there, and hardly changes the output. Batches of less than 8 KB, such as short messages, neither get this nor decide about it. (Looking at bytes that are further apart in such batches makes `xml` a tenth smaller. But what the table has from before then doesn't fit, so data that only repeats far away, or with small changes, got up to nine times as large.)

The same passes run with NEON, with small differences: 11 and 20 bytes are compared, and the 3rd and 4th byte decide which position of a group it is. There, the first pass works on ten groups of 8 positions at once, each in another of its five parts, so that an ARM server's CPU always has something to do while it waits for a result. With AVX2, on GitHub's machines, all 12 files:

| | Ratio | Zen 3, MB/s | Granite Rapids, MB/s |
|---|---|---|---|
| zlib-ng -1 | 2.429 | 235 | 252 |
| ISA-L -1 | 2.450 | 477 | 635 |
| #501 -1 | 2.490 | 513 | 630 |
| ISA-L -2 | 2.503 | 463 | 597 |
| **One position out of 3** | 2.507 | 570 | 786 |
| ISA-L -3 | 2.533 to 2.537 | 206 | 420 |
| libdeflate -1 | 2.585 | 211 | 230 |
| **One out of 2** | 2.600 | 517 | 706 |
| **All** | 2.667 | 405 | 555 |
| libdeflate -2 | 2.677 | 146 | 177 |

It wins most on text and executables (`dickens` 1.4 to 1.6 times the speed of #501, `ooffice` 1.25 to 1.45 times). Files that consist of long matches have [another finder](#5-long-matches-one-finder-for-all-levels). About half of the time goes into the block encoder, and two thirds for data with few matches.

### 4. Middle and high levels: one candidate for each position, and the cheapest way through all of them

Hash chains and binary trees jump around in memory, and the CPU guesses wrong at many of the steps. The first plan was to sort all positions of a block by the hash of their next 4 bytes, so that the earlier candidates of a position are its neighbours in memory (see [Ideas that lost](#ideas-that-lost)). What came out of those experiments is simpler, and faster by far. It has the same structure as the fast levels, a chunk of 8 KB goes through one stage after the other, but no position is left out:

1. **Look up** every position in a table that knows where the same 3 bytes were last, then in one for 5 bytes, and so on. Each length is a round. Only 8 bytes in both directions are compared, and the position keeps the longest of its matches.
2. **Long matches** are mostly found at many positions next to each other. Their ends are looked up once for all of them.
3. **Prices.** What a literal or an offset costs is known from the blocks before.
4. **Choose** the cheapest way to write the chunk, from back to front. The chunk is cut into 32 parts of 256 positions, and all parts do the same steps at the same time. Each position takes the same few SIMD instructions and no branch. That works because gains and losses compared to the average fit in 8 bits.

One candidate for each position is enough, because a match can also end earlier, or begin earlier if the bytes in front of it fit, too. The levels differ only in the rounds: level 4 has one, for 3 bytes, and level 8 has four, for 3, 5, 7 and 18 bytes. In texts, a literal takes about 5 bits, and a match of 3 bytes hardly saves anything. There, a look-up for 4 or 5 bytes finds better candidates. So levels 4 to 6 look for one or two bytes more where literals are cheap, which makes the output of level 4 2.4% smaller. For the first chunk, the number of different bytes in a sample says what a literal costs.

Tables of numbers look like texts at first, because most of their bytes are the same few. But they consist of matches of 3 bytes, and once these are found, the literals that are left are expensive. So at the start, and wherever the block encoder finds that the data has changed, there is one more look-up for the next 16 KB, for strings of 3 bytes. That makes such tables up to 40% smaller in pieces of 4 KB, and 5 to 14% in whole files. In other data, it hardly ever happens.

CPUs without AVX2 or NEON go through the same stages with ordinary instructions, one position after the other. A position's best way to the end is one 64-bit number: its cost on top, then where its match comes from, then how long that is. So the better way is the smaller number, and one byte more at the start of a match is an addition. The choice still has to wait for the position behind it, so it goes through two parts of the text at once.

| | Ratio | Alder Lake, MB/s | M4, MB/s |
|---|---|---|---|
| libdeflate, level 5 | 2.782 | 137 | 204 |
| libdeflate, level 7 | 2.827 | 101 | 141 |
| **Level 4** | 2.831 | 307 | 434 |
| **Level 5** | 2.843 | 250 | 351 |
| libdeflate, level 9 | 2.844 | 60 | 81 |
| **Level 6** | 2.862 | 240 | 325 |
| **Level 7** | 2.870 | 198 | 260 |
| **Level 8** | 2.883 | 146 | 196 |
| libdeflate, level 10 | 2.928 | 17 | 27 |

These are speeds for all files together. File by file, every level from 4 to 8 is 1.3 to 17 times as fast as the fastest other library whose output is at least as small, with one exception: at level 8, `xml` is a tie with libdeflate's level 8. Files like that one have a finder of their own, which the next section is about.

**Level 9** only has to be small. It works on up to 1 MB at a time:

1. **Every match that could be useful.** There is a binary tree for each hash of 3 bytes. On the way down to where a position belongs, it meets the nearest match of every length. That is done once.
2. **The cheapest way**, from back to front, if every symbol has a certain price. This time, all lengths up to the longest one are tried for each position. That is done 8 times. The prices are those of the symbols on the way before, which soon fit each other.
3. **Blocks** are made from pieces of 512 bytes, by joining neighbours as long as that makes the output smaller. Each block has prices of its own. The ends of blocks are found on the way, too: near the end of a block, a position has two costs, one for each side, and the next pass looks a quarter of a block farther in both directions.
4. **Codes that take less space.** What a code itself takes is a price, too. For each block of the last passes, a dynamic program finds lengths of codewords that make the header smaller by more than they make the data larger.

Where prices start makes a difference. If some lengths are cheaper than their neighbours, then most matches can be cut so that they have one of these, and fewer lengths need codewords. This saves 0.3% in English text. And where a block would be smaller with literals only, it starts again from there, because otherwise matches would stay common in random digits, for example, just because literals are dear.

The ratio is 2.944. Among other libraries, the smallest outputs are 2.943 (ECT, level 9) and 2.940 (Zopfli). Every level up to 8 is much faster because it knows only a few matches for each position. A simulation says what more of them bring: matches of 11 different lengths up to 32 bytes give a ratio of 2.912 after one pass, and 25 lengths up to 258 bytes give 2.937 after six.

### 5. Long matches: one finder for all levels

In tables, XML, disk images and screenshots, most bytes can be in matches of some hundred bytes. Methods that do the same work for each position waste most of it there. So there is one more finder. It only looks something up between matches, and at the end of each one, and its time depends on the number of matches, not on the number of bytes:

1. **Between matches**, it takes the last place with the same 16 bytes, or else the one with the same 5 bytes, and follows the match in both directions.
2. **At the end of a match**, 4 positions, or 16 at level 8, are looked up for a match that goes on farther. There, it tries as many earlier places as the number of the level says. What the new match covers is dropped, and the one before ends earlier.
3. **Inside of a match**, only one position out of 32 at level 1 to one out of 4 at levels 7 and 8 gets into the tables, and none is looked up.

Large offsets are only good if they save something. Where a match repeats a few bytes, a better one may not come from more than 1024 times as far away, or a bitmap would take nearly three times as many bytes. And in a run of the same byte, the last byte is the best place to copy from.

The block encoder decides which finder is at work. It knows how many bytes a literal or a match stands for on average. From 22 on, or from 50 at level 1, where the other finder is faster, the one for long matches does the same piece of 16 KB again and goes on from there. When it's less than three quarters of that, the other one gets its work back, and level 1 asks for twice as much the next time. Ordinary files don't notice any of this: they take the same time, and their output is the same.

| 1 MB of each on the M4: bytes, MB/s | Level 4 without it | Level 4 | Level 2 | The fastest other library with less output than level 4 |
|---|---|---|---|---|
| A bitmap | 6166, 707 | 2261, 2933 | 2266, 4245 | zlib -9: 2171, 307 |
| A disk image | 9924, 469 | 9323, 1933 | 9323, 2428 | zlib -9: 8923, 228 |
| Runs of bytes | 6889, 400 | 4768, 2469 | 4757, 3341 | #501 -5: 4695, 431 |
| A table in HTML | 29994, 359 | 24682, 952 | 27317, 1216 | #501 -8: 22551, 476 |
| A screenshot | 18063, 552 | 17802, 1064 | 18100, 1365 | #501 -8: 16088, 284 |
| The same, prepared for PNG | 20299, 338 | 21072, 1093 | 21086, 1368 | zlib-ng -5: 20820, 1642 |
| `xml` | 44043, 305 | 40949, 650 | 42541, 778 | zlib-ng -7: 39656, 404 |

### 6. CRC-32: add instead of multiply

The CRC-32 polynomial has a multiple with only five terms, which other libraries already use to replace multiplications with XORs. Its 64th power is also a multiple, and there all distances are whole 64-byte blocks. Folding then needs no shifting at all, only loads and XORs. Running it beside the usual multiplications uses both parts of the CPU at once.

| 512 KB, GB/s | Zen 5 | Alder Lake | M4 |
|---|---|---|---|
| Both methods together (prototype) | 126 | not tested | not tested |
| XORs only (prototype) | 108 | 38 | 37 |
| libdeflate | 84 | 67 | 95 |

On the M4, crc-fast and crc32fast are faster than libdeflate on long inputs: 117, 105 and 81 GB/s at 1 MB, in the run with all libraries.

The new method only pays off from about 128 KB, because the last 19 KB must be processed the normal way. Shorter inputs use the best known methods, which would be a tie.

### 7. Smaller ideas

- Decide between stored, static and dynamic blocks before building codes, not after.
- Compute checksums on chunks that are still in the cache.
- End AVX2 functions with `vzeroupper`.

## Ideas that lost

| Idea | Result (measured, Zen 5 unless noted) |
|---|---|
| Level 1 with 4 parallel lanes | `dickens`: 420 against 490 MB/s for #501 on Alder Lake. Mispredictions gone, but 34 instructions per byte instead of 15 |
| The pipeline without SIMD lists | `dickens`: 301 against 479 MB/s for #501 on Alder Lake, 420 against 641 on the M4 |
| Middle levels with parallel lanes and a shared index | 152 MB/s, bigger output than libdeflate -2 at 247 MB/s |
| The fast levels as 32 walks from match to match at once | 8% slower than the pipeline at the same size (Zen 3) |
| Looking up bytes with gaps everywhere, not only after long matches | 2 to 9% larger output |
| The pipeline with four candidates per position | 510 MB/s at ratio 2.557. Fine as a level, but no answer to libdeflate -2 |
| Long matches taken out first, and the text that is left for the finder of the level | `xml` 51,648 bytes at level 8, a table in HTML 35,062. The finder for long matches makes 39,634 and 23,584 of them |
| A look at the next one to four positions between long matches, in case that something better begins there | 0.3 to 0.5% smaller output |
| Sorted index as a drop-in for hash chains | 95 against 169 MB/s at level 6, same size |
| All positions of a block sorted by the hash of their next 4 bytes, 16 candidates each | 50 MB/s at ratio 2.879, and 37 MB/s at 2.897 with 4 passes, between libdeflate -9 (84 MB/s at 2.844) and -10 (25 at 2.928). The middle levels are three times as fast at the first of these sizes |
| One hash table per match length, one position after the other | Matches level 10's size, slower than level 10. The middle levels do the same with SIMD instructions, for many positions at once |
| Decoder lanes with AVX-512 gathers | 1.73 GB/s, no better than plain lanes. Each step is cheaper, but only 35 to 78% of them are useful |

Two of them, the hash tables per match length and the AVX-512 gathers, were timed without reserving the machine, so those speeds are rough.

## The library

This is the plan. The [README](../README.md) says what exists today.

- **Language**: Rust, without dependencies and without its standard library. It needs Rust 1.100 or newer, because recent versions can do more without unsafe code. A thin layer (`capi/`) makes a C library out of it.
- **Unsafe code** is denied by default. Most code gets by without it at no cost: arrays of a fixed size with an index that can't be too large, one check in front of a loop instead of one inside, and small wrappers for SIMD loads and stores. What remains is in a few small modules with safe interfaces. [The results](../RESULTS.md) count it, for this library and for others.
- **CPU support**: every solution should work on as many CPUs as possible. So each part gets a good version in plain code for all of them first, including 32-bit and big-endian ones, then SIMD versions for the instructions that most CPUs have (AVX2, NEON), and AVX-512 last. The best one is chosen at run time.
- **Binary size** isn't the primary goal, but a priority. With everything in it, the library has to stay smaller than libdeflate, ISA-L and zlib, the libraries that are most like it, and it may only grow where that clearly pays off in speed or output size. Ubuntu 26.04 has two sets of packages for x86-64. In the one for newer CPUs, libdeflate has 73 KB of code and read-only data and zlib 96 KB, and in the usual one 79 KB and 94 KB. On 64-bit ARM, it's 61 KB and 88 KB. libdeflate's own default build has 78 to 80 KB and 62 to 64 KB, depending on the compiler, and ISA-L's DEFLATE part alone has about 200 KB. So the limit for all levels together is 72 KB on x86-64 and 60 KB on 64-bit ARM. That isn't less than every build of those libraries: if a compiler makes everything as small as possible (`-Os`), libdeflate has 63 KB and zlib 58 KB on x86-64, and the older libdeflate in Ubuntu 24.04 has 62 KB. Today, zmash has 76 KB and 58 KB. Decompression in pieces and the highest levels are still to come, so all parts are being made smaller. The compiler gets settings that keep it from making copies of loops and larger functions (`.cargo/config.toml`). Without them, the library would have 88 KB and 69 KB, and nothing would be faster by more than a few percent.
- **API**: compression and decompression in one go, like libdeflate, and both in pieces ([compression](#compression-in-pieces), [decompression](#decompression-in-pieces)). A zlib-compatible layer can come last.
- **Levels**: 0 stored, 1 to 3 the pipeline (section 3), 4 to 8 the cheapest way through one candidate for each position (section 4), and above that the smallest output. Data with long matches has the same finder at all of them (section 5). Levels 4 to 8 make the same output with AVX2 and with NEON. At the others, the output depends on the CPU, because each CPU gets the method that suits it best.
- **Safety**: the decoder never reads or writes outside its buffers, for any input. Compression output never exceeds a bound known in advance.

## Compression in pieces

There is only one encoder here, too. A match finder gets a segment: a slice, and the place in it where the new bytes begin. It compresses all of them into complete blocks, and can refer to the 32 KB in front of them. Compression in one go is a single segment with everything in it. So pieces cost nothing there, and a stream that ends before its first segment is full gives the same output as in one go.

**Input** waits behind the last 32 KB of the stream until there are 128 KB, or until the caller wants a flush. Then all of that is compressed as one segment, which ends with a whole block. So the match finders and the block encoder never have to stop half way, and nothing they do has to be kept for the next call except what they know about the last 32 KB. The price is 0.15 to 0.2% of size at levels 1 to 3 and 0.05 to 0.1% above that (all 12 files of Silesia), because the block encoder can't join what comes before the end of a segment with what comes after it, and because the fast levels find less at the start of one. With segments of 64 KB, it would be about twice as much, and with 256 KB half of it. A single file can lose up to 1.3% (`osdb` at level 3). The tables of the match finders have positions in the stream, modulo 64 KB, so they are still right when the last 32 KB move to the front of the buffer. A preset dictionary is a history that is there from the start: with the first segment, the match finder goes through it, too, and nothing of it is encoded.

**Output** goes right to the caller if there is enough room for the worst case. Otherwise, it goes into a buffer of its own, from which the caller gets it in as many pieces as it takes, or reads it where it is. Only the bits of an incomplete byte have to go on in the next segment.

**A flush** ends the segment, and puts an empty stored block behind it, like zlib. So everything so far comes out in whole bytes. After a full flush, the next segment has no history.

**Short messages** with a flush after each are common, and there, what has to be done once per segment takes more time than the data. So a block with only a few literals and matches gets the static codes without a look at others, which are hardly ever smaller there. No table is cleared and no window is copied for a segment, and the history only moves when there is twice as much as needed. The match finder for small inputs has the smallest fixed costs. For messages of up to 256 bytes, it takes 4 to 14 times fewer instructions than the middle levels, and its output is about as small. Compared to the fast levels, messages get 6 to 21% smaller, with 1.2 to 2 times as many instructions. So it takes over a stream when five segments in a row have at most 256 new bytes, or when the stream begins with such a segment, and it keeps the stream until a segment has more than 4 KB. The finder that takes over first has to go through the end of the history, up to 32 KB. So each time that the other one gets the stream back, twice as many short segments are needed for the next change. With a single limit for both, messages of 20 to 2000 bytes would take 1.7 times as many instructions at the middle levels as without all this. With these rules, they take less than half as many.

**Memory** comes when it is first needed, all of it as zeros, and what nobody writes to takes no room in the system. A stream of up to 14 KB waits in 16 KB, any other one in 162 KB, of which one with flushes hardly ever uses more than 98. If the caller always has enough room for the output, there is no buffer for it. The tables of the static codes, 32 KB, serve all contexts. They come with the first one that needs them, and stay until the program ends. The match finder for small inputs has 0.1 MB, those of the fast levels up to 0.5 MB, and that of the middle levels 0.9 MB. The one for long matches has 0.2 MB, which only data like that needs. The block encoder needs 94 KB, and a list of tokens with 17 KB and 4 bytes for each byte of the largest segment so far, but not more than 272 KB. Blocks that get the static codes right away only need the list. So with short messages, a stream takes 140 to 390 KB. With large pieces, it's 1.1 MB at levels 1 to 3, and 1.6 MB from level 4 on.

## Decompression in pieces

There is only one decoder. It can stop in front of a header, a symbol or the checksum, and inside of a stored block, and go on from there later. What it has to remember then is the place, the tables of the block, and the few bytes of input that it couldn't use yet. Decompression in one go is the same with everything in view, so that the end of the input is an error and no reason to wait.

**Output** goes into a window. It has the 32 KB that matches can go back to, and room for 64 KB more behind them, so no match is ever cut, and the loops don't notice where the caller's pieces end. When the room is used up, the last 32 KB move to the front. The caller gets a copy of what is new, or reads it right there. For the single loop, more room than that gains next to nothing (measured, MB/s, with input and output in pieces of the same size):

| Room behind the 32 KB | 16 KB | 32 KB | 48 KB | 64 KB | 128 KB |
|---|---:|---:|---:|---:|---:|
| Neoverse N2, pieces of 4 KB | 899 | 921 | 924 | 928 | 929 |
| Neoverse N2, pieces of 64 KB | 926 | 950 | 952 | 952 | 954 |
| Xeon Platinum 8573C, pieces of 4 KB | 803 | 816 | 825 | 823 | 827 |
| Xeon Platinum 8573C, pieces of 64 KB | 825 | 836 | 841 | 839 | 846 |
| Alder Lake, pieces of 4 KB | | 907 | | 917 | 922 |
| Alder Lake, pieces of 64 KB | | 963 | | 971 | 977 |

If a buffer of the caller's has much more room than the 32 KB, the decoder writes the rest straight into it. It also does that at the start of a stream, because a stream that ends there doesn't need any window. Many programs use a new decompressor for every small stream, so the first window has only 3 KB, and the large one comes when that is full.

**Input.** Whoever sends messages waits for the answer, so everything that a piece allows comes out right away. The fast loops load 8 bytes or more at a time and would have to stop well before the end of a piece. So its last bytes are copied, with zeros behind them, and the loops go on into those. As soon as they are past the end, they take back the last round, and the literals in it that are still there as a whole are decoded one by one. What is left, at most a part of a symbol or of a header, waits for the next piece. Only as much of that as it takes to complete it is copied behind it, and everything else is decoded where it is.

**Tables.** Entries with two symbols pay off from about 1 KB of input on. With small pieces, nobody knows how much of a block is still to come, so the size of the last block says which tables to build. If a block turns out to be larger, it gets the other ones when the next piece comes.

**Lanes.** Each time the decoder starts or goes on with a large block, one function decides whether it does so in lanes (`Parallel::block`). They need at least 1.5 KB of input in front of them (6 KB on 64-bit ARM servers, where the single loop is better), room for 1 KB of output, and a stream that looks long enough to pay for their memory. In small pieces, the single loop does everything, and in larger ones, the lanes do more and more: on the M4, pieces of 1 KB are decoded at 1.3 GB/s, 4 KB at 2.2, 64 KB at 2.6 and 1 MB at 3.3, like a whole stream. What the lanes have learned about the stream is part of its state. A round only takes as much input as there probably is room for. If its output doesn't fit after all, the rest of its records is dropped, and the next round starts there. So no records have to wait between two calls. As soon as a stream uses the lanes, which have a lot of memory for themselves, its window gets 128 KB of room instead of 64: the rounds are longer then, and pieces of 16 KB and more take 3 to 7% less time.

## Steps

Each step ends with tests, fuzzing and an updated results table.

1. Skeleton: API, formats, CPU detection, plain decoder, tests, fuzzers, results table.
2. Decoder: single lane, then lanes, then block ends and the queue across blocks. Small inputs get their own path.
3. Checksums.
4. Tiny and small inputs.
5. Fast levels: AVX2 and NEON, and plain code for all other CPUs.
6. Middle levels.
7. High levels.
8. The full benchmark on all machines. Both directions also work in pieces.

If a step doesn't beat the best other library, the results table says so, and the best known method is used instead.

**Checking.** Whatever the compressor makes is decoded by at least two other decoders. The decoder has to agree with zlib and with a simple one, for valid, damaged and random streams, in every version of the code for other CPUs, and with buffers that lie right beside memory that can't be accessed. Fuzzers, Miri and other kinds of CPUs come on top. [tests/README.md](../tests/README.md) explains all of it.

**Results.** [RESULTS.md](../RESULTS.md) lists every area, size, level and machine with the best other library beside zmash, and marks each as a win (more than 3% faster at the same or smaller size), a tie or a loss. A script writes it from raw numbers. It also has the binary sizes and the unsafe code. [bench/README.md](../bench/README.md) explains how to make it again.
