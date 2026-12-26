# Results

How zmash does beside the fastest other libraries that compress and decompress DEFLATE, on every CPU at hand. [bench/cpus.py](bench/cpus.py) makes this page from the numbers in [bench/cpus](bench/cpus). [The design](docs/design.md) explains how the library works and [how the numbers are made](docs/design.md#how-the-numbers-are-made).

- [What to improve next](#what-to-improve-next)
- [All CPUs](#all-cpus)
- [Every level](#every-level)
- [Decompression](#decompression)
- [How to renew this page](#how-to-renew-this-page)

## What to improve next

Everything that is below [its goal](docs/design.md#where-it-stands) on any CPU: losses first, and in each part, what is furthest from its goal. "Now" is how many times as fast zmash is as the best other library whose output is at least as small. A row goes away when its goal is reached on all CPUs.

<!-- cpus.py improve -->
### Losses: another library is faster

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 1 | Compression, 256 bytes: others are faster, with larger output | Core i5-12400T | **0.23×** | a win | ISA-L -0, ratio 1.04 | every CPU |
| 2 | Compression, 1 KB: others are faster, with larger output | Core i5-12400T | **0.31×** | a win | ISA-L -0, ratio 1.40 | every CPU |
| 3 | Checksums, CRC-32, 64 bytes | Apple M1 | **0.54×** | a win | zlib-ng | Apple M4 |
| 4 | Compression, 4 KB: others are faster, with larger output | Core i5-12400T | **0.62×** | a win | libslz -1, ratio 1.52 | every CPU |
| 5 | Compression, 4 KB, level 1 | Core i5-12400T | **0.93×** | 1.5× | libdeflate + PRs -1 | every CPU |
| 6 | Checksums, Adler-32, 64 bytes | Core i5-12400T | **0.83×** | a win | libdeflate | Ryzen 7 9800X3D, Apple M1 |
| 7 | Checksums, Adler-32, 1 KB | Ryzen 7 9800X3D | **0.84×** | a win | zlib-ng | Core i5-12400T, Apple M1 |
| 8 | Checksums, CRC-32, 1 KB | Apple M1 | **0.89×** | a win | libdeflate | Apple M4, Core i5-12400T |
| 9 | Checksums, CRC-32, 1 MB | Apple M1 | **0.96×** | a win | crc-fast | Ryzen 7 9800X3D, Core i5-12400T |
| 10 | Checksums, Adler-32, 1 MB | Ryzen 7 9800X3D | **0.96×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>8 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 11 | Compression, 64 bytes, level 1 | Ryzen 7 9800X3D | **1.72×** | 5× | libdeflate + PRs -1 | every CPU |
| 12 | Compression, 64 bytes, level 8 | Ryzen 7 9800X3D | **1.78×** | 5× | libdeflate + PRs -1 | every CPU |
| 13 | Compression, 256 bytes, level 1 | Core i5-12400T | **1.06×** | 1.5× | libdeflate + PRs -1 | every CPU |
| 14 | Decompression, 1 KB | Apple M1 | **1.09×** | 1.5× | libdeflate | every CPU |
| 15 | Decompression, 4 KB | Core i5-12400T | **1.11×** | 1.5× | libdeflate + PRs | every CPU |
| 16 | Decompression, files of 1 MB | Ryzen 7 9800X3D | **1.62×** | 1.9× | libdeflate + PRs | every CPU |
| 17 | Decompression, 64 KB | Ryzen 7 9800X3D | **1.71×** | 1.9× | libdeflate | Core i5-12400T |
| 18 | Decompression, 256 bytes | Apple M1 | **1.49×** | 1.5× | libdeflate | only there |

</details>
<!-- end -->

### Not in this test

- Level 1 on ARM servers (Neoverse N2 and V3): only 4 to 10% faster than libdeflate + PRs.
- Files of very long matches at level 1: other libraries can be faster (see [the design](docs/design.md#5-long-matches-one-finder-for-all-levels)).
- CPUs without AVX2 or NEON: the lead is smaller.

### Not about speed

| What | Now | Goal |
|---|---|---|
| Smallest output, files of 1 MB | a ratio of 2.883 at level 8 | more than ECT, which has 2.943 with -9, and 2.946 with its strongest settings |
| Size of the library, x86-64 | 76 KB | at most 78 KB with everything that is planned |
| Decompression in pieces | planned | faster than ISA-L and zlib-ng |

## All CPUs

<!-- cpus.py cpus -->
<picture><source media="(prefers-color-scheme: dark)" srcset="docs/cpus-dark.svg"><img alt="How many times as fast zmash is as the best other library, for each task and CPU" src="docs/cpus.svg"></picture>
<!-- end -->

<details><summary>The same as a table</summary>

<!-- cpus.py factors -->
| Times as fast as the best other library | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |
| Files of 1 MB | 1.62× | 1.62× | 1.50× | 1.47× |
| 64 KB | 1.71× | 1.53× | 1.66× | 1.72× |
| 4 KB | 1.27× | 1.11× | 1.28× | 1.16× |
| 1 KB | 1.25× | 1.14× | 1.28× | 1.09× |
| 256 bytes | 1.63× | 1.52× | 1.74× | 1.49× |
| 64 bytes | 1.85× | 1.91× | 2.13× | 1.92× |
| **Compression, files of 1 MB** |  |  |  |  |
| Level 1 | 2.19× | 2.57× | 3.58× | 3.32× |
| Level 2 | 3.99× | 3.91× | 3.95× | 3.62× |
| Level 3 | 3.59× | 3.39× | 3.53× | 3.24× |
| Level 4 | 4.66× | 4.45× | 4.60× | 4.34× |
| Level 5 | 3.72× | 3.65× | 3.76× | 3.56× |
| Level 6 | 11.7× | 12.0× | 9.45× | 9.62× |
| Level 7 | 9.67× | 9.91× | 7.58× | 7.70× |
| Level 8 | 7.49× | 7.35× | 5.71× | 5.83× |
| **Compression, small inputs** |  |  |  |  |
| 4 KB, level 1 | 1.04× | **0.93×** | 1.23× | 1.20× |
| 1 KB, level 1 | 6.37× | 7.09× | 8.18× | 6.53× |
| 256 bytes, level 1 | 1.16× | 1.06× | 1.47× | 1.23× |
| 64 bytes, level 1 | 1.72× | 1.88× | 2.06× | 2.03× |
| 4 KB, level 8 | 4.11× | 4.36× | 3.19× | 3.58× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 1.78× | 1.86× | 2.08× | 2.03× |
| **Checksums** |  |  |  |  |
| CRC-32, 1 MB | 1.00× | 1.00× | 1.05× | **0.96×** |
| CRC-32, 1 KB | 1.05× | 1.02× | **0.93×** | **0.89×** |
| CRC-32, 64 bytes | 1.16× | 1.32× | **0.74×** | **0.54×** |
| Adler-32, 1 MB | **0.96×** | 1.26× | 1.38× | 1.37× |
| Adler-32, 1 KB | **0.84×** | 0.99× | 1.15× | 1.00× |
| Adler-32, 64 bytes | **0.94×** | **0.83×** | 1.04× | 1.00× |
<!-- end -->

</details>

**Bold** in the table is a loss. Less than 3% in either direction is a tie, because that much can come from where the code happens to lie in memory. "Smallest" means that no other library in this test makes output that is as small, so there is nothing to compare the speed with.

A win at a level doesn't mean that nothing is faster: with small inputs, some other libraries are faster with larger output. The first part of the list above has those cases, too.

## Every level

<!-- cpus.py levels -->
<picture><source media="(prefers-color-scheme: dark)" srcset="docs/levels-dark.svg"><img alt="Speed and ratio of every level, with a chart for each CPU" src="docs/levels.svg"></picture>
<!-- end -->

Files of 1 MB, sorted by the size of the output:

<!-- cpus.py level table -->
| MB/s | Ratio | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|---:|
| libslz, level 1 | 1.892 | 894 | 707 | 900 | 663 |
| ISA-L, level 0 | 2.153 | 884 | 643 | 526 | 375 |
| zlib-ng, level 1 | 2.429 | 401 | 290 | 386 | 294 |
| ISA-L, level 1 | 2.450 | 879 | 665 | 378 | 288 |
| libdeflate + PRs, level 1 | 2.490 | 906 | 688 | 825 | 610 |
| ISA-L, level 2 | 2.503 | 833 | 629 | 336 | 260 |
| **zmash, level 1** | 2.509 | **1,173** | **829** | **1,165** | **825** |
| ISA-L, level 3 | 2.537 | 535 | 323 | 235 | 167 |
| zlib-ng, level 2 | 2.583 | 254 | 195 | 268 | 190 |
| libdeflate, level 1 | 2.585 | 324 | 249 | 325 | 248 |
| **zmash, level 2** | 2.625 | **1,028** | **729** | **994** | **707** |
| zlib-ng, level 3 | 2.643 | 230 | 175 | 231 | 174 |
| libdeflate + PRs, level 2 | 2.677 | 257 | 186 | 251 | 195 |
| **zmash, level 3** | 2.690 | **825** | **572** | **803** | **569** |
| libdeflate + PRs, level 3 | 2.707 | 230 | 168 | 227 | 175 |
| libdeflate + PRs, level 4 | 2.728 | 214 | 158 | 213 | 164 |
| zlib-ng, level 6 | 2.734 | 131 | 100 | 153 | 116 |
| zlib, level 6 | 2.780 | 44 | 33 | 46 | 34 |
| libdeflate + PRs, level 5 | 2.782 | 195 | 137 | 188 | 143 |
| zlib, level 9 | 2.803 | 21 | 15 | 24 | 17 |
| zlib-ng, level 9 | 2.810 | 59 | 47 | 74 | 57 |
| libdeflate + PRs, level 6 | 2.813 | 172 | 120 | 164 | 126 |
| libdeflate + PRs, level 7 | 2.827 | 140 | 101 | 130 | 101 |
| **zmash, level 4** | 2.831 | **465** | **309** | **402** | **292** |
| libdeflate + PRs, level 8 | 2.843 | 100 | 69 | 87 | 67 |
| **zmash, level 5** | 2.843 | **371** | **254** | **328** | **240** |
| libdeflate + PRs, level 9 | 2.844 | 86 | 60 | 75 | 57 |
| **zmash, level 6** | 2.862 | **364** | **242** | **302** | **222** |
| **zmash, level 7** | 2.870 | **301** | **200** | **242** | **178** |
| **zmash, level 8** | 2.883 | **233** | **148** | **183** | **135** |
| libdeflate + PRs, level 10 | 2.928 | 31 | 20 | 32 | 23 |
| libdeflate + PRs, level 11 | 2.934 | 24 | 15 | 24 | 17 |
| libdeflate + PRs, level 12 | 2.934 | 19 | 12 | 19 | 13 |
<!-- end -->

## Decompression

Files of 1 MB, compressed by zlib -6:

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **2,693** | **1,852** | **3,206** | **2,160** |
| libdeflate + PRs | 1,665 | 1,131 | 2,144 | 1,468 |
| libdeflate | 1,410 | 1,142 | 1,480 | 1,140 |
| zlib-ng | 1,227 | 957 | 1,298 | 965 |
| ISA-L | 1,318 | 985 | 426 | 320 |
| zlib | 597 | 449 | 577 | 434 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **647** | **460** | **679** | **435** |
| zlib-ng | 349 | 241 | 320 | 226 |
| libdeflate | 321 | 233 | 296 | 220 |
| libdeflate + PRs | 318 | 231 | 267 | 202 |
| zlib | 283 | 194 | 227 | 165 |
| ISA-L | 215 | 136 | 107 | 83 |

1 KB:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **559** | **394** | **584** | **363** |
| libdeflate | 442 | 340 | 456 | 332 |
| libdeflate + PRs | 441 | 335 | 437 | 324 |
| zlib-ng | 382 | 274 | 407 | 280 |
| ISA-L | 341 | 258 | 185 | 136 |
| zlib | 255 | 180 | 250 | 174 |

4 KB:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **945** | **631** | **1,051** | **657** |
| libdeflate | 745 | 566 | 823 | 566 |
| libdeflate + PRs | 733 | 566 | 806 | 559 |
| zlib-ng | 682 | 495 | 790 | 510 |
| ISA-L | 648 | 478 | 268 | 194 |
| zlib | 395 | 286 | 418 | 276 |
<!-- end -->

</details>

## The CPUs

<!-- cpus.py machines -->
| CPU | Design | Kind | SIMD |
|---|---|---|---|
| Ryzen 7 9800X3D | Zen 5 | desktop | AVX-512 |
| Core i5-12400T | Alder Lake | desktop | AVX2 |
| Apple M4 | M4 | Mac mini | NEON |
| Apple M1 | M1 | MacBook Air | NEON |
<!-- end -->

Planned: servers with AMD EPYC, Intel Xeon and ARM Neoverse. Not measured here: CPUs without AVX2 or NEON, large files, other kinds of data, and libraries that are rarely the fastest, such as zlib-rs, miniz_oxide and QPL.

## How to renew this page

```sh
bench/setup.sh ~/bench-data          # once for each machine: the other libraries and the test data
bench/cpus.sh >raw.tsv               # on each machine, about three minutes
bench/cpus.py add zen5 raw.tsv       # its name, from the list in cpus.py
bench/cpus.py                        # writes this page, the tables in docs/design.md, and the pictures
```
