# zmash: design

zmash is a DEFLATE, zlib and gzip library. The goal is to beat every existing library by a clear margin, in both directions, at every level and size. [The README](../README.md) has all goals, and says what is ready for use. This page explains how the library works, how it does beside the best other libraries in first measurements, and [what is planned](#what-is-planned).

## Where it stands

How many times as fast zmash is as the best other library, on each CPU. "Best other library" is the fastest one whose output is at least as small, and where nothing else is as small, it says "smallest".

<!-- cpus.py cpus -->
**x86-64**

<picture><source media="(prefers-color-scheme: dark)" srcset="cpus-x86-dark.svg"><img alt="How many times as fast zmash is as the best other library, for each task and CPU, x86-64" src="cpus-x86.svg"></picture>

**64-bit ARM**

<picture><source media="(prefers-color-scheme: dark)" srcset="cpus-arm-dark.svg"><img alt="How many times as fast zmash is as the best other library, for each task and CPU, 64-bit ARM" src="cpus-arm.svg"></picture>
<!-- end -->

[The results](../RESULTS.md) have the same numbers as a table, and a list of [what to improve next](../RESULTS.md#what-to-improve-next). "libdeflate + PRs" is libdeflate with all open pull requests that make it faster, which no release has: [#478](https://github.com/ebiggers/libdeflate/pull/478), [#486](https://github.com/ebiggers/libdeflate/pull/486), [#488](https://github.com/ebiggers/libdeflate/pull/488), [#501](https://github.com/ebiggers/libdeflate/pull/501) and [#504](https://github.com/ebiggers/libdeflate/pull/504).

| Goals | How many times as fast as the best other library |
|---|---|
| Decoding, 64 KB and more | 1.7×, on Apple's CPUs 1.5×, on Zen 5 1.9× |
| Decoding, up to 4 KB | 1.5× |
| Compression, 64 bytes | 2.7× with AVX2, 3× with NEON, 5× with AVX-512 |
| Compression, everything else | 1.5× |
| High levels, as small as libdeflate -10 to -12 | 2× (planned) |
| Smallest output | smaller than ECT's with every file, several times as fast. Level 9 has a ratio of 2.947 |
| CRC-32, 1 MB, on Zen 5 | 1.5× |
| Checksums of messages with 1 to 64 bytes, at random | 2× |
| Checksums of messages with 1 to 1024 bytes, at random | 1.2× |
| All other checksums | more than a tie |

### Speed and size of every level

Higher is faster, and further to the right is smaller output. The scale for the speed is logarithmic.

<!-- cpus.py levels -->
<picture><source media="(prefers-color-scheme: dark)" srcset="levels-dark.svg"><img alt="Speed and ratio of every level, with a chart for each CPU" src="levels.svg"></picture>
<!-- end -->

<!-- cpus.py level table -->
| MB/s | Ratio | Ryzen 7 9800X3D | EPYC 9V74 | Core i5-12400T | Xeon 6975P-C | Apple M4 | Neoverse N2 | Cortex-A76 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| libslz, level 1 | 1.892 | 888 | 608 | 707 | 638 | 906 | 642 | 365 |
| ISA-L, level 0 | 2.153 | 886 | 566 | 644 | 600 | 531 | 419 | 231 |
| zlib-ng, level 1 | 2.429 | 401 | 277 | 290 | 270 | 386 | 293 | 175 |
| ISA-L, level 1 | 2.450 | 879 | 573 | 659 | 649 | 383 | 243 | 131 |
| libdeflate + PRs, level 1 | 2.490 | 911 | 585 | 688 | 644 | 828 | 551 | 298 |
| **zmash, level 1** | 2.510 | **1,209** | **702** | **861** | **774** | **1,214** | **553** | **312** |
| ISA-L, level 3 | 2.537 | 538 | 308 | 324 | 472 | 236 | 146 | 79 |
| **zmash, level 2** | 2.624 | **1,049** | **615** | **737** | **676** | **1,025** | **482** | **268** |
| libdeflate + PRs, level 2 | 2.677 | 258 | 172 | 186 | 179 | 255 | 169 | 99 |
| **zmash, level 3** | 2.744 | **809** | **486** | **560** | **534** | **805** | **381** | **203** |
| zlib, level 6 | 2.780 | 44 | 28 | 33 | 30 | 49 | 34 | 20 |
| libdeflate + PRs, level 5 | 2.782 | 195 | 127 | 137 | 132 | 190 | 124 | 72 |
| libdeflate + PRs, level 6 | 2.813 | 171 | 111 | 120 | 115 | 165 | 110 | 63 |
| libdeflate + PRs, level 7 | 2.827 | 140 | 90 | 101 | 96 | 132 | 91 | 53 |
| **zmash, level 4** | 2.831 | **480** | **281** | **325** | **305** | **427** | **180** | **106** |
| **zmash, level 5** | 2.843 | **382** | **222** | **263** | **246** | **348** | **137** | **81** |
| libdeflate + PRs, level 9 | 2.844 | 86 | 54 | 60 | 57 | 76 | 54 | 31 |
| **zmash, level 6** | 2.863 | **378** | **217** | **253** | **233** | **319** | **131** | **78** |
| **zmash, level 7** | 2.871 | **308** | **178** | **205** | **191** | **253** | **103** | **61** |
| **zmash, level 8** | 2.883 | **238** | **135** | **151** | **142** | **191** | **74** | **46** |
| libdeflate + PRs, level 10 | 2.928 | 31 | 20 | 20 | 19 | 32 | 20 | 10 |
| libdeflate + PRs, level 12 | 2.934 | 19 | 12 | 12 | 12 | 19 | 11 | 6 |
<!-- end -->

The ratios are those on the first CPU that has the level. On ARM, those of ISA-L and of levels 1 to 3 of zmash differ by up to 1.5%, because they have other code there. Smaller output than all of these, at less than 1 MB/s: Zopfli with 15 iterations has a ratio of 2.940, ECT -9 one of 2.943, and ECT with its strongest settings (-30250) one of 2.946, at 0.03 MB/s.

### Decoding zlib -6 streams of the same files

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | EPYC 9V74 | Core i5-12400T | Xeon 6975P-C | Apple M4 | Neoverse N2 | Cortex-A76 |
|---|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **2,647** | **1,549** | **1,977** | **1,906** | **3,198** | **1,280** | **683** |
| libdeflate + PRs | 1,672 | 1,100 | 1,132 | 1,193 | 2,153 | 1,125 | 716 |
| libdeflate | 1,409 | 968 | 1,145 | 1,060 | 1,499 | 1,130 | 716 |
| zlib-ng | 1,229 | 892 | 956 | 899 | 1,305 | 964 | 563 |
| ISA-L | 1,322 | 948 | 986 | 920 | 432 | 463 | 276 |
| zlib | 599 | 438 | 448 | 425 | 584 | 471 | 283 |
<!-- end -->

## How the numbers are made

<!-- cpus.py machines -->
| CPU | Design | Kind | SIMD |
|---|---|---|---|
| Ryzen 7 9800X3D | Zen 5 | desktop | AVX-512 |
| EPYC 9V45 | Zen 5 | server | AVX-512 |
| EPYC 9V74 | Zen 4 | server | AVX-512 |
| EPYC 7763 | Zen 3 | server | AVX2 |
| Core i5-12400T | Alder Lake | desktop | AVX2 |
| Xeon 6975P-C | Granite Rapids | server | AVX-512 |
| Core i7-8700B | Coffee Lake | Mac mini | AVX2 |
| Apple M4 | M4 | Mac mini | NEON |
| Apple M1 | M1 | MacBook Air | NEON |
| Neoverse V3 | V3 | server | NEON |
| Neoverse N2 | N2 | server | NEON |
| Cortex-A76 | A76 | Raspberry Pi 5 | NEON |
| Cortex-A72 | A72 | Raspberry Pi 4 | NEON |
<!-- end -->

The servers and the i7-8700B are GitHub's machines. Others may use them at the same time, so their numbers can vary by a few percent. The rest are machines of our own, where no other measurement, build or test runs meanwhile.

**Other libraries** are built from the newest commit of each ([bench/setup.sh](../bench/setup.sh) lists them), for the CPU at hand (`-march=native`, or `-mcpu=native` on ARM), with gcc or clang, whichever makes them faster: libdeflate, ISA-L, zlib-ng, zlib-rs, zlib, Cloudflare zlib, Chromium zlib, miniz_oxide, libslz, Intel QPL (software path), 7-Zip, Zopfli and ECT. A first comparison that picks the fastest ones also has miniz, zultra, klauspost/compress, Wuffs, zune-inflate, fdeflate, dougallj's zlib, AOCL-Compression, Apple's zlib and libcompression, crc32fast, simd-adler32 and crc-fast.

**Data** are the Silesia files, 20 other kinds (JSON, CSV, logs, HTML, DNA, base64, executables, already compressed data and so on), and pieces of 64 bytes to 64 KB. "Whole files" on this page means 1 MiB from the middle of each of the 12 Silesia files. Speeds are total bytes divided by total time, so slow files count most.

All libraries in a table take turns in the same process, and another decoder checks every output. What this page calls expected is calculated from measured parts, and can be wrong.

## Where the time goes in other libraries

Profiles are from Alder Lake, where hardware counters are available, on four of the files (`dickens`, `mozilla`, `samba`, `x-ray`).

| | Main cost | Instructions per cycle | Cycles between mispredictions |
|---|---|---|---|
| libdeflate decoding | 89% main loop, 2% building tables | 2.3 | 65 |
| ISA-L decoding | 80% main loop and copies, 4% headers | 2.7 | 73 |
| libdeflate + PRs, level 1 | 87% finding matches, 11% writing | 2.5 | 93 |
| ISA-L level 1 | at least 64% finding matches, 16% writing | 2.7 | 104 |
| libdeflate -6 | 89% searching | 2.9 | 66 |
| libdeflate -9 | 95% searching | 3.3 | 103 |
| libdeflate -10 | 70% binary trees, 26% choosing the best path | 2.3 | 60 |
| libdeflate -12 | 52% binary trees, 44% choosing the best path | 2.6 | 67 |

Small inputs are different. Decoding 64 bytes spends 45% of the time building tables, and 1 KB still 23%. Compressing 1 KB spends 44% on building Huffman codes and the block header.

These CPUs can run 6 or more instructions per cycle. The best other libraries reach 2 to 3, for three reasons:

1. **One thing at a time.** A Huffman decoder must finish one symbol to know where the next one starts. That takes 17 to 20 cycles per symbol, whatever else the CPU could do meanwhile.
2. **Unpredictable branches.** One misprediction every 60 to 100 cycles costs roughly a fifth of the time.
3. **Work per byte.** Without waiting and mispredictions, only the number of instructions counts. To run several searches side by side keeps a CPU busy, but gains nothing if that takes twice as many instructions.

So everything in zmash that takes much time works on many positions at once, with few branches that depend on the data, and with as few instructions per byte as possible.

CRC-32 has a different limit: the carry-less multiplier. Every fast library reaches the same 82 to 84 GB/s on Zen 5, exactly 16 bytes per cycle.

## How it works

### 1. Decoding: ten lanes per block

Lanes start at guessed bit positions in one block. A DEFLATE decoder that starts in the wrong place falls into step with the right one after 8 to 15 symbols on average (99% within 66, or 117 on `samba`). Each lane only finds symbols and records them. The lanes are then joined where they meet, and the records are replayed to write the output.

libdeflate + PRs also works with lanes on some CPUs, in short rounds, with 5 of them on x86 and 6 on the M4. zmash gives every lane one long stretch of the block, so that less work is done twice where lanes meet, and more lanes pay off. There are ten, on x86-64 CPUs with AVX2 and on 64-bit ARM. Small ARM cores such as the Cortex-A72 decode without lanes: their first-level cache has 32 KB, and the tables and records of ten lanes take several times as much. They are told from others by missing dot product instructions.

**Block ends.** The code for the end comes up once in a block, so if it has n bits, there are about 2ⁿ symbols. That, and how many the last two blocks had, tells the lanes how far to go. The first one that comes to the end stops those behind it.

**The loop.** One step takes up to three literals, or a literal and a match, and has no branch. A lane that comes to something that the tables can't resolve stays there until the batch of steps is over. That is mostly the offset code of a rare distance, about once in 400 steps. On average of 25 files, 87% of the steps are useful. In 7%, a lane waits for the end of the batch, in 3% it has nothing to do, and 3% are for nothing: where two lanes meet, and behind the end of a block. So lanes that go on into the next block could save at most 2% of the time, and aren't worth their code.

| | Zen 5 | Alder Lake | M4 | M1 |
|---|---:|---:|---:|---:|
| Cycles per step, of all lanes together | 2.9 | 3.2 | 2.5 | 2.5 |

**Writing the output.** A lane doesn't know where its output goes. So for each step, it only leaves a record: what the tables say, and the bits of the offset. When it is clear which records are part of the block, SIMD instructions find out for 8 or 16 of them at once where their output goes and where their matches come from, so that no record has to wait for the one before. Then each one does the same, needed or not: it writes four bytes for its literals, and copies 16, 32 or 64 bytes for its match. How many is chosen for a whole group of records, or for the whole block if its codes say that longer matches are frequent, because the CPU couldn't guess it. On average of 20 files, this takes 1,013 cycles per KB of output on Alder Lake, and 594 on the M4. Only the loop of the lanes on x86-64 is in assembly. Everything else in the decoder is safe code, on top of small wrappers for SIMD loads and stores.

### 2. Small inputs

Inputs of up to 512 bytes to 4 KB, depending on the level, have a match finder of their own at every level but 9, on all CPUs and without AVX-512. There, everything that has to be done once per input costs as much as the data itself, and branches are hardly ever predicted. So nothing is cleared that isn't used, and the finder works in stages, with a dynamic program over all matches. Blocks with only a few literals and matches are written with static codes right from the list of matches, without counting symbols first.

**Codes** have to be made for every other block, and that is most of the work in a small one. Symbols next to each other that occur about as often form a run and get the same length. So there are fewer lengths to find, and fewer to write into the header. Each run starts with the length that fits its share of the block, rounded so that there is always enough space, and what is left of the space goes to the runs that gain the most from a shorter codeword. Eight lists, one for each fraction of a bit, do that without sorting, and hardly any branch depends on the data. Then the table for writing gets its entries, eight at a time, only for symbols that are in use.

<!-- cpus.py small table -->
| Ratio: MB/s on Ryzen 7 9800X3D, Core i5-12400T, Apple M4 | 64 bytes | 256 bytes | 1 KB | 4 KB |
|---|---|---|---|---|
| **zmash, level 1** | 1.18: 366, 279, 409 | 1.50: 316, 218, 354 | 1.85: 422, 301, 463 | 2.10: 808, 521, 854 |
| **zmash, level 3** | 1.18: 365, 277, 408 | 1.54: 232, 153, 253 | 1.94: 331, 226, 376 | 2.19: 614, 415, 694 |
| **zmash, level 8** | 1.18: 370, 281, 404 | 1.54: 236, 153, 255 | 1.94: 330, 230, 380 | 2.22: 212, 145, 190 |
| libslz, level 1 | 1.12: 169, 65, 76 | 1.31: 443, 214, 248 | 1.46: 769, 498, 561 | 1.52: 983, 729, 899 |
| libdeflate + PRs, level 1 | 1.18: 168, 119, 157 | 1.50: 211, 160, 210 | 1.84: 404, 309, 396 | 2.07: 649, 480, 613 |
| libdeflate + PRs, level 6 | 1.17: 38, 16, 15 | 1.52: 96, 48, 49 | 1.90: 161, 96, 120 | 2.20: 189, 126, 194 |
| libdeflate + PRs, level 12 | 1.18: 12, 6, 7 | 1.53: 26, 15, 18 | 1.92: 34, 21, 32 | 2.24: 28, 18, 30 |
<!-- end -->

### 3. Fast levels: a pipeline of SIMD passes

Other compressors handle one position at a time: look up, compare, decide, write. What comes next depends on what they have just found, so the CPU guesses wrong about once per match, and that takes longer than the work itself. zmash runs each of those steps over a whole batch of 16 KB before the next one starts, and hardly any branch depends on the data:

1. **Look up** one position out of 3, one out of 2, or all of them, which makes three levels. Of 2 or 3 positions, it is the one whose next 4 bytes are the largest number. Equal text mostly has that in the same place, so matches are still found. An entry of the hash table has the position and 10 bits of what is there, so wrong candidates drop out without a look at the input. Of hits in a row with the same offset, only the first one counts.
2. **Compare** 7 bytes in front of each hit, and 24 from there on.
3. **Choose** with a small dynamic program over the hits. It keeps the best three ways up to each one. Costs fit in 8 bits, so it works on 32 parts of the list at once. A match costs as much as 2.8 to 3.6 literals, depending on its offset, and more in data such as DNA, where literals have short codes.
4. **Follow** the chosen matches to their real ends, and hand them to the block encoder.

With AVX2, after a batch with long matches, only one position out of 3 is looked up in the next one, at every level. That makes the search faster there, and hardly changes the output. Batches of less than 8 KB, such as short messages, neither get this nor decide about it.

The same passes run with NEON, with small differences: 11 and 20 bytes are compared, and the 3rd and 4th byte decide which position of a group it is. There, the first pass works on ten groups of 8 positions at once, each in another of its five parts, so that an ARM server's CPU always has something to do while it waits for a result.

Files that consist of long matches have [another finder](#5-long-matches-one-finder-for-all-levels). About half of the time goes into the block encoder, and two thirds for data with few matches.

CPUs without AVX2 or NEON have a simpler way: they take the first match that they find. Two positions are looked up at once, and the longer match of both counts. So only one branch is left that the CPU can guess wrong, which is whether there is a match. The match gets as long as it can be in both directions, and the next look-up is behind it. Level 1 has one table there, and levels 2 and 3 have a second one that finds longer matches.

### 4. Middle levels and level 9: the cheapest way through all matches

**Levels 4 to 8** know one candidate for each position. Hash chains and binary trees jump around in memory, and the CPU guesses wrong at many of the steps. These levels use neither. They have the same structure as the fast ones, a chunk of 8 KB goes through one stage after the other, but no position is left out:

1. **Look up** every position in a table that knows where the same 3 bytes were last, then in one for 5 bytes, and so on. Each length is a round. Only 8 bytes in both directions are compared, and the position keeps the longest of its matches.
2. **Long matches** are mostly found at many positions next to each other. Their ends are looked up once for all of them.
3. **Prices.** What a literal or an offset costs is known from the blocks before.
4. **Choose** the cheapest way to write the chunk, from back to front. The chunk is cut into 32 parts of 256 positions, and all parts do the same steps at the same time. Each position takes the same few SIMD instructions and no branch. That works because gains and losses compared to the average fit in 8 bits.

One candidate for each position is enough, because a match can also end earlier, or begin earlier if the bytes in front of it fit, too. The levels differ only in the rounds: level 4 has one, for 3 bytes, and level 8 has four, for 3, 5, 7 and 18 bytes. In texts, a literal takes about 5 bits, and a match of 3 bytes hardly saves anything. There, a look-up for 4 or 5 bytes finds better candidates. So levels 4 to 6 look for one or two bytes more where literals are cheap, which is worth 2.4% of the output at level 4. For the first chunk, the number of different bytes in a sample says what a literal costs.

Tables of numbers look like texts at first, because most of their bytes are the same few. But they consist of matches of 3 bytes, and once these are found, the literals that are left are expensive. So at the start, unless it looks like the start of a text, and wherever the block encoder finds that the data has changed, there is one more look-up for the next 16 KB, for strings of 3 bytes. In such tables, it is worth up to 40% of the output in pieces of 4 KB, and 5 to 14% in whole files. In other data, it hardly ever happens.

CPUs without AVX2 or NEON go through the same stages with ordinary instructions, one position after the other, in parts of 2 KB. On x86-64, where only old CPUs need this, there is one look-up for each position, so levels 4 to 8 are the same. Everywhere else, levels 6 and 7 have two of them, and level 8 has three. A position's best way to the end is one 64-bit number: its cost on top, then where its match comes from, then how long that is. So the better way is the smaller number, and one byte more at the start of a match is an addition. CPUs with 32 bits have two numbers instead, and make the same output as others without SIMD.

**Level 9** only has to be small. It works on up to 1 MB at a time:

1. **Every match that could be useful.** There is a binary tree for each hash of 3 bytes. On the way down to where a position belongs, it meets the nearest match of every length. This is done once.
2. **The cheapest way**, from back to front, if every symbol has a certain price. All lengths of all these matches are tried for each position, but not one after the other: lengths with the same symbol cost the same, and a table knows the cheapest of the next 1, 2, 4, 8, 16 and 32 positions. This is done for four kinds of prices at once, which fit into one register of nearly all CPUs with SIMD.
3. **Blocks.** Everywhere, a way may go on with other prices, if that is worth the header of a new block. So the ends of blocks are found together with the matches. The next pass has the prices of the blocks that came out, and each position can choose between those of four blocks around it. There are seven passes, in which blocks may get longer and longer. The last one starts a new block wherever that pays, however short it is.
4. **Codes that take less space.** What a code itself takes is a price, too. For each block, a dynamic program finds lengths of codewords that make the header smaller by more than they make the data larger. The prices are the lengths of these codewords.

Where prices start makes a difference. In the first pass, the four ways have nothing to do with each other: matches are cheap in one of them, and dearer and dearer in the others. The blocks that come from it take turns with them, and from then on, the better prices win.

The ratio is 2.947. Among other libraries, the smallest outputs are 2.946 (ECT, with the best of its settings for each file, at a hundredth of the speed) and 2.940 (Zopfli). All CPUs make the same output, with the same code.

### 5. Long matches: one finder for all levels

In tables, XML, disk images and screenshots, most bytes can be in matches of some hundred bytes. Methods that do the same work for each position waste most of it there. So there is one more finder. It only looks something up between matches, and at the end of each one, and its time depends on the number of matches, not on the number of bytes:

1. **Between matches**, it takes the last place with the same 16 bytes, or else the one with the same 5 bytes, and follows the match in both directions.
2. **At the end of a match**, 4 positions, or 12 at level 8, are looked up for a match that goes on farther. There, it tries as many earlier places as the number of the level says. What the new match covers is dropped, and the one before ends earlier.
3. **Inside of a match**, only one position out of 32 at level 1 to one out of 4 at levels 7 and 8 gets into the tables, and none is looked up.

Large offsets are only good if they save something. Where a match repeats a few bytes, a better one may not come from more than 1024 times as far away, or a bitmap would take nearly three times as many bytes. And in a run of the same byte, the last byte is the best place to copy from.

The block encoder decides which finder is at work. It knows how many bytes a literal or a match stands for on average. From 22 on, or from 50 at level 1, where the other finder is faster, the one for long matches does the same piece of 16 KB again and goes on from there. When it's less than three quarters of that, the other one gets its work back, and level 1 asks for twice as much the next time. Ordinary files never reach these limits, so their output is that of the usual finder, in the same time.

| 1 MB of each on the M4: bytes, MB/s | Level 4 | Level 2 | The fastest other library with less output than level 4 |
|---|---|---|---|
| A bitmap | 2261, 2933 | 2266, 4245 | zlib -9: 2171, 307 |
| A disk image | 9323, 1933 | 9323, 2428 | zlib -9: 8923, 228 |
| Runs of bytes | 4768, 2469 | 4757, 3341 | libdeflate + PRs -5: 4695, 431 |
| A table in HTML | 24682, 952 | 27317, 1216 | libdeflate + PRs -8: 22551, 476 |
| A screenshot | 17802, 1064 | 18100, 1365 | libdeflate + PRs -8: 16088, 284 |
| The same, prepared for PNG | 21072, 1093 | 21086, 1368 | zlib-ng -5: 20820, 1642 |
| `xml` | 40949, 650 | 42541, 778 | zlib-ng -7: 39656, 404 |

### 6. Checksums

**CRC-32 on x86-64** folds with carry-less multiplications, on 16, 32 or 64 bytes at a time, whatever the CPU has. The message is cut so that it ends in whole vectors, and the bytes before them go into the first one with a single multiplication by a power of x for their number, so no input has a tail. With AVX-512, a load with a mask puts them at the end of a vector instead, so inputs of 2 to 64 bytes all take the same way, without a branch that depends on their length. The state from the bytes before the message moves by itself and only joins at the end. So a call that waits for the result of the last one doesn't have to wait for all of its multiplications. Up to 256 bytes move onto the vector after them at once, each vector with the keys for its own distance, so that none waits for another.

**On 64-bit ARM**, a chain of CRC32 instructions takes eight bytes per cycle, and ARM's own cores fold as many with multiplications, in other units. So from 225 bytes on, one loop does both. Of each 128 bytes, the last 64 are folded, and the chain takes the others. The chain alone takes what is more than whole rounds, in short inputs first, so that it overlaps with the first rounds. From 16 KB on, it's 64 of each 160 bytes, because a Neoverse V3 can start two multiplications per cycle, and a Neoverse N2 is as fast with both. Cores without the SHA-3 instructions, like the Cortex-A76 of a Raspberry Pi 5, start only one and run up to four instructions per cycle. They keep 128 bytes for all long inputs, and the chain alone takes up to 479. A loop of up to eight instructions has to lie within 32 bytes of code there, or each round takes a cycle more, so the short loops of both checksums begin at a multiple of 32 bytes. Apple's cores start four multiplications per cycle, but an instruction of the chain takes them three. So there, everything from 17 bytes on is folded, up to 16 chunks side by side, and in long inputs, one of five blocks goes through the unit for CRC32, which has time for it.

**Adler-32** adds up bytes, and bytes times their place in a block, with the dot product instructions of the CPU if it has some. It also ends in whole blocks, and the bytes before them are a block with zeros in it. On x86-64, no branch depends on the length up to 64 bytes, and with AVX-512 up to 256, so that lengths at random cause hardly any wrong guesses. There, four loads with masks get whatever there is. The numbers that the masks come from are the weights of the bytes at the same time.

**CPUs without such instructions** use small tables for short inputs of CRC-32. From 48 bytes on, they fold with shifts and XORs alone, because the polynomial has a multiple with only five terms. From 1 KB on, they use the eighth power of that multiple. Its terms are whole bytes apart, so it needs no shifts at all.

## What is planned

- **A level between 8 and 9**, beyond a ratio of 2.93, where libdeflate's levels 10 to 12 are, at twice their speed. It has more rounds of look-ups with longer matches, and several passes, in which the prices of the first one are used by the next. Matches of 11 different lengths up to 32 bytes are expected to give a ratio of 2.912 after one pass, and 25 lengths up to 258 bytes 2.937 after six.
- **Smaller output than any other library with every file**, at the highest level.
- **Less code**, so that the library stays below its limit with everything in it (see [The library](#the-library)).
- **Tiny inputs without leaving the registers.** Up to 64 bytes fit in one to four of them, depending on the CPU. A way that compares the block with all its shifted copies at once needs no hash table at all, and then writes static codes. It is expected to be 2.7 times as fast as libdeflate + PRs on Alder Lake, 3.0 times on the M4, and 5 times with AVX-512.
- **CRC-32: add instead of multiply.** The 64th power of the multiple with five terms is a multiple, too, and there all distances are whole blocks of 64 bytes. Folding with it needs no shifts at all, only loads and XORs. Beside the usual multiplications, it uses both parts of the CPU at once. For inputs of 128 KB and more, 126 GB/s are expected on Zen 5, 1.5 times what the multiplier alone can do.
- **AVX-512** for the encoder and the decoder, where a whole level or the whole decoder gets clearly faster for the code that it takes.
- **A zlib-compatible interface**, in a library of its own.
- **The full benchmark** on all machines, beside every other library.
- **Releases** for as many platforms as possible.

## The library

- **Language**: Rust, without dependencies and without its standard library. It needs Rust 1.100 or newer, because recent versions can do more without unsafe code. A thin layer (`capi/`) makes a C library out of it.
- **Unsafe code** is denied by default. Most code gets by without it at no cost: arrays of a fixed size with an index that can't be too large, one check in front of a loop instead of one inside, and small wrappers for SIMD loads and stores. What remains is in a few small modules with safe interfaces.
- **CPU support**: every solution should work on as many CPUs as possible. So each part has a good version in plain code for all of them, including 32-bit and big-endian ones, and versions for the instructions that most CPUs have (AVX2, NEON). The best one is chosen at run time.
- **Binary size** isn't the primary goal, but a priority. With everything in it, the library has to stay smaller than libdeflate, ISA-L and zlib, the libraries that are most like it, and it may only grow where that clearly pays off in speed or output size. **The goal is at most 78 KB of code and read-only data on x86-64 and 61 KB on 64-bit ARM**, with all levels and decompression in pieces. zmash has 76 KB and 60 KB. One more level is planned, so all parts are being made smaller.

  | KB of code and read-only data | x86-64 | 64-bit ARM |
  |---|---:|---:|
  | zmash | 76 | 60 |
  | libdeflate 1.25, its own settings with gcc | 78 | 58 |
  | libdeflate, newest source, its own settings with gcc | 90 | 62 |
  | libdeflate 1.23 in Ubuntu 26.04 (for newer CPUs) | 79 (73) | 61 |
  | zlib 1.3.1 in Ubuntu 26.04 (for newer CPUs) | 94 (96) | 88 |
  | ISA-L, only its DEFLATE part | about 200 | |

  Some builds are smaller than that: if a compiler makes everything as small as possible (`-Os`), libdeflate has 63 KB and zlib 58 KB on x86-64, the older libdeflate in Ubuntu 24.04 has 62 KB, and on macOS, libdeflate has 52 KB and zmash 60 KB. zmash's compiler gets settings that keep it from making copies of loops and larger functions (`.cargo/config.toml`). Without them, the library would be about 12 KB larger, and nothing would be faster by more than a few percent.
- **API**: compression and decompression in one go, like libdeflate, and both in pieces ([compression](#compression-in-pieces), [decompression](#decompression-in-pieces)).
- **Levels**: 0 stored, 1 to 3 the pipeline (section 3), 4 to 8 the cheapest way through one candidate for each position, and 9 the smallest output (section 4). At levels 1 to 8, data with long matches has the same finder (section 5). Levels 4 to 8 make the same output with AVX2 and with NEON, and level 9 on every CPU. At the others, the output depends on the CPU, because each CPU gets the method that suits it best.
- **Safety**: the decoder never reads or writes outside its buffers, for any input. Compression output never exceeds a bound known in advance.

## Compression in pieces

There is only one encoder here, too. A match finder gets a segment: a slice, and the place in it where the new bytes begin. It compresses all of them into complete blocks, and can refer to the 32 KB in front of them. Compression in one go is a single segment with everything in it. So pieces cost nothing there, and a stream that ends before its first segment is full gives the same output as in one go.

**Input** waits behind the last 32 KB of the stream until there are 128 KB, or until the caller wants a flush. Then all of that is compressed as one segment, which ends with a whole block. So the match finders and the block encoder never have to stop half way, and nothing they do has to be kept for the next call except what they know about the last 32 KB. The price is 0.15 to 0.2% of size at levels 1 to 3 and 0.05 to 0.1% above that (all 12 files of Silesia), because the block encoder can't join what comes before the end of a segment with what comes after it, and because the fast levels find less at the start of one. With segments of 64 KB, it would be about twice as much, and with 256 KB half of it. A single file can lose up to 1.3% (`osdb` at level 3). The tables of the match finders have positions in the stream, modulo 64 KB or more, so they are still right when the last 32 KB move to the front of the buffer. A preset dictionary is a history that is there from the start: with the first segment, the match finder goes through it, too, and nothing of it is encoded.

**Output** goes right to the caller if there is enough room for the worst case. Otherwise, it goes into a buffer of its own, from which the caller gets it in as many pieces as it takes, or reads it where it is. Only the bits of an incomplete byte have to go on in the next segment.

**A flush** ends the segment, and puts an empty stored block behind it, like zlib. So everything so far comes out in whole bytes. After a full flush, the next segment has no history.

**Short messages** with a flush after each are common, and there, what has to be done once per segment takes more time than the data. So a block with only a few literals and matches gets the static codes without a look at others, which are hardly ever smaller there. No table is cleared and no window is copied for a segment, and the history only moves when there is twice as much as needed. The match finder for small inputs has the smallest fixed costs. For messages of up to 256 bytes, it takes 4 to 14 times fewer instructions than the middle levels, and its output is about as small. Compared to the fast levels, messages get 6 to 21% smaller, with 1.2 to 2 times as many instructions. So it takes over a stream when five segments in a row have at most 256 new bytes, or when the stream begins with such a segment, and it keeps the stream until a segment has more than 4 KB. The finder that takes over first has to go through the end of the history, up to 32 KB. So each time that the other one gets the stream back, twice as many short segments are needed for the next change. With a single limit for both, messages of 20 to 2000 bytes would take 1.7 times as many instructions at the middle levels as without all this. With these rules, they take less than half as many.

**Memory** comes when it is first needed, all of it as zeros, and what nobody writes to takes no room in the system. A stream of up to 14 KB waits in 16 KB, any other one in 162 KB, of which one with flushes hardly ever uses more than 98. If the caller always has enough room for the output, there is no buffer for it. The tables of the static codes, 27 KB, serve all contexts. They come with the first one that needs them, and stay until the program ends. The match finder for small inputs has 0.1 MB, those of the fast levels up to 0.5 MB, and that of the middle levels 0.9 MB. The one for long matches has 0.2 MB, which only data like that needs. Level 9 asks for 59 MB, and uses 20 to 100 bytes of that for each one of the input. The block encoder needs 82 KB (94 KB on ARM CPUs other than Apple's), and a list of tokens with 17 KB and 4 bytes for each byte of the largest segment so far, but not more than 272 KB. Blocks that get the static codes right away only need the list. So with short messages, a stream takes 140 to 390 KB. With large pieces, it's 1.0 to 1.3 MB at levels 1 to 3, and 1.4 to 1.7 MB from level 4 on.

Many programs make a new compressor for every message, and for a small one, getting that memory from the system takes longer than everything else. So when a compressor is gone, its match finders and its block encoder wait for the next one, which takes them with an atomic exchange. The whole program has one place for each of them, so what waits is never more than a single compressor needs, up to 1.2 MB after levels 1 to 3, 1.6 MB after levels 4 to 8, and 0.7 MB after level 9, whose trees and tables don't wait. Decompressors do the same with their tables and lanes, up to 0.4 MB, or 0.6 MB on 64-bit ARM. `free_unused_memory` gives all of it back.

## Decompression in pieces

There is only one decoder. It can stop in front of a header, a symbol or the checksum, and inside of a stored block, and go on from there later. What it has to remember then is the place, the tables of the block, and the few bytes of input that it couldn't use yet. Decompression in one go is the same with everything in view, so that the end of the input is an error and no reason to wait.

**Output** goes into a window. It has the 32 KB that matches can go back to, and room for 64 KB more behind them, so no match is ever cut, and the loops don't notice where the caller's pieces end. When the room is used up, the last 32 KB move to the front. The caller gets a copy of what is new, or reads it right there. Many programs use a new decompressor for every small stream, so the first window has only 4 KB, and the large one comes when that is full.

**Input.** Whoever sends messages waits for the answer, so everything that a piece allows comes out right away. The loops load 8 bytes or more at a time, and would have to stop well before the end of a piece. So each piece is copied behind what is left of the last one, up to 32 KB at a time, with zeros behind it, and the loops go on into those. As soon as they are past the end, they take back the last round, and the literals in it that are still there as a whole are decoded one by one. What is left, at most a part of a symbol or of a header, waits for the next piece. An entry of the tables can stand for two symbols, and a piece can end between them. Then the first one goes out, and the next piece starts with both of them again.

**Tables.** Entries with two symbols pay off from about 1 KB of input on. With small pieces, nobody knows how much of a block is still to come, so the size of the last block says which tables to build. If a block turns out to be larger, it gets the other ones when the next piece comes.

**Lanes.** Each time the decoder starts or goes on with a large block, one function decides whether it does so in lanes (`Parallel::block`). They need at least 1.5 KB of input in front of them (6 KB on 64-bit ARM servers, where the single loop is better), room for 1 KB of output, and a stream that looks long enough to pay for their memory. In small pieces, the single loop does everything, and in larger ones, the lanes do more and more: on the M4, gzip files are decompressed at 1.4 GB/s in pieces of 1 KB, 2.0 with 4 KB, and 2.5 with 64 KB. In one go, nothing has to be copied, and that is faster still. What the lanes have learned about the stream is part of its state. A round only takes as much input as there probably is room for. If its output doesn't fit after all, the rest of its records is dropped, and the next round starts there. So no records have to wait between two calls. As soon as a stream uses the lanes, which have a lot of memory for themselves, its window gets 128 KB of room instead of 64: the rounds are longer then, and on Zen 5, pieces of 16 KB and more take 7% less time.

## Tests and results

**Checking.** Whatever the compressor makes is decoded by at least two other decoders. The decoder has to agree with zlib and with a simple one, for valid, damaged and random streams, in every version of the code for other CPUs, and with buffers that lie right beside memory that can't be accessed. Fuzzers, Miri and other kinds of CPUs come on top. [tests/README.md](../tests/README.md) explains all of it.

**Results.** [RESULTS.md](../RESULTS.md) has the fastest other libraries beside zmash on every CPU at hand, and lists what is below its goal, losses first. The full benchmark is going to list every area, size, level and machine, beside every other library, with the binary sizes and the unsafe code. A win is more than 3% faster at the same or smaller size. Scripts write both from raw numbers. [bench/README.md](../bench/README.md) explains how.
