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
| 4 | Compression, 4 KB: others are faster, with larger output | Core i5-12400T | **0.61×** | a win | libslz -1, ratio 1.52 | every CPU |
| 5 | Compression, 4 KB, level 1 | Core i5-12400T | **0.93×** | 1.5× | libdeflate + #501 -1 | every CPU |
| 6 | Checksums, Adler-32, 64 bytes | Core i5-12400T | **0.84×** | a win | libdeflate | Apple M1, Apple M4 |
| 7 | Checksums, CRC-32, 1 KB | Apple M1 | **0.89×** | a win | libdeflate | every CPU |
| 8 | Checksums, Adler-32, 1 KB | Ryzen 7 9800X3D | **0.92×** | a win | zlib-ng | Core i5-12400T, Apple M1 |
| 9 | Checksums, CRC-32, 1 MB | Apple M1 | **0.96×** | a win | crc-fast | Ryzen 7 9800X3D, Core i5-12400T |
| 10 | Checksums, Adler-32, 1 MB | Ryzen 7 9800X3D | **0.96×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>8 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 11 | Compression, 64 bytes, level 1 | Ryzen 7 9800X3D | **1.77×** | 5× | libdeflate + #501 -1 | every CPU |
| 12 | Compression, 64 bytes, level 8 | Ryzen 7 9800X3D | **1.80×** | 5× | libdeflate + #501 -1 | every CPU |
| 13 | Compression, 256 bytes, level 1 | Core i5-12400T | **1.06×** | 1.5× | libdeflate + #501 -1 | every CPU |
| 14 | Decompression, 1 KB | Apple M1 | **1.08×** | 1.5× | libdeflate | every CPU |
| 15 | Decompression, 4 KB | Core i5-12400T | **1.14×** | 1.5× | libdeflate + #488 | every CPU |
| 16 | Decompression, files of 1 MB | Ryzen 7 9800X3D | **1.60×** | 1.9× | libdeflate + #488 | Apple M1 |
| 17 | Decompression, 64 KB | Ryzen 7 9800X3D | **1.66×** | 1.9× | libdeflate | Core i5-12400T |
| 18 | Decompression, 256 bytes | Apple M1 | **1.49×** | 1.5× | libdeflate | only there |

</details>
<!-- end -->

### Not in this test

