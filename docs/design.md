# zmash: design

Status: being built. The [README](../README.md) says what works today. This document is the plan, with the experiments behind it. A decoder in C came first, which is now being moved to Rust (see [The library](#the-library)). All experiments (`lab/`) and that decoder are in the Git history, at commit `4807407`.

zmash is a DEFLATE, zlib and gzip library. The goal is to beat every existing library by a clear margin, in both directions, at every level and size (see [the README](../README.md) for all goals). This document shows where today's best libraries spend their time, what limits them, which ideas should win, and in which order they will be built.

There are three kinds of numbers:

- **Measured**: timed on the machine named, with the output checked by another decoder.
- **Prototype**: measured too, but with an experiment from `lab/` or with the decoder in C, not with the library. All speeds of zmash in this document are of this kind. Those of the library itself are in [RESULTS.md](../RESULTS.md).
- **Estimate**: calculated from measured parts. It can be wrong, and several of my earlier estimates were (see [Ideas that lost](#ideas-that-lost)).

## Where zmash would win

"Best other library" includes two open pull requests for libdeflate: [#488](https://github.com/ebiggers/libdeflate/pull/488) for decoding, and [#501](https://github.com/ebiggers/libdeflate/pull/501) for level 1. I wrote both, and no release contains them yet. On whole files, nothing else that I measured is faster at the same output size. The tables below also show the released libdeflate.

| Area | Best other library (Zen 5) | Prototype so far | Goal (estimate) |
|---|---|---|---|
| Decoding, whole files | 1.62 GB/s (#488), 1.39 (libdeflate) | 2.39 GB/s in C, 1.44× the best other library. Alder Lake 1.40×, M4 1.10× | 1.9× on Zen 5, 1.7× on Alder Lake, 1.3× on the M4 |
| Decoding, up to 4 KB | 293 to 721 MB/s (libdeflate; at 64 bytes zlib-ng, 328) | none | 1.5× |
| Compression, up to 64 bytes | 140 MB/s (#501) | 717 MB/s, **5.1×**. Alder Lake 2.7×, M4 3.0× | keep it |
| Compression, 65 bytes to 1 KB | 198 to 387 MB/s (#501) | none | 1.5× |
| Level 1 | 922 MB/s (#501) | 908 MB/s with 0.4% bigger output, about a tie | 1.3 to 1.5× on Zen 5 |
| One step above level 1 | 550 MB/s (ISA-L -3) | 649 MB/s at the same size, **1.18×** | 1.5× on Zen 5 |
| Middle levels | 169 MB/s (libdeflate -6) | two attempts, both slower | 2× on Zen 5, 1.5× on Alder Lake, little on the M4 |
| High levels | 84 to 25 MB/s (libdeflate -9 to -10) | 34 to 50 MB/s at sizes in between, a tie | 2× |
| Smallest output | ECT -9 at 0.92 MB/s | none | ECT's size, several times faster |
| CRC-32, 512 KB | 84 GB/s (libdeflate) | 126 GB/s, **1.5×** | keep it on Zen 5; a tie below 128 KB and on the other two |
| Adler-32, 64 KB | 252 GB/s (libdeflate) | none | a tie |

In short: the prototypes for tiny inputs and long CRCs already win. So does the decoder in C, but only by 10% on the M4. Level 1 and the high levels are ties that need the listed improvements. The middle levels are the least certain part of the plan. So far, the library has the checksums, the encoder of blocks, and the decoder with its lanes. All match finders except for a stand-in are still missing.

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

**Compression, whole files** (measured, MB/s). Nothing that I measured is faster than these at the same or a smaller size, with one exception: ECT beats Zopfli, which is listed because many people know it. libslz is up to 11% faster than #501, but its output is 32% bigger.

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

1. **One thing at a time.** A Huffman decoder must finish one symbol to know where the next one starts. That takes 17 to 20 cycles per symbol, whatever else the CPU could do meanwhile. With several known starting points at once I measured 3.1 to 4.5 cycles, so finding the symbols could be four to five times as fast. Writing the output comes on top.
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

**Block ends.** In the prototype, 10 to 17% of the lanes' steps were wasted (30% on `samba`, 42% on `xml`), partly because no lane knew where the block ends. The decoder in C looks for the end-of-block code followed by a valid block header, with SIMD. The library doesn't have to search: its lanes start as if the block had as many symbols as the last one, and the first one that comes to the end stops those behind it.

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

Its output is within 0.2% of #501's size. At 32 bytes, libdeflate and #501 store the data uncompressed, which is faster, but the result is 25% bigger. For 65 bytes to 1 KB the plan is tables sized to the input, and a faster way to build Huffman codes.

### 3. Fast levels: a pipeline of SIMD passes

Today's compressors handle one position at a time: look up, compare, decide, write. zmash would run each of those steps over a whole 4 KB chunk before the next one starts:

1. **Select.** Hash every position with SIMD and keep about half of them, chosen by one bit of the hash. Equal text always keeps the same places, so matches are still found.
2. **Look up** the previous position with the same hash.
3. **Check** 16 candidates at once. Neighbouring hits at the same distance are one match.
4. **Extend** each match in both directions.
5. **Choose.** "Is enough left of this match?" and "is the next one better?" fold into one number per match, which leaves a loop of 2 cycles per match.
6. **Write** the tokens.

No step has an unpredictable branch. The first prototype, measured on Zen 5:

| | MB/s | Ratio |
|---|---|---|
| Pipeline, half of the positions | 908 | 2.479 |
| #501 -1 | 922 | 2.490 |
| ISA-L -1 | 893 | 2.450 |
| Pipeline, all positions | 649 | 2.541 |
| ISA-L -3 | 550 | 2.537 |
| libdeflate -1 | 335 | 2.585 |

It wins on text and executables (`ooffice` 910 against 662 MB/s, `webster` 952 against 716) and loses on very compressible files (`xml` 903 against 2215). Three improvements are known:

- **Writing the block** takes 23% of the time on `dickens` and 59% on `x-ray`. It still uses #501's AVX2 code, which looks up the codes one token at a time on Zen 5.
- **Fewer positions where they aren't needed**, inside long matches and in incompressible data. The share can change with every chunk.
- **Extending backwards** only for the matches that are used, which is about half of them.

The AVX2 and NEON versions don't exist yet. An earlier version without SIMD lists was slower than #501 on all three machines (tested on `dickens`), so Alder Lake and the M4 are open questions.

### 4. Middle and high levels: sort instead of chasing chains

Hash chains and binary trees jump around in memory and mispredict. Instead, sort all positions of a block by the hash of their next 4 bytes, and keep the bytes beside them. The earlier candidates of a position are then its neighbours in memory, so 16 positions are compared with one plain load.

The prototype, measured on Zen 5 with all 12 files:

| | MB/s | Ratio |
|---|---|---|
| libdeflate -9 | 84 | 2.844 |
| Sorted, 16 candidates, 2 passes | 50 | 2.879 |
| Sorted, 16 candidates, 4 passes | 37 | 2.897 |
| Sorted, 32 candidates, 4 passes | 34 | 2.904 |
| libdeflate -10 | 25 | 2.928 |

These sizes fill the gap between levels 9 and 10, but the speed is only what you would expect between those two levels. To win, it needs the planned improvements: a sort that writes each position once, 16-bit fields so that everything stays in the L2 cache, and choosing the path for several parts of the block at once. Estimate: about 100 MB/s at 2.876 and 75 MB/s at 2.897, twice libdeflate's speed at those sizes.

For levels 5 to 8, the same sorted search with a simple choice of matches should give 300 to 350 MB/s at the size of libdeflate -6 to -7 (169 to 141 MB/s). That is an estimate without a prototype.

Levels 11 and 12 keep binary trees, using the walk without unpredictable branches from [#486](https://github.com/ebiggers/libdeflate/pull/486), another open pull request of mine, with a faster choice of path. An extra level above them aims for ECT's size.

### 5. CRC-32: add instead of multiply

The CRC-32 polynomial has a multiple with only five terms, which other libraries already use to replace multiplications with XORs. Its 64th power is also a multiple, and there all distances are whole 64-byte blocks. Folding then needs no shifting at all, only loads and XORs. Running it beside the usual multiplications uses both parts of the CPU at once.

| 512 KB, GB/s | Zen 5 | Alder Lake | M4 |
|---|---|---|---|
| Both methods together (prototype) | 126 | not tested | not tested |
| XORs only (prototype) | 108 | 38 | 37 |
| libdeflate | 84 | 67 | 95 |

On the M4, crc-fast and crc32fast are faster than libdeflate on long inputs: 117, 105 and 81 GB/s at 1 MB, in the run with all libraries.

The new method only pays off from about 128 KB, because the last 19 KB must be processed the normal way. Shorter inputs use the best known methods, which would be a tie.

### 6. Smaller ideas

- Decide between stored, static and dynamic blocks before building codes, not after.
- Compute checksums on chunks that are still in the cache.
- End AVX2 functions with `vzeroupper`.

## Ideas that lost

| Idea | Result (measured, Zen 5 unless noted) |
|---|---|
| Level 1 with 4 parallel lanes | `dickens`: 420 against 490 MB/s for #501 on Alder Lake. Mispredictions gone, but 34 instructions per byte instead of 15 |
| The pipeline without SIMD lists | `dickens`: 301 against 479 MB/s for #501 on Alder Lake, 420 against 641 on the M4 |
| Middle levels with parallel lanes and a shared index | 152 MB/s, bigger output than libdeflate -2 at 247 MB/s |
| The pipeline with four candidates per position | 510 MB/s at ratio 2.557. Fine as a level, but no answer to libdeflate -2 |
| Sorted index as a drop-in for hash chains | 95 against 169 MB/s at level 6, same size |
| One hash table per match length | Matches level 10's size, slower than level 10 |
| Decoder lanes with AVX-512 gathers | 1.73 GB/s, no better than plain lanes. Each step is cheaper, but only 35 to 78% of them are useful |

The last two were timed without reserving the machine, so those speeds are rough.

## The library

This is the plan. The [README](../README.md) says what exists today.

- **Language**: Rust, without dependencies and without its standard library. It needs Rust 1.100 or newer, because recent versions can do more without unsafe code. A thin layer (`capi/`) makes a C library out of it.
- **Unsafe code** is denied by default. Most code gets by without it at no cost: arrays of a fixed size with an index that can't be too large, one check in front of a loop instead of one inside, and small wrappers for SIMD loads and stores. What remains is in a few small modules with safe interfaces. [The results](../RESULTS.md) count it, for this library and for others.
- **CPU support**: every solution should work on as many CPUs as possible. So each part gets a good version in plain code for all of them first, including 32-bit and big-endian ones, then SIMD versions for the instructions that most CPUs have (AVX2, NEON), and AVX-512 last. The best one is chosen at run time.
- **Binary size** isn't the primary goal, but a priority. With everything in it, the library has to stay smaller than libdeflate, ISA-L and zlib, the libraries that are most like it, and it may only grow where that clearly pays off in speed or output size. As Ubuntu 26.04 ships them, libdeflate has 73 KB of code and read-only data on x86-64 and 61 KB on 64-bit ARM, and zlib 96 KB and 88 KB. libdeflate's own default build is larger still (78 KB and 64 KB), and ISA-L's DEFLATE part alone has about 200 KB. So the limit for all levels together is 72 KB on x86-64 and 60 KB on 64-bit ARM. The compiler gets settings that keep it from making copies of loops and larger functions (`.cargo/config.toml`). Everything but the match finders gets 7% smaller by that on x86-64 and 10% on 64-bit ARM, the match finders get 15 to 35% smaller, and nothing gets slower by more than a few percent.
- **API**: compression and decompression in one go, like libdeflate, and both in pieces. For compression, that [is there](#compression-in-pieces). A zlib-compatible layer can come last.
- **Levels**: 0 stored, 1 to 4 pipeline, 5 to 10 sorted search, 11 and 12 binary trees, above that the smallest output.
- **Safety**: the decoder never reads or writes outside its buffers, for any input. Compression output never exceeds a bound known in advance.

## Compression in pieces

There is only one encoder here, too. A match finder gets a segment: a slice, and the place in it where the new bytes begin. It compresses all of them into complete blocks, and can refer to the 32 KB in front of them. Compression in one go is a single segment with everything in it. So pieces cost nothing there, and a stream that ends before its first segment is full gives the same output as in one go.

**Input** waits behind the last 32 KB of the stream until there are 64 KB, or until the caller wants a flush. Then all of that is compressed as one segment, which ends with a whole block. So the match finders and the block encoder never have to stop half way, and nothing they do has to be kept for the next call except what they know about the last 32 KB. The price is 0.01% of size with today's level 1 (all Silesia files): its blocks are hardly ever larger anyway, and a match that would go on in the next segment does so at the start of it. The tables of the match finders have positions in the stream, modulo 64 KB, so they are still right when the last 32 KB move to the front of the buffer. A preset dictionary is a history that is there from the start: the match finder goes through it, and nothing is encoded.

**Output** goes right to the caller if there is enough room for the worst case. Otherwise, it goes into a buffer of 64 KB, from which the caller gets it in as many pieces as it takes, or reads it where it is. Only the bits of an incomplete byte have to go on in the next segment.

**A flush** ends the segment, and puts an empty stored block behind it, like zlib. So everything so far comes out in whole bytes. After a full flush, the next segment has no history.

**Memory** comes when it is first needed. A stream of up to 14 KB waits in 16 KB, any other one in 98 KB. If the caller always has enough room for the output, there is no buffer for it. All memory is zeros from the system, and what nobody writes to takes no room there.

## Steps

Each step ends with tests, fuzzing and an updated results table.

1. Skeleton: API, formats, CPU detection, plain decoder, tests, fuzzers, results table.
2. Decoder: single lane, then lanes, then block ends and the queue across blocks. Small inputs get their own path.
3. Checksums.
4. Tiny and small inputs.
5. Level 1 pipeline: plain code, then AVX2 and NEON, then AVX-512.
6. Levels 2 to 10.
7. Levels 11 and up.
8. Decompression in pieces, then the full benchmark on all machines. Compression in pieces is done.

If a step doesn't beat the best other library, the results table says so, and the best known method is used instead.

**Checking.** Whatever the compressor makes is decoded by at least two other decoders. The decoder has to agree with zlib and with a simple one, for valid, damaged and random streams, in every version of the code for other CPUs, and with buffers that lie right beside memory that can't be accessed. Fuzzers, Miri and other kinds of CPUs come on top. [tests/README.md](../tests/README.md) explains all of it.

**Results.** [RESULTS.md](../RESULTS.md) lists every area, size, level and machine with the best other library beside zmash, and marks each as a win (more than 3% faster at the same or smaller size), a tie or a loss. A script writes it from raw numbers. It also has the binary sizes and the unsafe code. [bench/README.md](../bench/README.md) explains how to make it again.
