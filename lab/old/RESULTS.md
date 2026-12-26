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
| 1 | Compression, 64 bytes: others are faster, with larger output | Ryzen 7 9800X3D | **0.0019×** | a win | libdeflate + PRs -1, ratio 1.18 | 12 of 13 CPUs |
| 2 | Compression, 4 KB: others are faster, with larger output | Core i7-8700B | **0.029×** | a win | libdeflate + PRs -10, ratio 2.23 | every CPU |
| 3 | Compression, files of 1 MB: others are faster, with larger output | Apple M4 | **0.082×** | a win | libdeflate + PRs -10, ratio 2.93 | 12 of 13 CPUs |
| 4 | Compression, 256 bytes: others are faster, with larger output | EPYC 7763 | **0.24×** | a win | ISA-L -0, ratio 1.04 | 11 of 13 CPUs |
| 5 | Compression, 1 KB: others are faster, with larger output | EPYC 7763 | **0.30×** | a win | ISA-L -0, ratio 1.40 | only there |
| 6 | Compression, 4 KB, level 1 | EPYC 7763 | **0.95×** | 1.5× | libdeflate + PRs -1 | Cortex-A72, Core i7-8700B |
| 7 | Checksums, CRC-32, 64 bytes | Core i7-8700B | **0.79×** | a win | libdeflate | only there |
| 8 | Checksums, CRC-32, 1 to 1024 bytes | Core i7-8700B | **0.96×** | 1.2× | ISA-L | Cortex-A72, Cortex-A76, Neoverse N2 |
| 9 | Checksums, CRC-32, 1 KB | Core i7-8700B | **0.86×** | a win | ISA-L | 6 of 13 CPUs |
| 10 | Checksums, Adler-32, 64 bytes | EPYC 9V45 | **0.88×** | a win | zlib-ng | Cortex-A76, Ryzen 7 9800X3D, Core i5-12400T |
| 11 | Checksums, Adler-32, 1 KB | Cortex-A72 | **0.96×** | a win | libdeflate | Cortex-A76, Core i5-12400T, Neoverse N2 |

### Ties: within 3% of the best other library

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 12 | Checksums, CRC-32, 1 to 64 bytes | Core i7-8700B | **0.99×** | 2× | libdeflate | 6 of 13 CPUs |
| 13 | Decompression, 64 KB | Cortex-A72 | **0.98×** | 1.7× | libdeflate | 10 of 13 CPUs |
| 14 | Decompression, files of 1 MB | Cortex-A76 | **1.02×** | 1.7× | libdeflate + PRs | 12 of 13 CPUs |
| 15 | Decompression, 4 KB | EPYC 7763 | **0.98×** | 1.5× | libdeflate | every CPU |
| 16 | Checksums, CRC-32, 1 MB | Ryzen 7 9800X3D | **0.98×** | 1.5× | zlib-ng | 7 of 13 CPUs |
| 17 | Decompression in pieces, Pieces of 1 KB | Core i7-8700B | **0.99×** | 1.5× | ISA-L | 7 of 13 CPUs |
| 18 | Checksums, Adler-32, 1 MB | Cortex-A72 | **1.00×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>9 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 19 | Compression, 64 bytes, level 1 | EPYC 9V74 | **2.02×** | 5× | libdeflate + PRs -1 | every CPU |
| 20 | Compression, 64 bytes, level 8 | Ryzen 7 9800X3D | **2.03×** | 5× | libdeflate + PRs -1 | every CPU |
| 21 | Checksums, Adler-32, 1 to 64 bytes | Ryzen 7 9800X3D | **1.22×** | 2× | libdeflate | Cortex-A72, Neoverse N2, Core i5-12400T |
| 22 | Compression, 256 bytes, level 1 | EPYC 7763 | **1.07×** | 1.5× | libdeflate + PRs -1 | only there |
| 23 | Decompression in pieces, Pieces of 64 KB | Cortex-A72 | **1.09×** | 1.5× | dougallj's zlib | 5 of 13 CPUs |
| 24 | Decompression, 1 KB | Core i7-8700B | **1.14×** | 1.5× | libdeflate + PRs | every CPU |
| 25 | Decompression in pieces, Pieces of 4 KB | Cortex-A72 | **1.21×** | 1.5× | dougallj's zlib | Core i7-8700B, EPYC 9V74, Ryzen 7 9800X3D |
| 26 | Checksums, Adler-32, 1 to 1024 bytes | Core i5-12400T | **1.04×** | 1.2× | libdeflate | Cortex-A72 |
| 27 | Decompression, 256 bytes | Core i7-8700B | **1.45×** | 1.5× | libdeflate + PRs | only there |