- Level 1 on ARM servers (Neoverse N2 and V3): only 4 to 10% faster than #501.
- Files of very long matches at level 1: other libraries can be faster (see [the design](docs/design.md#5-long-matches-one-finder-for-all-levels)).
- CPUs without AVX2 or NEON: the lead is smaller.

### Not about speed

| What | Now | Goal |
|---|---|---|
| Smallest output, files of 1 MB | a ratio of 2.883 at level 8 | more than ECT, which has 2.943 with -9 |
| Size of the library, x86-64 | 76 KB | 72 KB |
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
| Files of 1 MB | 1.60× | 1.74× | 1.50× | 1.46× |
| 64 KB | 1.66× | 1.67× | 1.69× | 1.71× |
| 4 KB | 1.27× | 1.14× | 1.26× | 1.15× |
| 1 KB | 1.24× | 1.14× | 1.27× | 1.08× |
| 256 bytes | 1.65× | 1.52× | 1.75× | 1.49× |
| 64 bytes | 1.87× | 1.91× | 2.06× | 1.91× |
| **Compression, files of 1 MB** |  |  |  |  |
| Level 1 | 2.15× | 2.56× | 3.59× | 3.32× |
| Level 2 | 3.93× | 3.87× | 3.95× | 3.63× |
| Level 3 | 3.51× | 3.39× | 3.52× | 3.25× |
| Level 4 | 4.68× | 4.42× | 4.57× | 4.32× |
| Level 5 | 3.72× | 3.63× | 3.69× | 3.55× |
| Level 6 | 14.1× | 13.8× | 12.0× | 11.5× |
| Level 7 | 11.6× | 11.5× | 9.59× | 9.18× |
| Level 8 | 9.03× | 8.55× | 7.24× | 6.96× |
| **Compression, small inputs** |  |  |  |  |
| 4 KB, level 1 | 1.05× | **0.93×** | 1.26× | 1.22× |
| 1 KB, level 1 | 6.76× | 7.27× | 8.97× | 6.85× |
| 256 bytes, level 1 | 1.15× | 1.06× | 1.46× | 1.24× |
| 64 bytes, level 1 | 1.77× | 1.89× | 2.07× | 2.04× |
| 4 KB, level 8 | 4.57× | 4.65× | 3.78× | 3.98× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 1.80× | 1.90× | 2.08× | 2.04× |
| **Checksums** |  |  |  |  |
| CRC-32, 1 MB | 0.99× | 1.00× | 1.08× | **0.96×** |
| CRC-32, 1 KB | 1.03× | 1.02× | **0.91×** | **0.89×** |
| CRC-32, 64 bytes | 1.16× | 1.33× | **0.78×** | **0.54×** |
| Adler-32, 1 MB | **0.96×** | 1.22× | 1.37× | 1.38× |
| Adler-32, 1 KB | **0.92×** | 0.99× | 1.12× | 1.01× |
| Adler-32, 64 bytes | 1.04× | **0.84×** | 1.02× | 1.00× |
<!-- end -->

</details>

**Bold** in the table is a loss. Less than 3% in either direction is a tie, because that much can come from where the code happens to lie in memory. "Smallest" means that no other library in this test makes output that is as small, so there is nothing to compare the speed with.

A win at a level doesn't mean that nothing is faster: with small inputs, some other libraries are faster with larger output. The first part of the list above has those cases, too.

## Every level

<!-- cpus.py levels -->
<picture><source media="(prefers-color-scheme: dark)" srcset="docs/levels-dark.svg"><img alt="Speed and ratio of every level on four CPUs" src="docs/levels.svg"></picture>
<!-- end -->

Files of 1 MB, sorted by the size of the output:

<!-- cpus.py level table -->
| MB/s | Ratio | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|---:|
| libslz, level 1 | 1.892 | 851 | 707 | 910 | 661 |
| ISA-L, level 0 | 2.153 | 866 | 642 | 532 | 375 |
| zlib-ng, level 1 | 2.429 | 393 | 291 | 390 | 294 |
| ISA-L, level 1 | 2.450 | 854 | 661 | 383 | 288 |
| libdeflate + #501, level 1 | 2.490 | 885 | 688 | 833 | 609 |
| ISA-L, level 2 | 2.503 | 821 | 632 | 341 | 260 |
| **zmash, level 1** | 2.509 | **1,120** | **827** | **1,178** | **826** |
| ISA-L, level 3 | 2.537 | 522 | 323 | 236 | 167 |
| zlib-ng, level 2 | 2.583 | 248 | 195 | 269 | 190 |
| libdeflate, level 1 | 2.585 | 318 | 250 | 328 | 248 |
| **zmash, level 2** | 2.625 | **983** | **723** | **1,002** | **707** |
| zlib-ng, level 3 | 2.643 | 225 | 176 | 233 | 174 |
| libdeflate + #501, level 2 | 2.677 | 250 | 187 | 254 | 195 |
| **zmash, level 3** | 2.690 | **781** | **572** | **814** | **570** |
| libdeflate + #501, level 3 | 2.707 | 223 | 169 | 231 | 175 |
| libdeflate + #501, level 4 | 2.728 | 208 | 158 | 215 | 164 |
| zlib-ng, level 6 | 2.734 | 128 | 100 | 158 | 116 |
| zlib, level 6 | 2.780 | 43 | 33 | 48 | 34 |
| libdeflate + #501, level 5 | 2.782 | 186 | 137 | 192 | 144 |
| zlib, level 9 | 2.803 | 21 | 15 | 25 | 17 |
| zlib-ng, level 9 | 2.810 | 57 | 47 | 76 | 57 |
| libdeflate + #501, level 6 | 2.813 | 163 | 120 | 166 | 126 |
| libdeflate + #501, level 7 | 2.827 | 133 | 101 | 133 | 101 |
| **zmash, level 4** | 2.831 | **450** | **307** | **409** | **292** |
| libdeflate + #501, level 8 | 2.843 | 96 | 70 | 90 | 68 |
| **zmash, level 5** | 2.843 | **358** | **252** | **330** | **240** |
| libdeflate + #501, level 9 | 2.844 | 83 | 60 | 76 | 57 |
| **zmash, level 6** | 2.862 | **352** | **240** | **305** | **223** |
| **zmash, level 7** | 2.870 | **291** | **200** | **245** | **178** |
| **zmash, level 8** | 2.883 | **225** | **149** | **185** | **135** |
| libdeflate + #501, level 10 | 2.928 | 25 | 17 | 25 | 19 |
| libdeflate + #501, level 11 | 2.934 | 20 | 14 | 20 | 15 |
| libdeflate + #501, level 12 | 2.934 | 17 | 12 | 16 | 12 |
<!-- end -->

## Decompression

Files of 1 MB, compressed by zlib -6:

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **2,409** | **1,987** | **3,205** | **2,142** |
| libdeflate + #488 | 1,508 | 1,128 | 2,135 | 1,467 |
| libdeflate | 1,357 | 1,143 | 1,487 | 1,141 |
| zlib-ng | 1,161 | 959 | 1,311 | 966 |
| ISA-L | 1,261 | 986 | 431 | 320 |
| zlib | 561 | 448 | 582 | 434 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **633** | **463** | **695** | **435** |
| zlib-ng | 338 | 243 | 337 | 228 |
| libdeflate | 317 | 235 | 306 | 221 |
| libdeflate + #488 | 316 | 233 | 276 | 203 |
| zlib | 273 | 196 | 231 | 166 |
| ISA-L | 211 | 146 | 111 | 83 |

1 KB:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **544** | **398** | **596** | **363** |
| libdeflate | 438 | 342 | 468 | 334 |
| libdeflate + #488 | 434 | 343 | 451 | 325 |
| zlib-ng | 375 | 281 | 422 | 280 |
| ISA-L | 332 | 261 | 191 | 138 |
| zlib | 250 | 182 | 254 | 175 |

4 KB:

| MB/s | Ryzen 7 9800X3D | Core i5-12400T | Apple M4 | Apple M1 |
|---|---:|---:|---:|---:|
| **zmash** | **948** | **644** | **1,069** | **659** |
| libdeflate | 744 | 566 | 848 | 571 |
| libdeflate + #488 | 739 | 565 | 826 | 562 |
| zlib-ng | 672 | 502 | 796 | 513 |
| ISA-L | 642 | 481 | 273 | 195 |
| zlib | 396 | 286 | 429 | 279 |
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
