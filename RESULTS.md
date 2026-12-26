# Results

How zmash does beside the fastest other libraries that compress and decompress DEFLATE, on every CPU at hand. [bench/cpus.py](bench/cpus.py) makes this page from the numbers in [bench/cpus](bench/cpus). [The design](docs/design.md) explains how the library works and [how the numbers are made](docs/design.md#how-the-numbers-are-made).

- [What to improve next](#what-to-improve-next)
- [All CPUs](#all-cpus)
- [Every level](#every-level)
- [Smallest output](#smallest-output)
- [Decompression](#decompression)
- [How to renew this page](#how-to-renew-this-page)

## What to improve next

Everything that is below [its goal](docs/design.md#where-it-stands) on any CPU: losses first, and in each part, what is furthest from its goal. "Now" is how many times as fast zmash is as the best other library whose output is at least as small, or at most 0.1% larger. The rows "others are faster, with larger output" look from the other side: at a level of another library, and at the fastest level of zmash whose output is as small. Where only level 9 is that small, as with levels 10 to 12 of libdeflate, the number is tiny, because level 9 is made for size alone. Something between levels 8 and 9 is planned. A row goes away when its goal is reached on all CPUs.

<!-- cpus.py improve -->
### Losses: another library is faster

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 1 | Compression, 64 bytes: others are faster, with larger output | Ryzen 7 9800X3D | **0.0019×** | a win | libdeflate + PRs -1, ratio 1.18 | 6 of 13 CPUs |
| 2 | Compression, 4 KB: others are faster, with larger output | Apple M4 | **0.047×** | a win | libdeflate + PRs -10, ratio 2.23 | every CPU |
| 3 | Compression, files of 1 MB: others are faster, with larger output | Apple M4 | **0.082×** | a win | libdeflate + PRs -10, ratio 2.93 | 9 of 13 CPUs |
| 4 | Compression, 256 bytes: others are faster, with larger output | Xeon 6975P-C | **0.23×** | a win | ISA-L -0, ratio 1.04 | 11 of 13 CPUs |
| 5 | Compression, 1 KB: others are faster, with larger output | EPYC 7763 | **0.30×** | a win | ISA-L -0, ratio 1.40 | 7 of 13 CPUs |
| 6 | Decompression, 4 KB | Core i7-8700B | **0.92×** | 1.5× | libdeflate + PRs | every CPU |
| 7 | Compression, 4 KB, level 1 | Core i7-8700B | **0.94×** | 1.5× | libdeflate + PRs -1 | 8 of 13 CPUs |
| 8 | Checksums, CRC-32, 1 KB | Apple M1 | **0.92×** | a win | libdeflate | Ryzen 7 9800X3D, Apple M4, Core i5-12400T |
| 9 | Checksums, Adler-32, 64 bytes | Cortex-A76 | **0.92×** | a win | ISA-L | Ryzen 7 9800X3D, Core i5-12400T |
| 10 | Checksums, Adler-32, 1 KB | Cortex-A72 | **0.96×** | a win | libdeflate | Cortex-A76, Core i5-12400T |

### Ties: within 3% of the best other library

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 11 | Decompression, 64 KB | Cortex-A72 | **0.98×** | 1.7× | libdeflate | 11 of 13 CPUs |
| 12 | Decompression, files of 1 MB | Cortex-A76 | **1.02×** | 1.7× | libdeflate + PRs | 12 of 13 CPUs |
| 13 | Checksums, CRC-32, 1 MB | Ryzen 7 9800X3D | **0.98×** | 1.5× | zlib-ng | Apple M1, Core i5-12400T |
| 14 | Decompression, 1 KB | Core i7-8700B | **0.99×** | 1.5× | libdeflate + PRs | every CPU |
| 15 | Checksums, Adler-32, 1 MB | Cortex-A72 | **1.00×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>12 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 16 | Compression, 64 bytes, level 1 | EPYC 9V45 | **1.76×** | 5× | libdeflate + PRs -1 | every CPU |
| 17 | Compression, 64 bytes, level 8 | Xeon 6975P-C | **1.78×** | 5× | libdeflate + PRs -1 | every CPU |
| 18 | Checksums, Adler-32, 1 to 64 bytes | Ryzen 7 9800X3D | **1.22×** | 2× | libdeflate | Cortex-A72, Core i5-12400T |
| 19 | Checksums, CRC-32, 1 to 64 bytes | Core i5-12400T | **1.23×** | 2× | crc-fast | Cortex-A72, Cortex-A76 |
| 20 | Compression, 256 bytes, level 1 | EPYC 7763 | **1.07×** | 1.5× | libdeflate + PRs -1 | 7 of 13 CPUs |
| 21 | Decompression in pieces, Pieces of 64 KB | Cortex-A72 | **1.09×** | 1.5× | dougallj's zlib | Cortex-A76 |
| 22 | Decompression in pieces, Pieces of 1 KB | Ryzen 7 9800X3D | **1.09×** | 1.5× | ISA-L | Core i5-12400T, Cortex-A72 |
| 23 | Decompression in pieces, Pieces of 4 KB | Cortex-A72 | **1.21×** | 1.5× | dougallj's zlib | Ryzen 7 9800X3D |
| 24 | Checksums, Adler-32, 1 to 1024 bytes | Core i5-12400T | **1.04×** | 1.2× | libdeflate | Cortex-A72 |
| 25 | Decompression, 256 bytes | Core i7-8700B | **1.32×** | 1.5× | libdeflate + PRs | Neoverse N2, EPYC 9V74 |
| 26 | Checksums, CRC-32, 1 to 1024 bytes | Cortex-A72 | **1.07×** | 1.2× | dougallj's zlib | Cortex-A76 |
| 27 | Decompression, 64 bytes | Core i7-8700B | **1.48×** | 1.5× | libdeflate | only there |

</details>
<!-- end -->

### Not in this test

- Files of very long matches at level 1: other libraries can be faster (see [the design](docs/design.md#5-long-matches-one-finder-for-levels-1-to-8)).
- CPUs without AVX2 or NEON. On a Core i5-12400T with SSE2 alone, decompression has 95% of libdeflate's speed with 64 KB and more, and is faster from 4 KB down. Compression has a smaller lead there: with files of 1 MB, about 1.5× at levels 1 to 3, and 2× at levels 4 to 8. With 4 KB at level 1, libdeflate + PRs is 1.2 times as fast, with smaller output.

### Not about speed

| What | Now | Goal |
|---|---|---|
| Smallest output, files of 1 MB | in total, smaller than with any single setting of another library but ECT's slowest one, but not than the best of all their settings for [each file](#smallest-output) | smaller with every file |
| Size of the library, x86-64 | 76 KB | at most 78 KB with everything that is planned |
| Size of the library, macOS | 60 KB | less than libdeflate, which has 52 KB |

## All CPUs

<!-- cpus.py cpus -->
**x86-64**

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/cpus-x86-dark.svg"><img alt="How many times as fast zmash is as the best other library, for each task and CPU, x86-64" src="docs/cpus-x86.svg"></picture>

**64-bit ARM**

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/cpus-arm-dark.svg"><img alt="How many times as fast zmash is as the best other library, for each task and CPU, 64-bit ARM" src="docs/cpus-arm.svg"></picture>
<!-- end -->

<details><summary>The same as a table</summary>

<!-- cpus.py factors -->
| Times as fast as the best other library | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B |
|---|---:|---:|---:|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |  |  |  |
| Files of 1 MB | 1.62× | 1.65× | 1.41× | 1.22× | 1.75× | 1.60× | 1.39× |
| 64 KB | 1.68× | 1.72× | 1.39× | 1.18× | 1.69× | 1.68× | 1.32× |
| 4 KB | 1.26× | 1.28× | 1.02× | 0.98× | 1.20× | 1.21× | **0.92×** |
| 1 KB | 1.24× | 1.22× | 1.10× | 1.18× | 1.22× | 1.30× | 0.99× |
| 256 bytes | 1.62× | 1.63× | 1.50× | 1.62× | 1.62× | 1.59× | 1.32× |
| 64 bytes | 1.85× | 1.88× | 1.79× | 1.98× | 1.98× | 1.77× | 1.48× |
| **Decompression in pieces** |  |  |  |  |  |  |  |
| Pieces of 64 KB | 1.65× | - | - | - | 1.77× | - | - |
| Pieces of 4 KB | 1.46× | - | - | - | 1.56× | - | - |
| Pieces of 1 KB | 1.09× | - | - | - | 1.15× | - | - |
| **Compression, files of 1 MB** |  |  |  |  |  |  |  |
| Level 1 | 2.20× | 2.20× | 2.28× | 2.59× | 2.64× | 1.64× | 2.74× |
| Level 2 | 3.98× | 4.03× | 3.58× | 3.30× | 3.95× | 3.78× | 3.40× |
| Level 3 | 4.10× | 3.66× | 3.18× | 2.90× | 4.07× | 3.32× | 3.28× |
| Level 4 | 4.59× | 4.73× | 4.43× | 4.07× | 4.62× | 4.62× | 5.27× |
| Level 5 | 13.4× | 3.78× | 3.51× | 3.16× | 13.6× | 3.73× | 4.22× |
| Level 6 | 12.1× | 11.6× | 10.9× | 10.0× | 12.0× | 12.1× | 15.5× |
| Level 7 | 9.84× | 9.51× | 8.96× | 8.01× | 9.65× | 9.92× | 12.8× |
| Level 8 | 7.79× | 7.37× | 6.79× | 5.98× | 7.53× | 7.37× | 8.39× |
| Level 9 | smallest | - | - | - | smallest | - | - |
| **Compression, small inputs** |  |  |  |  |  |  |  |
| 4 KB, level 1 | 1.78× | 1.07× | 1.03× | **0.95×** | 1.73× | **0.96×** | **0.94×** |
| 1 KB, level 1 | 2.63× | 6.30× | 6.46× | 5.90× | 2.64× | 7.08× | 7.35× |
| 256 bytes, level 1 | 2.71× | 1.15× | 1.16× | 1.07× | 2.70× | 1.07× | 1.12× |
| 64 bytes, level 1 | 2.06× | 1.76× | 1.87× | 1.88× | 2.08× | 1.76× | 1.92× |
| 4 KB, level 8 | 4.16× | 4.08× | 4.01× | 3.67× | 4.70× | 4.41× | 4.32× |
| 1 KB, level 8 | 1012.5× | smallest | smallest | smallest | 958.4× | smallest | smallest |
| 256 bytes, level 8 | 1137.9× | smallest | smallest | smallest | 1032.7× | smallest | smallest |
| 64 bytes, level 8 | 2.03× | 1.79× | 1.88× | 1.84× | 2.15× | 1.78× | 1.94× |
| 4 KB, level 9 | 4.42× | - | - | - | 4.36× | - | - |
| 1 KB, level 9 | smallest | - | - | - | smallest | - | - |
| 256 bytes, level 9 | smallest | - | - | - | smallest | - | - |
| 64 bytes, level 9 | 7.53× | - | - | - | 9.63× | - | - |
| **Checksums** |  |  |  |  |  |  |  |
| CRC-32, 1 MB | 0.98× | - | - | - | 1.00× | - | - |
| CRC-32, 1 KB | 1.00× | - | - | - | 1.02× | - | - |
| CRC-32, 64 bytes | 1.15× | - | - | - | 1.17× | - | - |
| CRC-32, 1 to 1024 bytes | 1.37× | - | - | - | 1.27× | - | - |
| CRC-32, 1 to 64 bytes | 2.52× | - | - | - | 1.23× | - | - |
| Adler-32, 1 MB | 1.06× | - | - | - | 1.23× | - | - |
| Adler-32, 1 KB | 1.03× | - | - | - | 1.00× | - | - |
| Adler-32, 64 bytes | 0.99× | - | - | - | 1.01× | - | - |
| Adler-32, 1 to 1024 bytes | 1.31× | - | - | - | 1.04× | - | - |
| Adler-32, 1 to 64 bytes | 1.22× | - | - | - | 1.91× | - | - |

| Times as fast as the best other library | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |  |  |
| Files of 1 MB | 1.47× | 1.47× | 1.29× | 1.13× | 1.02× | 1.03× |
| 64 KB | 1.69× | 1.72× | 1.15× | 1.09× | 1.06× | 0.98× |
| 4 KB | 1.33× | 1.26× | **0.94×** | **0.93×** | 1.08× | 1.02× |
| 1 KB | 1.37× | 1.30× | 1.13× | 1.11× | 1.28× | 1.25× |
| 256 bytes | 1.91× | 1.77× | 1.50× | 1.49× | 1.69× | 1.62× |
| 64 bytes | 2.29× | 2.17× | 1.88× | 1.92× | 2.08× | 1.90× |
| **Decompression in pieces** |  |  |  |  |  |  |
| Pieces of 64 KB | 2.46× | 2.27× | - | - | 1.37× | 1.09× |
| Pieces of 4 KB | 2.47× | 2.30× | - | - | 1.64× | 1.21× |
| Pieces of 1 KB | 1.73× | 1.62× | - | - | 1.66× | 1.24× |
| **Compression, files of 1 MB** |  |  |  |  |  |  |
| Level 1 | 3.73× | 3.42× | 2.37× | 2.19× | 2.23× | 1.54× |
| Level 2 | 4.09× | 3.70× | 2.74× | 2.86× | 2.78× | 2.12× |
| Level 3 | 4.30× | 3.98× | 2.49× | 2.53× | 2.85× | 2.17× |
| Level 4 | 4.77× | 4.47× | 3.01× | 2.84× | 2.86× | 2.24× |
| Level 5 | 11.0× | 11.1× | 2.35× | 2.17× | 8.26× | 6.81× |
| Level 6 | 9.62× | 9.72× | 7.21× | 6.70× | 7.17× | 5.80× |
| Level 7 | 7.60× | 7.72× | 5.83× | 5.29× | 5.59× | 4.21× |
| Level 8 | 6.03× | 6.14× | 4.54× | 3.80× | 4.39× | 3.10× |
| Level 9 | smallest | smallest | - | - | smallest | smallest |
| **Compression, small inputs** |  |  |  |  |  |  |
| 4 KB, level 1 | 2.24× | 2.17× | 1.02× | 1.01× | 1.62× | 1.36× |
| 1 KB, level 1 | 2.99× | 2.93× | 6.54× | 6.03× | 2.42× | 2.05× |
| 256 bytes, level 1 | 2.90× | 2.87× | 1.18× | 1.12× | 2.36× | 2.14× |
| 64 bytes, level 1 | 2.56× | 2.53× | 1.78× | 1.88× | 2.45× | 2.50× |
| 4 KB, level 8 | 3.82× | 4.22× | 2.58× | 2.67× | 3.52× | 2.71× |
| 1 KB, level 8 | 1115.3× | 902.3× | smallest | smallest | 799.7× | 773.6× |
| 256 bytes, level 8 | 1233.8× | 1066.4× | smallest | smallest | 984.5× | 1036.4× |
| 64 bytes, level 8 | 2.56× | 2.53× | 1.81× | 1.89× | 2.45× | 2.52× |
| 4 KB, level 9 | 4.21× | 4.14× | - | - | 4.09× | 4.22× |
| 1 KB, level 9 | smallest | smallest | - | - | smallest | smallest |
| 256 bytes, level 9 | smallest | smallest | - | - | smallest | smallest |
| 64 bytes, level 9 | 9.56× | 9.17× | - | - | 10.6× | 15.0× |
| **Checksums** |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.07× | 0.99× | - | - | 1.47× | 1.08× |
| CRC-32, 1 KB | 1.01× | **0.92×** | - | - | 1.06× | 1.20× |
| CRC-32, 64 bytes | 1.14× | 1.16× | - | - | 1.14× | 1.08× |
| CRC-32, 1 to 1024 bytes | 1.65× | 1.57× | - | - | 1.09× | 1.07× |
| CRC-32, 1 to 64 bytes | 2.68× | 2.51× | - | - | 1.42× | 1.24× |
| Adler-32, 1 MB | 1.37× | 1.37× | - | - | 1.26× | 1.00× |
| Adler-32, 1 KB | 1.15× | 1.04× | - | - | 0.98× | **0.96×** |
| Adler-32, 64 bytes | 1.39× | 1.40× | - | - | **0.92×** | 1.15× |
| Adler-32, 1 to 1024 bytes | 1.53× | 1.49× | - | - | 1.38× | 1.12× |
| Adler-32, 1 to 64 bytes | 2.48× | 2.42× | - | - | 2.04× | 1.47× |
<!-- end -->

</details>

**Bold** in the table is a loss. Less than 3% in either direction is a tie, because that much can come from where the code happens to lie in memory. "Smallest" means that no other library in this test makes output that is as small, so there is nothing to compare the speed with.

A win at a level doesn't mean that nothing is faster: with small inputs, and on some CPUs with files of 1 MB, some other libraries are faster with larger output. The first part of the list above has those cases, too.

## Every level

<!-- cpus.py levels -->
<picture><source media="(prefers-color-scheme: dark)" srcset="docs/levels-dark.svg"><img alt="Speed and ratio of every level, with a chart for each of four CPUs" src="docs/levels.svg"></picture>
<!-- end -->

Files of 1 MB, sorted by the size of the output:

<!-- cpus.py level table -->
| MB/s | Ratio | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| libslz, level 1 | 1.892 | 841 | 727 | 608 | 532 | 707 | 638 | 491 | 906 | 660 | 684 | 642 | 363 | 174 |
| ISA-L, level 0 | 2.153 | 853 | 702 | 566 | 466 | 642 | 600 | 526 | 528 | 375 | 453 | 419 | 230 | 108 |
| zlib-ng, level 1 | 2.429 | 387 | 316 | 277 | 241 | 290 | 270 | 227 | 386 | 294 | 325 | 293 | 174 | 84 |
| ISA-L, level 1 | 2.450 | 856 | 702 | 573 | 474 | 666 | 649 | 448 | 378 | 288 | 256 | 243 | 131 | 77 |
| libdeflate + PRs, level 1 | 2.490 | 875 | 727 | 585 | 504 | 688 | 644 | 491 | 825 | 609 | 620 | 551 | 297 | 124 |
| ISA-L, level 2 | 2.503 | 816 | 672 | 543 | 460 | 629 | 613 | 452 | 338 | 259 | 253 | 240 | 129 | 71 |
| **zmash, level 1** | 2.510 | **1,145** | **942** | **702** | **542** | **851** | **774** | **503** | **1,214** | **850** | **659** | **553** | **314** | **108** |
| ISA-L, level 3 | 2.537 | 520 | 428 | 308 | 208 | 322 | 472 | 161 | 235 | 167 | 173 | 146 | 79 | 38 |
| zlib-ng, level 2 | 2.583 | 246 | 206 | 163 | 145 | 195 | 179 | 140 | 268 | 190 | 209 | 188 | 111 | 51 |
| libdeflate, level 1 | 2.585 | 317 | 268 | 239 | 209 | 250 | 242 | 183 | 326 | 248 | 278 | 253 | 141 | 70 |
| **zmash, level 2** | 2.624 | **987** | **821** | **615** | **475** | **736** | **676** | **431** | **1,034** | **726** | **572** | **482** | **273** | **93** |
| zlib-ng, level 3 | 2.643 | 229 | 187 | 159 | 137 | 175 | 162 | 112 | 231 | 174 | 175 | 155 | 91 | 44 |
| libdeflate + PRs, level 2 | 2.677 | 248 | 204 | 172 | 144 | 186 | 179 | 127 | 253 | 196 | 209 | 169 | 98 | 42 |
| libdeflate + PRs, level 3 | 2.707 | 220 | 180 | 153 | 130 | 169 | 161 | 89 | 227 | 175 | 184 | 151 | 89 | 38 |
| libdeflate + PRs, level 4 | 2.728 | 207 | 167 | 141 | 119 | 158 | 151 | 104 | 213 | 164 | 169 | 140 | 83 | 36 |
| zlib-ng, level 6 | 2.734 | 126 | 106 | 87 | 78 | 99 | 92 | 69 | 155 | 117 | 109 | 102 | 61 | 26 |
| **zmash, level 3** | 2.743 | **756** | **659** | **486** | **377** | **557** | **534** | **342** | **810** | **570** | **458** | **381** | **206** | **71** |
| zlib, level 6 | 2.780 | 42 | 36 | 28 | 25 | 33 | 30 | 25 | 48 | 35 | 36 | 34 | 20 | 8.9 |
| libdeflate + PRs, level 5 | 2.782 | 184 | 157 | 127 | 111 | 137 | 132 | 85 | 188 | 143 | 157 | 124 | 72 | 33 |
| zlib, level 9 | 2.803 | 20 | 17 | 13 | 12 | 15 | 14 | 11 | 24 | 17 | 17 | 16 | 9.1 | 4.2 |
| zlib-ng, level 9 | 2.810 | 57 | 48 | 40 | 36 | 47 | 42 | 35 | 74 | 57 | 51 | 49 | 30 | 12 |
| libdeflate + PRs, level 6 | 2.813 | 160 | 138 | 111 | 97 | 120 | 115 | 74 | 164 | 126 | 136 | 110 | 64 | 29 |
| libdeflate + PRs, level 7 | 2.827 | 132 | 113 | 90 | 80 | 101 | 96 | 60 | 131 | 102 | 108 | 91 | 52 | 24 |
| libdeflate + PRs, level 8 | 2.843 | 99 | 78 | 63 | 55 | 70 | 66 | 39 | 87 | 67 | 71 | 63 | 36 | 18 |
| libdeflate + PRs, level 9 | 2.844 | 82 | 67 | 54 | 46 | 60 | 57 | 30 | 75 | 57 | 60 | 54 | 31 | 16 |
| **zmash, level 4** | 2.845 | **455** | **370** | **281** | **222** | **321** | **305** | **206** | **418** | **301** | **214** | **180** | **104** | **40** |
| **zmash, level 5** | 2.858 | **390** | **296** | **222** | **172** | **275** | **246** | **165** | **353** | **256** | **168** | **137** | **87** | **33** |
| **zmash, level 6** | 2.875 | **352** | **292** | **217** | **168** | **243** | **233** | **152** | **308** | **225** | **163** | **131** | **75** | **28** |
| **zmash, level 7** | 2.883 | **287** | **239** | **178** | **134** | **195** | **191** | **125** | **244** | **179** | **132** | **103** | **59** | **20** |
| **zmash, level 8** | 2.890 | **227** | **185** | **135** | **100** | **152** | **142** | **82** | **193** | **142** | **103** | **74** | **46** | **15** |
| libdeflate + PRs, level 10 | 2.928 | 29 | 25 | 20 | 17 | 20 | 19 | 9.8 | 32 | 23 | 23 | 20 | 10 | 4.8 |
| libdeflate + PRs, level 11 | 2.934 | 22 | 19 | 15 | 13 | 15 | 15 | 5.9 | 24 | 17 | 17 | 14 | 7.7 | 3.4 |
| libdeflate + PRs, level 12 | 2.934 | 18 | 15 | 12 | 10 | 12 | 12 | 6.5 | 19 | 13 | 13 | 11 | 6.0 | 2.8 |
| Zopfli, level 15 | 2.940 | 0.46 | - | - | - | 0.36 | - | - | 0.54 | 0.38 | - | - | 0.17 | 0.08 |
| ECT, level 9 | 2.943 | 0.82 | - | - | - | 0.61 | - | - | 0.75 | 0.55 | - | - | 0.28 | 0.15 |
| **zmash, level 9** | 2.947 | **2.4** | - | - | - | **2.1** | - | - | **2.6** | **1.9** | - | - | **0.95** | **0.45** |
<!-- end -->

## Smallest output

Level 9 beside the strongest settings of the others, for 1 MB of each file. The smallest other output is the best one of libdeflate + PRs -12, 7-Zip -10, Zultra, Zopfli -15 and ECT -9, -10060 and -30250. That last one takes about 100 times as long as level 9.

<!-- cpus.py smallest -->
With 7 of 30 files, no other library's output is smaller. On average, the output is 0.06% larger than the best of all others for each file, and at most 0.39% larger (table.xml). In total over all files, level 9's output is larger than that of ECT -30250 (by 0.02%), and smaller than that of all other settings, by 0.08% (ECT -10060) to 1.41% (Zultra -1).

| File | Ratio | zmash, level 9 | Smallest other output | Made by | Difference |
|---|---:|---:|---:|---:|---:|
| dickens | 2.752 | 381,029 | 380,643 | ECT -30250 | **+0.10%** |
| mozilla | 3.635 | 288,462 | 288,059 | ECT -30250 | **+0.14%** |
| mr | 2.814 | 372,664 | 371,816 | ECT -30250 | **+0.23%** |
| nci | 11.668 | 89,871 | 89,843 | ECT -30250 | **+0.03%** |
| ooffice | 1.952 | 537,188 | 536,631 | ECT -30250 | **+0.10%** |
| osdb | 2.775 | 377,858 | 377,694 | ECT -10060 | **+0.04%** |
| reymont | 3.943 | 265,962 | 265,663 | ECT -30250 | **+0.11%** |
| samba | 8.491 | 123,493 | 123,696 | ECT -10060 | -0.16% |
| sao | 1.375 | 762,343 | 761,724 | ECT -30250 | **+0.08%** |
| webster | 3.507 | 298,954 | 298,699 | ECT -9 | **+0.09%** |
| x-ray | 1.425 | 735,902 | 739,967 | ECT -10060 | -0.55% |
| xml | 29.030 | 36,120 | 36,062 | ECT -10060 | **+0.16%** |
| base64 | 1.324 | 791,806 | 791,719 | ECT -30250 | **+0.01%** |
| csv | 3.524 | 297,589 | 297,243 | ECT -30250 | **+0.12%** |
| dna | 3.608 | 290,604 | 291,703 | ECT -30250 | -0.38% |
| hex | 1.956 | 536,007 | 535,809 | libdeflate + PRs -12 | **+0.04%** |
| html | 11.604 | 90,367 | 90,348 | ECT -10060 | **+0.02%** |
| jsonrec | 8.216 | 127,619 | 127,395 | ECT -30250 | **+0.18%** |
| log | 5.081 | 206,374 | 206,057 | ECT -10060 | **+0.15%** |
| manual | 8.321 | 126,012 | 125,790 | ECT -30250 | **+0.18%** |
| period1000 | 171.954 | 6,098 | 6,118 | Zopfli -15 | -0.33% |
| period256 | 241.552 | 4,341 | 4,351 | ECT -10060 | -0.23% |
| period7 | 675.194 | 1,553 | 1,553 | ECT -10060 | +0.00% |
| program | 3.199 | 327,801 | 327,024 | ECT -30250 | **+0.24%** |
| python | 4.656 | 225,214 | 224,855 | ECT -30250 | **+0.16%** |
| table.csv | 7.953 | 131,846 | 131,360 | ECT -30250 | **+0.37%** |
| table.json | 15.805 | 66,343 | 66,183 | ECT -30250 | **+0.24%** |
| table.xml | 23.618 | 44,397 | 44,224 | ECT -30250 | **+0.39%** |
| words | 3.062 | 125,980 | 125,766 | ECT -30250 | **+0.17%** |
| zeros | 1015.078 | 1,033 | 1,033 | ECT -10060 | +0.00% |
<!-- end -->

The first 12 files are parts of the Silesia corpus. [bench/corpus.py](bench/corpus.py) generates the others.

## Decompression

Files of 1 MB, compressed by zlib -6:

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **2,685** | **2,195** | **1,549** | **1,094** | **1,996** | **1,906** | **1,318** | **3,163** | **2,156** | **1,538** | **1,280** | **734** | **346** |
| libdeflate + PRs | 1,662 | 1,328 | 1,100 | 897 | 1,132 | 1,193 | 943 | 2,152 | 1,468 | 1,192 | 1,125 | 717 | 335 |
| libdeflate | 1,402 | 1,151 | 968 | 875 | 1,141 | 1,060 | 951 | 1,496 | 1,141 | 1,189 | 1,130 | 717 | 327 |
| zlib-ng | 1,221 | 984 | 892 | 762 | 953 | 899 | 817 | 1,299 | 966 | 1,015 | 964 | 563 | 313 |
| ISA-L | 1,313 | 1,050 | 948 | 808 | 987 | 920 | 831 | 428 | 320 | 489 | 463 | 276 | 138 |
| zlib | 595 | 471 | 438 | 377 | 449 | 425 | 399 | 581 | 434 | 488 | 471 | 283 | 159 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **642** | **534** | **423** | **346** | **484** | **435** | **278** | **761** | **493** | **492** | **426** | **270** | **142** |
| zlib-ng | 347 | 283 | 236 | 174 | 245 | 246 | 126 | 332 | 227 | 262 | 222 | 128 | 75 |
| libdeflate | 317 | 262 | 226 | 168 | 236 | 197 | 188 | 302 | 221 | 220 | 220 | 130 | 70 |
| libdeflate + PRs | 318 | 261 | 225 | 168 | 234 | 198 | 186 | 274 | 203 | 221 | 220 | 130 | 71 |
| zlib | 283 | 226 | 190 | 137 | 196 | 191 | 66 | 230 | 166 | 201 | 170 | 92 | 63 |
| ISA-L | 208 | 135 | 106 | 83 | 146 | 153 | 69 | 110 | 83 | 137 | 112 | 59 | 22 |

1 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **548** | **443** | **374** | **306** | **424** | **378** | **282** | **643** | **434** | **384** | **358** | **259** | **148** |
| libdeflate | 427 | 358 | 336 | 257 | 345 | 289 | 279 | 469 | 334 | 339 | 321 | 200 | 116 |
| libdeflate + PRs | 424 | 357 | 333 | 256 | 340 | 286 | 282 | 457 | 325 | 340 | 321 | 201 | 117 |
| zlib-ng | 360 | 301 | 279 | 214 | 280 | 273 | 201 | 415 | 281 | 314 | 279 | 161 | 92 |
| ISA-L | 323 | 260 | 245 | 197 | 261 | 247 | 188 | 190 | 137 | 223 | 196 | 114 | 59 |
| zlib | 241 | 206 | 182 | 149 | 182 | 176 | 136 | 256 | 175 | 201 | 186 | 109 | 61 |

4 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **924** | **763** | **594** | **448** | **676** | **624** | **437** | **1,135** | **718** | **564** | **522** | **376** | **210** |
| libdeflate | 725 | 596 | 577 | 457 | 563 | 514 | 472 | 851 | 570 | 597 | 559 | 348 | 206 |
| libdeflate + PRs | 722 | 594 | 583 | 456 | 562 | 515 | 472 | 832 | 562 | 599 | 559 | 349 | 206 |
| zlib-ng | 644 | 542 | 507 | 398 | 495 | 477 | 387 | 804 | 513 | 557 | 503 | 294 | 174 |
| ISA-L | 625 | 502 | 470 | 380 | 475 | 453 | 363 | 274 | 195 | 315 | 282 | 166 | 88 |
| zlib | 384 | 316 | 290 | 242 | 284 | 274 | 239 | 430 | 279 | 321 | 297 | 177 | 100 |
<!-- end -->

</details>

## The CPUs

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

**Sizes at random.** If all messages have the same size, a CPU learns when each one ends, and never guesses wrong. That flatters every checksum. Real messages have different sizes, so there are also tests with 1 to 64 and 1 to 1024 bytes at random, in another order in each round. The servers and the Core i7 still have to time this version. So checksums and decompression in pieces have a dash there, and small inputs are compressed faster than their columns say.

Not measured here: CPUs without AVX2 or NEON, large files, other kinds of data, and libraries that are rarely the fastest, such as miniz_oxide and QPL, and zlib-rs except for decompression in pieces.

## How to renew this page

```sh
TAGS="gccn clangn" bench/setup.sh ~/bench-data all   # once for each machine: the other libraries, built for its CPU, and the test data
bench/cpus.sh >raw.tsv               # on each machine, about five minutes
bench/cpus.py add zen5 raw.tsv       # its name, from the list in cpus.py
bench/cpus.sh files >files.tsv       # on any machine, about ten minutes: the smallest output of each file
bench/cpus.py add files files.tsv
bench/cpus.py                        # writes this page, the tables in docs/design.md, and the pictures
```