</details>
<!-- end -->

### Not in this test

- Files of very long matches at level 1: other libraries can be faster (see [the design](docs/design.md#5-long-matches-one-finder-for-levels-1-to-9)).
- CPUs without AVX2 or NEON. On a Core i5-12400T with SSE2 alone, decompression has 95% of libdeflate's speed with 64 KB and more, and is faster from 4 KB down. Compression has a smaller lead there: with files of 1 MB, about 1.5× at levels 1 to 3, and 2× at levels 4 to 8. With 4 KB at level 1, libdeflate + PRs is 1.2 times as fast, with smaller output.

### Not about speed

| What | Now | Goal |
|---|---|---|
| Smallest output, files of 1 MB | in total, smaller than with any single setting of another library but ECT's slowest one, but not than the best of all their settings for [each file](#smallest-output) | smaller with every file |
| Size of the library, x86-64 | 78 KB | not larger, with everything that is planned |
| Size of the library, macOS | 62 KB | less than libdeflate, which has 52 KB |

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
| Files of 1 MB | 1.62× | 1.65× | 1.41× | 1.22× | 1.75× | 1.60× | 1.37× |
| 64 KB | 1.68× | 1.75× | 1.40× | 1.18× | 1.69× | 1.70× | 1.34× |
| 4 KB | 1.26× | 1.34× | 1.11× | 0.98× | 1.20× | 1.25× | 1.00× |
| 1 KB | 1.24× | 1.27× | 1.23× | 1.18× | 1.22× | 1.32× | 1.14× |
| 256 bytes | 1.62× | 1.61× | 1.59× | 1.62× | 1.62× | 1.74× | 1.45× |
| 64 bytes | 1.85× | 1.84× | 1.87× | 1.98× | 1.98× | 1.91× | 1.58× |
| **Decompression in pieces** |  |  |  |  |  |  |  |
| Pieces of 64 KB | 1.65× | 1.94× | 1.49× | - | 1.77× | 1.87× | 1.41× |
| Pieces of 4 KB | 1.46× | 1.58× | 1.29× | - | 1.56× | 1.59× | 1.26× |
| Pieces of 1 KB | 1.09× | 1.11× | 0.99× | - | 1.15× | 1.17× | 0.99× |
| **Compression, files of 1 MB** |  |  |  |  |  |  |  |
| Level 1 | 2.20× | 2.23× | 2.31× | 2.59× | 2.64× | 1.73× | 2.67× |
| Level 2 | 3.98× | 4.06× | 3.03× | 3.30× | 3.95× | 3.76× | 3.75× |
| Level 3 | 4.10× | 4.05× | 3.49× | 2.90× | 4.07× | 3.93× | 3.92× |
| Level 4 | 4.59× | 4.82× | 4.44× | 4.07× | 4.62× | 4.69× | 5.28× |
| Level 5 | 13.4× | 12.8× | 12.3× | 3.16× | 13.6× | 13.3× | 15.7× |
| Level 6 | 12.1× | 11.6× | 10.9× | 10.0× | 12.0× | 11.7× | 13.0× |
| Level 7 | 9.84× | 9.39× | 8.90× | 8.01× | 9.65× | 9.52× | 9.73× |
| Level 8 | 7.79× | 7.42× | 7.05× | 5.98× | 7.53× | 7.50× | 7.76× |
| Level 10 | smallest | smallest | smallest | - | smallest | smallest | smallest |
| **Compression, small inputs** |  |  |  |  |  |  |  |
| 4 KB, level 1 | 1.78× | 1.82× | 1.72× | **0.95×** | 1.73× | 1.78× | 1.48× |
| 1 KB, level 1 | 2.63× | 2.65× | 2.61× | 5.90× | 2.64× | 2.73× | 2.71× |
| 256 bytes, level 1 | 2.71× | 2.72× | 2.71× | 1.07× | 2.70× | 2.77× | 2.67× |
| 64 bytes, level 1 | 2.06× | 2.08× | 2.02× | 1.88× | 2.08× | 2.07× | 2.02× |
| 4 KB, level 8 | 4.16× | 4.21× | 4.05× | 3.67× | 4.70× | 4.51× | 4.66× |
| 1 KB, level 8 | 1012.5× | 940.5× | 898.4× | smallest | 958.4× | 954.3× | 1033.6× |
| 256 bytes, level 8 | 1137.9× | 1049.6× | 1024.8× | smallest | 1032.7× | 1028.4× | 1339.7× |
| 64 bytes, level 8 | 2.03× | 2.09× | 2.17× | 1.84× | 2.15× | 2.16× | 2.06× |
| 4 KB, level 10 | 4.42× | 3.77× | 3.91× | - | 4.36× | 4.37× | 2.15× |
| 1 KB, level 10 | smallest | smallest | smallest | - | smallest | smallest | smallest |
| 256 bytes, level 10 | smallest | smallest | smallest | - | smallest | smallest | smallest |
| 64 bytes, level 10 | 7.53× | 14.3× | 13.1× | - | 9.63× | 17.9× | 15.6× |
| **Checksums** |  |  |  |  |  |  |  |
| CRC-32, 1 MB | 0.98× | 1.00× | 1.00× | - | 1.00× | 0.99× | 1.00× |
| CRC-32, 1 KB | 1.00× | 1.00× | 1.05× | - | 1.02× | 1.04× | **0.86×** |
| CRC-32, 64 bytes | 1.15× | 1.22× | 1.26× | - | 1.17× | 1.39× | **0.79×** |
| CRC-32, 1 to 1024 bytes | 1.37× | 1.38× | 1.30× | - | 1.27× | 1.33× | **0.96×** |
| CRC-32, 1 to 64 bytes | 2.52× | 3.30× | 2.74× | - | 1.23× | 3.45× | 0.99× |
| Adler-32, 1 MB | 1.06× | 1.18× | 1.16× | - | 1.23× | 1.28× | 1.12× |
| Adler-32, 1 KB | 1.03× | 1.04× | 1.11× | - | 1.00× | 1.12× | 1.05× |
| Adler-32, 64 bytes | 0.99× | **0.88×** | 1.21× | - | 1.01× | 1.08× | 1.07× |
| Adler-32, 1 to 1024 bytes | 1.31× | 1.60× | 2.11× | - | 1.04× | 1.43× | 1.45× |
| Adler-32, 1 to 64 bytes | 1.22× | 3.17× | 4.32× | - | 1.91× | 2.65× | 2.18× |

| Times as fast as the best other library | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |  |  |
| Files of 1 MB | 1.47× | 1.47× | 1.26× | 1.10× | 1.02× | 1.03× |
| 64 KB | 1.69× | 1.72× | 1.16× | 1.08× | 1.06× | 0.98× |
| 4 KB | 1.33× | 1.26× | 1.11× | 1.10× | 1.08× | 1.02× |
| 1 KB | 1.37× | 1.30× | 1.35× | 1.31× | 1.28× | 1.25× |
| 256 bytes | 1.91× | 1.77× | 1.74× | 1.70× | 1.69× | 1.62× |
| 64 bytes | 2.29× | 2.17× | 2.07× | 2.11× | 2.08× | 1.90× |
| **Decompression in pieces** |  |  |  |  |  |  |
| Pieces of 64 KB | 2.46× | 2.27× | 1.61× | 1.29× | 1.37× | 1.09× |
| Pieces of 4 KB | 2.47× | 2.30× | 1.60× | 1.53× | 1.64× | 1.21× |
| Pieces of 1 KB | 1.73× | 1.62× | 1.64× | 1.56× | 1.66× | 1.24× |
| **Compression, files of 1 MB** |  |  |  |  |  |  |
| Level 1 | 3.73× | 3.42× | 2.31× | 2.20× | 2.23× | 1.54× |
| Level 2 | 4.09× | 3.70× | 2.67× | 2.87× | 2.78× | 2.12× |
| Level 3 | 4.30× | 3.98× | 2.64× | 2.88× | 2.85× | 2.17× |
| Level 4 | 4.77× | 4.47× | 3.04× | 2.89× | 2.86× | 2.24× |
| Level 5 | 11.0× | 11.1× | 8.16× | 7.77× | 8.26× | 6.81× |
| Level 6 | 9.62× | 9.72× | 7.21× | 6.68× | 7.17× | 5.80× |
| Level 7 | 7.60× | 7.72× | 5.80× | 5.17× | 5.59× | 4.21× |
| Level 8 | 6.03× | 6.14× | 4.65× | 3.93× | 4.39× | 3.10× |
| Level 10 | smallest | smallest | smallest | smallest | smallest | smallest |
| **Compression, small inputs** |  |  |  |  |  |  |
| 4 KB, level 1 | 2.24× | 2.17× | 1.63× | 1.66× | 1.62× | 1.36× |
| 1 KB, level 1 | 2.99× | 2.93× | 2.21× | 2.26× | 2.42× | 2.05× |
| 256 bytes, level 1 | 2.90× | 2.87× | 2.19× | 2.19× | 2.36× | 2.14× |
| 64 bytes, level 1 | 2.56× | 2.53× | 2.27× | 2.24× | 2.45× | 2.50× |
| 4 KB, level 8 | 3.82× | 4.22× | 2.99× | 3.09× | 3.52× | 2.71× |
| 1 KB, level 8 | 1115.3× | 902.3× | 937.8× | 763.3× | 799.7× | 773.6× |
| 256 bytes, level 8 | 1233.8× | 1066.4× | 1106.7× | 871.4× | 984.5× | 1036.4× |
| 64 bytes, level 8 | 2.56× | 2.53× | 2.35× | 2.26× | 2.45× | 2.52× |
| 4 KB, level 10 | 4.21× | 4.14× | 4.23× | 3.86× | 4.09× | 4.22× |
| 1 KB, level 10 | smallest | smallest | smallest | smallest | smallest | smallest |
| 256 bytes, level 10 | smallest | smallest | smallest | smallest | smallest | smallest |
| 64 bytes, level 10 | 9.56× | 9.17× | 16.8× | 15.9× | 10.6× | 15.0× |
| **Checksums** |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.07× | 0.99× | 1.26× | 1.42× | 1.47× | 1.08× |
| CRC-32, 1 KB | 1.01× | **0.92×** | 1.31× | 1.24× | 1.06× | 1.20× |
| CRC-32, 64 bytes | 1.14× | 1.16× | 1.35× | 1.03× | 1.14× | 1.08× |
| CRC-32, 1 to 1024 bytes | 1.65× | 1.57× | 1.28× | 1.17× | 1.09× | 1.07× |
| CRC-32, 1 to 64 bytes | 2.68× | 2.51× | 1.62× | 1.64× | 1.42× | 1.24× |
| Adler-32, 1 MB | 1.37× | 1.37× | 1.35× | 1.24× | 1.26× | 1.00× |
| Adler-32, 1 KB | 1.15× | 1.04× | 1.25× | 1.01× | 0.98× | **0.96×** |
| Adler-32, 64 bytes | 1.39× | 1.40× | 1.13× | 1.04× | **0.92×** | 1.15× |
| Adler-32, 1 to 1024 bytes | 1.53× | 1.49× | 1.42× | 1.40× | 1.38× | 1.12× |
| Adler-32, 1 to 64 bytes | 2.48× | 2.42× | 2.15× | 1.90× | 2.04× | 1.47× |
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
| libslz, level 1 | 1.892 | 841 | 762 | 599 | 532 | 707 | 638 | 504 | 906 | 660 | 689 | 644 | 363 | 174 |
| ISA-L, level 0 | 2.153 | 853 | 752 | 564 | 466 | 642 | 602 | 531 | 528 | 375 | 454 | 419 | 230 | 108 |
| zlib-ng, level 1 | 2.429 | 387 | 335 | 269 | 241 | 290 | 270 | 225 | 386 | 294 | 326 | 295 | 174 | 84 |
| ISA-L, level 1 | 2.450 | 856 | 750 | 571 | 474 | 666 | 653 | 473 | 378 | 288 | 257 | 244 | 131 | 77 |
| libdeflate + PRs, level 1 | 2.490 | 875 | 776 | 579 | 504 | 688 | 649 | 495 | 825 | 609 | 620 | 552 | 297 | 124 |
| ISA-L, level 2 | 2.503 | 816 | 716 | 542 | 460 | 629 | 612 | 455 | 338 | 259 | 255 | 242 | 129 | 71 |
| **zmash, level 1** | 2.510 | **1,145** | **1,009** | **709** | **542** | **851** | **802** | **513** | **1,214** | **850** | **646** | **557** | **314** | **108** |
| ISA-L, level 3 | 2.537 | 520 | 453 | 308 | 208 | 322 | 464 | 163 | 235 | 167 | 173 | 146 | 79 | 38 |
| zlib-ng, level 2 | 2.583 | 246 | 217 | 164 | 145 | 195 | 181 | 140 | 268 | 190 | 209 | 189 | 111 | 51 |
| libdeflate, level 1 | 2.585 | 317 | 286 | 234 | 209 | 250 | 244 | 192 | 326 | 248 | 279 | 253 | 141 | 70 |
| **zmash, level 2** | 2.624 | **987** | **880** | **528** | **475** | **736** | **692** | **479** | **1,034** | **726** | **557** | **487** | **273** | **93** |
| zlib-ng, level 3 | 2.643 | 229 | 199 | 160 | 137 | 175 | 165 | 116 | 231 | 174 | 176 | 155 | 91 | 44 |
| libdeflate + PRs, level 2 | 2.677 | 248 | 217 | 174 | 144 | 186 | 184 | 128 | 253 | 196 | 209 | 170 | 98 | 42 |
| libdeflate + PRs, level 3 | 2.707 | 220 | 192 | 153 | 130 | 169 | 163 | 113 | 227 | 175 | 185 | 151 | 89 | 38 |
| libdeflate + PRs, level 4 | 2.728 | 207 | 177 | 139 | 119 | 158 | 153 | 104 | 213 | 164 | 169 | 141 | 83 | 36 |
| zlib-ng, level 6 | 2.734 | 126 | 113 | 87 | 78 | 99 | 93 | 73 | 155 | 117 | 109 | 102 | 61 | 26 |
| **zmash, level 3** | 2.743 | **756** | **674** | **462** | **377** | **557** | **527** | **352** | **810** | **570** | **416** | **363** | **206** | **71** |
| zlib, level 6 | 2.780 | 42 | 38 | 28 | 25 | 33 | 31 | 26 | 48 | 35 | 36 | 34 | 20 | 8.9 |
| libdeflate + PRs, level 5 | 2.782 | 184 | 166 | 132 | 111 | 137 | 134 | 90 | 188 | 143 | 158 | 126 | 72 | 33 |
| zlib, level 9 | 2.803 | 20 | 18 | 13 | 12 | 15 | 14 | 11 | 24 | 17 | 17 | 16 | 9.1 | 4.2 |
| zlib-ng, level 9 | 2.810 | 57 | 51 | 40 | 36 | 47 | 43 | 36 | 74 | 57 | 51 | 50 | 30 | 12 |
| libdeflate + PRs, level 6 | 2.813 | 160 | 147 | 117 | 97 | 120 | 115 | 75 | 164 | 126 | 136 | 111 | 64 | 29 |
| libdeflate + PRs, level 7 | 2.827 | 132 | 120 | 96 | 80 | 101 | 97 | 62 | 131 | 102 | 108 | 91 | 52 | 24 |
| libdeflate + PRs, level 8 | 2.843 | 99 | 83 | 65 | 55 | 70 | 66 | 39 | 87 | 67 | 72 | 64 | 36 | 18 |
| libdeflate + PRs, level 9 | 2.844 | 82 | 72 | 55 | 46 | 60 | 56 | 34 | 75 | 57 | 60 | 55 | 31 | 16 |
| **zmash, level 4** | 2.845 | **455** | **402** | **287** | **222** | **321** | **308** | **205** | **418** | **301** | **218** | **184** | **104** | **40** |
| **zmash, level 5** | 2.858 | **390** | **345** | **244** | **172** | **275** | **262** | **178** | **353** | **256** | **186** | **152** | **87** | **33** |
| **zmash, level 6** | 2.875 | **352** | **311** | **217** | **168** | **243** | **230** | **147** | **308** | **225** | **164** | **131** | **75** | **28** |
| **zmash, level 7** | 2.883 | **287** | **252** | **177** | **134** | **195** | **187** | **110** | **244** | **179** | **132** | **101** | **59** | **20** |
| **zmash, level 8** | 2.890 | **227** | **200** | **140** | **100** | **152** | **147** | **88** | **193** | **142** | **106** | **77** | **46** | **15** |
| libdeflate + PRs, level 10 | 2.928 | 29 | 27 | 20 | 17 | 20 | 20 | 11 | 32 | 23 | 23 | 20 | 10 | 4.8 |
| libdeflate + PRs, level 11 | 2.934 | 22 | 20 | 15 | 13 | 15 | 15 | 7.3 | 24 | 17 | 17 | 15 | 7.7 | 3.4 |
| libdeflate + PRs, level 12 | 2.934 | 18 | 16 | 12 | 10 | 12 | 12 | 6.1 | 19 | 13 | 13 | 11 | 6.0 | 2.8 |
| Zopfli, level 15 | 2.940 | 0.46 | 0.45 | 0.33 | - | 0.36 | 0.33 | 0.21 | 0.54 | 0.38 | 0.41 | 0.33 | 0.17 | 0.08 |
| ECT, level 9 | 2.943 | 0.82 | 0.78 | 0.62 | - | 0.61 | 0.58 | 0.41 | 0.75 | 0.55 | 0.76 | 0.60 | 0.28 | 0.15 |
| **zmash, level 10** | 2.947 | **2.4** | **2.2** | **1.9** | - | **2.1** | **1.9** | **1.0** | **2.6** | **1.9** | **2.0** | **1.7** | **0.95** | **0.45** |
<!-- end -->

## Smallest output

Level 10 beside the strongest settings of the others, for 1 MB of each file. The smallest other output is the best one of libdeflate + PRs -12, 7-Zip -10, Zultra, Zopfli -15 and ECT -9, -10060 and -30250. That last one takes about 100 times as long as level 10.

<!-- cpus.py smallest -->
With 7 of 30 files, no other library's output is smaller. On average, the output is 0.06% larger than the best of all others for each file, and at most 0.39% larger (table.xml). In total over all files, level 10's output is larger than that of ECT -30250 (by 0.02%), and smaller than that of all other settings, by 0.08% (ECT -10060) to 1.41% (Zultra -1).

| File | Ratio | zmash, level 10 | Smallest other output | Made by | Difference |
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
| **zmash** | **2,685** | **2,357** | **1,561** | **1,094** | **1,996** | **1,898** | **1,343** | **3,163** | **2,156** | **1,501** | **1,240** | **734** | **346** |
| libdeflate + PRs | 1,662 | 1,427 | 1,111 | 897 | 1,132 | 1,183 | 972 | 2,152 | 1,468 | 1,193 | 1,131 | 717 | 335 |
| libdeflate | 1,402 | 1,229 | 1,009 | 875 | 1,141 | 1,089 | 979 | 1,496 | 1,141 | 1,192 | 1,132 | 717 | 327 |
| zlib-ng | 1,221 | 1,056 | 894 | 762 | 953 | 893 | 842 | 1,299 | 966 | 1,014 | 965 | 563 | 313 |
| ISA-L | 1,313 | 1,124 | 949 | 808 | 987 | 921 | 857 | 428 | 320 | 489 | 463 | 276 | 138 |
| zlib | 595 | 505 | 434 | 377 | 449 | 419 | 414 | 581 | 434 | 489 | 471 | 283 | 159 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **642** | **548** | **447** | **346** | **484** | **457** | **303** | **761** | **493** | **542** | **467** | **270** | **142** |
| zlib-ng | 347 | 298 | 238 | 174 | 245 | 239 | 129 | 332 | 227 | 261 | 222 | 128 | 75 |
| libdeflate | 317 | 278 | 225 | 168 | 236 | 208 | 192 | 302 | 221 | 220 | 220 | 130 | 70 |
| libdeflate + PRs | 318 | 276 | 218 | 168 | 234 | 202 | 190 | 274 | 203 | 220 | 219 | 130 | 71 |
| zlib | 283 | 238 | 181 | 137 | 196 | 183 | 67 | 230 | 166 | 201 | 170 | 92 | 63 |
| ISA-L | 208 | 142 | 97 | 83 | 146 | 152 | 70 | 110 | 83 | 137 | 113 | 59 | 22 |

1 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **548** | **488** | **404** | **306** | **424** | **403** | **336** | **643** | **434** | **459** | **424** | **259** | **148** |
| libdeflate | 427 | 381 | 325 | 257 | 345 | 302 | 285 | 469 | 334 | 339 | 321 | 200 | 116 |
| libdeflate + PRs | 424 | 380 | 326 | 256 | 340 | 290 | 289 | 457 | 325 | 339 | 319 | 201 | 117 |
| zlib-ng | 360 | 323 | 269 | 214 | 280 | 267 | 206 | 415 | 281 | 314 | 279 | 161 | 92 |
| ISA-L | 323 | 278 | 247 | 197 | 261 | 248 | 193 | 190 | 137 | 223 | 197 | 114 | 59 |
| zlib | 241 | 220 | 183 | 149 | 182 | 176 | 139 | 256 | 175 | 201 | 186 | 109 | 61 |

4 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **924** | **847** | **625** | **448** | **676** | **655** | **491** | **1,135** | **718** | **665** | **614** | **376** | **210** |
| libdeflate | 725 | 632 | 556 | 457 | 563 | 524 | 487 | 851 | 570 | 599 | 559 | 348 | 206 |
| libdeflate + PRs | 722 | 631 | 566 | 456 | 562 | 519 | 491 | 832 | 562 | 593 | 559 | 349 | 206 |
| zlib-ng | 644 | 580 | 495 | 398 | 495 | 474 | 402 | 804 | 513 | 557 | 503 | 294 | 174 |
| ISA-L | 625 | 536 | 475 | 380 | 475 | 456 | 375 | 274 | 195 | 315 | 283 | 166 | 88 |
| zlib | 384 | 337 | 289 | 242 | 284 | 274 | 246 | 430 | 279 | 320 | 297 | 177 | 100 |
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
