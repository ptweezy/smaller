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
| 1 | Compression, 256 bytes: others are faster, with larger output | Xeon 6975P-C | **0.23×** | a win | ISA-L -0, ratio 1.04 | every CPU |
| 2 | Compression, 1 KB: others are faster, with larger output | EPYC 7763 | **0.30×** | a win | ISA-L -0, ratio 1.40 | every CPU |
| 3 | Decompression, 64 KB | Cortex-A72 | **0.78×** | 1.7× | libdeflate + PRs | 11 of 13 CPUs |
| 4 | Compression, 4 KB: others are faster, with larger output | Cortex-A72 | **0.48×** | a win | libslz -1, ratio 1.52 | every CPU |
| 5 | Decompression, files of 1 MB | Cortex-A72 | **0.83×** | 1.7× | libdeflate + PRs | 12 of 13 CPUs |
| 6 | Decompression, 4 KB | Cortex-A72 | **0.81×** | 1.5× | libdeflate | every CPU |
| 7 | Decompression in pieces, Pieces of 64 KB | Cortex-A72 | **0.84×** | 1.5× | dougallj's zlib | Cortex-A76 |
| 8 | Compression, files of 1 MB: others are faster, with larger output | Cortex-A72 | **0.62×** | a win | libslz -1, ratio 1.89 | 5 of 13 CPUs |
| 9 | Compression, 4 KB, level 1 | Core i7-8700B | **0.94×** | 1.5× | libdeflate + PRs -1 | 8 of 13 CPUs |
| 10 | Decompression in pieces, Pieces of 1 KB | Cortex-A72 | **0.97×** | 1.5× | dougallj's zlib | Ryzen 7 9800X3D, Core i5-12400T, Cortex-A76 |
| 11 | Checksums, CRC-32, 64 bytes | Cortex-A76 | **0.77×** | a win | zlib-ng | Cortex-A72, Apple M4, Apple M1 |
| 12 | Checksums, Adler-32, 64 bytes | Cortex-A72 | **0.78×** | a win | ISA-L | Apple M1, Cortex-A76, Core i5-12400T |
| 13 | Checksums, CRC-32, 1 KB | Apple M1 | **0.90×** | a win | libdeflate | 5 of 13 CPUs |
| 14 | Checksums, CRC-32, 1 MB | Cortex-A72 | **0.90×** | a win | zlib | Ryzen 7 9800X3D, Apple M1, Core i5-12400T |
| 15 | Checksums, Adler-32, 1 KB | Cortex-A72 | **0.96×** | a win | libdeflate | Core i5-12400T, Ryzen 7 9800X3D, Cortex-A76 |

### Ties: within 3% of the best other library

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 16 | Decompression in pieces, Pieces of 4 KB | Cortex-A72 | **0.98×** | 1.5× | dougallj's zlib | Cortex-A76 |
| 17 | Decompression, 1 KB | Core i7-8700B | **0.99×** | 1.5× | libdeflate + PRs | every CPU |
| 18 | Checksums, Adler-32, 1 to 1024 bytes | Core i5-12400T | **1.03×** | 1.2× | libdeflate | Cortex-A72 |
| 19 | Checksums, Adler-32, 1 MB | Cortex-A72 | **1.00×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>8 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 20 | Compression, 64 bytes, level 1 | EPYC 9V45 | **1.76×** | 5× | libdeflate + PRs -1 | every CPU |
| 21 | Compression, 64 bytes, level 8 | Xeon 6975P-C | **1.78×** | 5× | libdeflate + PRs -1 | every CPU |
| 22 | Checksums, CRC-32, 1 to 64 bytes | Cortex-A72 | **1.18×** | 2× | libdeflate | Core i5-12400T, Cortex-A76 |
| 23 | Checksums, Adler-32, 1 to 64 bytes | Ryzen 7 9800X3D | **1.22×** | 2× | libdeflate | 6 of 13 CPUs |
| 24 | Compression, 256 bytes, level 1 | EPYC 7763 | **1.07×** | 1.5× | libdeflate + PRs -1 | 10 of 13 CPUs |
| 25 | Decompression, 256 bytes | Core i7-8700B | **1.32×** | 1.5× | libdeflate + PRs | Cortex-A72, Neoverse N2, EPYC 9V74 |
| 26 | Checksums, CRC-32, 1 to 1024 bytes | Cortex-A76 | **1.10×** | 1.2× | zlib | Cortex-A72 |
| 27 | Decompression, 64 bytes | Core i7-8700B | **1.48×** | 1.5× | libdeflate | only there |

</details>
<!-- end -->

### Not in this test

- Files of very long matches at level 1: other libraries can be faster (see [the design](docs/design.md#5-long-matches-one-finder-for-all-levels)).
- CPUs without AVX2 or NEON: compression has a smaller lead there, and on x86-64, decompression has only 82 to 87% of libdeflate's speed.

### Not about speed

| What | Now | Goal |
|---|---|---|
| Smallest output, files of 1 MB | a ratio of 2.883 at level 8 | more than ECT, which has 2.943 with -9, and 2.946 with its strongest settings |
| Size of the library, x86-64 | 75 KB | at most 78 KB with everything that is planned |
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
| Files of 1 MB | 1.58× | 1.65× | 1.41× | 1.22× | 1.73× | 1.60× | 1.39× |
| 64 KB | 1.69× | 1.72× | 1.39× | 1.18× | 1.60× | 1.68× | 1.32× |
| 4 KB | 1.27× | 1.28× | 1.02× | 0.98× | 1.08× | 1.21× | **0.92×** |
| 1 KB | 1.27× | 1.22× | 1.10× | 1.18× | 1.13× | 1.30× | 0.99× |
| 256 bytes | 1.65× | 1.63× | 1.50× | 1.62× | 1.51× | 1.59× | 1.32× |
| 64 bytes | 1.79× | 1.88× | 1.79× | 1.98× | 1.85× | 1.77× | 1.48× |
| **Decompression in pieces** |  |  |  |  |  |  |  |
| Pieces of 64 KB | 1.82× | - | - | - | 1.78× | - | - |
| Pieces of 4 KB | 1.51× | - | - | - | 1.52× | - | - |
| Pieces of 1 KB | 1.08× | - | - | - | 1.13× | - | - |
| **Compression, files of 1 MB** |  |  |  |  |  |  |  |
| Level 1 | 2.25× | 2.20× | 2.28× | 2.59× | 2.66× | 1.64× | 2.74× |
| Level 2 | 4.07× | 4.03× | 3.58× | 3.30× | 3.96× | 3.78× | 3.40× |
| Level 3 | 4.15× | 3.66× | 3.18× | 2.90× | 4.09× | 3.32× | 3.28× |
| Level 4 | 4.82× | 4.73× | 4.43× | 4.07× | 4.66× | 4.62× | 5.27× |
| Level 5 | 3.83× | 3.78× | 3.51× | 3.16× | 3.78× | 3.73× | 4.22× |
| Level 6 | 12.1× | 11.6× | 10.9× | 10.0× | 12.5× | 12.1× | 15.5× |
| Level 7 | 9.87× | 9.51× | 8.96× | 8.01× | 10.1× | 9.92× | 12.8× |
| Level 8 | 7.61× | 7.37× | 6.79× | 5.98× | 7.44× | 7.37× | 8.39× |
| **Compression, small inputs** |  |  |  |  |  |  |  |
| 4 KB, level 1 | 2.66× | 1.07× | 1.03× | **0.95×** | 2.41× | **0.96×** | **0.94×** |
| 1 KB, level 1 | 2.21× | 6.30× | 6.46× | 5.90× | 2.32× | 7.08× | 7.35× |
| 256 bytes, level 1 | 1.50× | 1.15× | 1.16× | 1.07× | 1.36× | 1.07× | 1.12× |
| 64 bytes, level 1 | 2.17× | 1.76× | 1.87× | 1.88× | 2.34× | 1.76× | 1.92× |
| 4 KB, level 8 | 4.47× | 4.08× | 4.01× | 3.67× | 4.83× | 4.41× | 4.32× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 2.20× | 1.79× | 1.88× | 1.84× | 2.36× | 1.78× | 1.94× |
| **Checksums** |  |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.00× | - | - | - | 1.00× | - | - |
| CRC-32, 1 KB | 1.03× | - | - | - | 1.02× | - | - |
| CRC-32, 64 bytes | 1.22× | - | - | - | 1.37× | - | - |
| CRC-32, 1 to 1024 bytes | 1.35× | - | - | - | 1.28× | - | - |
| CRC-32, 1 to 64 bytes | 2.82× | - | - | - | 1.24× | - | - |
| Adler-32, 1 MB | 1.05× | - | - | - | 1.23× | - | - |
| Adler-32, 1 KB | 0.99× | - | - | - | 0.99× | - | - |
| Adler-32, 64 bytes | 1.07× | - | - | - | **0.96×** | - | - |
| Adler-32, 1 to 1024 bytes | 1.41× | - | - | - | 1.03× | - | - |
| Adler-32, 1 to 64 bytes | 1.22× | - | - | - | 1.88× | - | - |

| Times as fast as the best other library | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |  |  |
| Files of 1 MB | 1.48× | 1.45× | 1.29× | 1.13× | **0.95×** | **0.83×** |
| 64 KB | 1.62× | 1.69× | 1.15× | 1.09× | **0.95×** | **0.78×** |
| 4 KB | 1.31× | 1.21× | **0.94×** | **0.93×** | 0.98× | **0.81×** |
| 1 KB | 1.35× | 1.27× | 1.13× | 1.11× | 1.18× | 1.08× |
| 256 bytes | 1.80× | 1.68× | 1.50× | 1.49× | 1.56× | 1.43× |
| 64 bytes | 1.97× | 1.99× | 1.88× | 1.92× | 1.84× | 1.65× |
| **Decompression in pieces** |  |  |  |  |  |  |
| Pieces of 64 KB | 2.41× | 2.24× | - | - | 1.23× | **0.84×** |
| Pieces of 4 KB | 2.42× | 2.22× | - | - | 1.34× | 0.98× |
| Pieces of 1 KB | 1.65× | 1.52× | - | - | 1.37× | **0.97×** |
| **Compression, files of 1 MB** |  |  |  |  |  |  |
| Level 1 | 3.69× | 3.45× | 2.37× | 2.19× | 2.21× | 1.55× |
| Level 2 | 4.02× | 3.69× | 2.74× | 2.86× | 2.71× | 2.12× |
| Level 3 | 4.23× | 3.96× | 2.49× | 2.53× | 2.81× | 2.10× |
| Level 4 | 4.83× | 4.62× | 3.01× | 2.84× | 2.93× | 2.25× |
| Level 5 | 3.93× | 3.76× | 2.35× | 2.17× | 2.23× | 1.70× |
| Level 6 | 9.92× | 10.1× | 7.21× | 6.70× | 7.44× | 6.11× |
| Level 7 | 7.87× | 8.03× | 5.83× | 5.29× | 5.87× | 4.80× |
| Level 8 | 5.95× | 6.08× | 4.54× | 3.80× | 4.37× | 3.00× |
| **Compression, small inputs** |  |  |  |  |  |  |
| 4 KB, level 1 | 2.96× | 2.62× | 1.02× | 1.01× | 1.94× | 1.48× |
| 1 KB, level 1 | 3.19× | 2.61× | 6.54× | 6.03× | 2.12× | 1.78× |
| 256 bytes, level 1 | 1.68× | 1.52× | 1.18× | 1.12× | 1.29× | 1.27× |
| 64 bytes, level 1 | 2.61× | 2.55× | 1.78× | 1.88× | 2.52× | 2.58× |
| 4 KB, level 8 | 3.50× | 3.96× | 2.58× | 2.67× | 3.13× | 2.54× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 2.58× | 2.53× | 1.81× | 1.89× | 2.52× | 2.57× |
| **Checksums** |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.07× | 0.99× | - | - | 1.43× | **0.90×** |
| CRC-32, 1 KB | 0.99× | **0.90×** | - | - | 1.07× | **0.92×** |
| CRC-32, 64 bytes | **0.89×** | **0.90×** | - | - | **0.77×** | **0.87×** |
| CRC-32, 1 to 1024 bytes | 1.62× | 1.57× | - | - | 1.10× | 1.11× |
| CRC-32, 1 to 64 bytes | 2.71× | 2.52× | - | - | 1.38× | 1.18× |
| Adler-32, 1 MB | 1.37× | 1.38× | - | - | 1.26× | 1.00× |
| Adler-32, 1 KB | 1.12× | 1.03× | - | - | 1.00× | **0.96×** |
| Adler-32, 64 bytes | 1.08× | **0.93×** | - | - | **0.95×** | **0.78×** |
| Adler-32, 1 to 1024 bytes | 1.44× | 1.42× | - | - | 1.33× | 1.12× |
| Adler-32, 1 to 64 bytes | 1.96× | 1.97× | - | - | 1.85× | 1.41× |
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
| MB/s | Ratio | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| libslz, level 1 | 1.892 | 888 | 727 | 608 | 532 | 707 | 638 | 491 | 906 | 660 | 684 | 642 | 365 | 173 |
| ISA-L, level 0 | 2.153 | 886 | 702 | 566 | 466 | 644 | 600 | 526 | 531 | 376 | 453 | 419 | 231 | 109 |
| zlib-ng, level 1 | 2.429 | 401 | 316 | 277 | 241 | 290 | 270 | 227 | 386 | 294 | 325 | 293 | 175 | 84 |
| ISA-L, level 1 | 2.450 | 879 | 702 | 573 | 474 | 659 | 649 | 448 | 383 | 288 | 256 | 243 | 131 | 76 |
| libdeflate + PRs, level 1 | 2.490 | 911 | 727 | 585 | 504 | 688 | 644 | 491 | 828 | 609 | 620 | 551 | 298 | 124 |
| ISA-L, level 2 | 2.503 | 839 | 672 | 543 | 460 | 630 | 613 | 452 | 341 | 259 | 253 | 240 | 129 | 71 |
| **zmash, level 1** | 2.510 | **1,209** | **942** | **702** | **542** | **861** | **774** | **503** | **1,214** | **857** | **659** | **553** | **312** | **108** |
| ISA-L, level 3 | 2.537 | 538 | 428 | 308 | 208 | 324 | 472 | 161 | 236 | 167 | 173 | 146 | 79 | 38 |
| zlib-ng, level 2 | 2.583 | 253 | 206 | 163 | 145 | 195 | 179 | 140 | 268 | 190 | 209 | 188 | 112 | 51 |
| libdeflate, level 1 | 2.585 | 325 | 268 | 239 | 209 | 250 | 242 | 183 | 329 | 248 | 278 | 253 | 141 | 70 |
| **zmash, level 2** | 2.624 | **1,049** | **821** | **615** | **475** | **737** | **676** | **431** | **1,025** | **724** | **572** | **482** | **268** | **93** |
| zlib-ng, level 3 | 2.643 | 230 | 187 | 159 | 137 | 175 | 162 | 112 | 231 | 174 | 175 | 155 | 90 | 44 |
| libdeflate + PRs, level 2 | 2.677 | 258 | 204 | 172 | 144 | 186 | 179 | 127 | 255 | 196 | 209 | 169 | 99 | 42 |
| libdeflate + PRs, level 3 | 2.707 | 231 | 180 | 153 | 130 | 169 | 161 | 89 | 228 | 176 | 184 | 151 | 89 | 38 |
| libdeflate + PRs, level 4 | 2.728 | 214 | 167 | 141 | 119 | 158 | 151 | 104 | 215 | 164 | 169 | 140 | 84 | 36 |
| zlib-ng, level 6 | 2.734 | 131 | 106 | 87 | 78 | 100 | 92 | 69 | 157 | 117 | 109 | 102 | 61 | 26 |
| **zmash, level 3** | 2.744 | **809** | **659** | **486** | **377** | **560** | **534** | **342** | **805** | **568** | **458** | **381** | **203** | **68** |
| zlib, level 6 | 2.780 | 44 | 36 | 28 | 25 | 33 | 30 | 25 | 49 | 35 | 36 | 34 | 20 | 9 |
| libdeflate + PRs, level 5 | 2.782 | 195 | 157 | 127 | 111 | 137 | 132 | 85 | 190 | 143 | 157 | 124 | 72 | 32 |
| zlib, level 9 | 2.803 | 21 | 17 | 13 | 12 | 15 | 14 | 11 | 25 | 17 | 17 | 16 | 9 | 4 |
| zlib-ng, level 9 | 2.810 | 59 | 48 | 40 | 36 | 47 | 42 | 35 | 76 | 57 | 51 | 49 | 30 | 13 |
| libdeflate + PRs, level 6 | 2.813 | 171 | 138 | 111 | 97 | 120 | 115 | 74 | 165 | 126 | 136 | 110 | 63 | 29 |
| libdeflate + PRs, level 7 | 2.827 | 140 | 113 | 90 | 80 | 101 | 96 | 60 | 132 | 101 | 108 | 91 | 53 | 24 |
| **zmash, level 4** | 2.831 | **480** | **370** | **281** | **222** | **325** | **305** | **206** | **427** | **310** | **214** | **180** | **106** | **41** |
| libdeflate + PRs, level 8 | 2.843 | 100 | 78 | 63 | 55 | 70 | 66 | 39 | 88 | 67 | 71 | 63 | 36 | 18 |
| **zmash, level 5** | 2.843 | **382** | **296** | **222** | **172** | **263** | **246** | **165** | **348** | **253** | **168** | **137** | **81** | **31** |
| libdeflate + PRs, level 9 | 2.844 | 86 | 67 | 54 | 46 | 60 | 57 | 30 | 76 | 57 | 60 | 54 | 31 | 16 |
| **zmash, level 6** | 2.863 | **378** | **292** | **217** | **168** | **253** | **233** | **152** | **319** | **234** | **163** | **131** | **78** | **30** |
| **zmash, level 7** | 2.871 | **308** | **239** | **178** | **134** | **205** | **191** | **125** | **253** | **186** | **132** | **103** | **61** | **23** |
| **zmash, level 8** | 2.883 | **238** | **185** | **135** | **100** | **151** | **142** | **82** | **191** | **140** | **103** | **74** | **46** | **15** |
| libdeflate + PRs, level 10 | 2.928 | 31 | 25 | 20 | 17 | 20 | 19 | 10 | 32 | 23 | 23 | 20 | 10 | 5 |
| libdeflate + PRs, level 11 | 2.934 | 24 | 19 | 15 | 13 | 16 | 15 | 6 | 24 | 17 | 17 | 14 | 8 | 3 |
| libdeflate + PRs, level 12 | 2.934 | 19 | 15 | 12 | 10 | 12 | 12 | 6 | 19 | 13 | 13 | 11 | 6 | 3 |
<!-- end -->

## Decompression

Files of 1 MB, compressed by zlib -6:

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **2,647** | **2,195** | **1,549** | **1,094** | **1,977** | **1,906** | **1,318** | **3,198** | **2,130** | **1,538** | **1,280** | **683** | **280** |
| libdeflate + PRs | 1,672 | 1,328 | 1,100 | 897 | 1,132 | 1,193 | 943 | 2,153 | 1,466 | 1,192 | 1,125 | 716 | 338 |
| libdeflate | 1,409 | 1,151 | 968 | 875 | 1,145 | 1,060 | 951 | 1,499 | 1,139 | 1,189 | 1,130 | 716 | 332 |
| zlib-ng | 1,229 | 984 | 892 | 762 | 956 | 899 | 817 | 1,305 | 966 | 1,015 | 964 | 563 | 302 |
| ISA-L | 1,322 | 1,050 | 948 | 808 | 986 | 920 | 831 | 432 | 320 | 489 | 463 | 276 | 130 |
| zlib | 599 | 471 | 438 | 377 | 448 | 425 | 399 | 584 | 434 | 488 | 471 | 283 | 159 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **628** | **534** | **423** | **346** | **442** | **435** | **278** | **664** | **451** | **492** | **426** | **238** | **124** |
| zlib-ng | 350 | 283 | 236 | 174 | 239 | 246 | 126 | 338 | 227 | 262 | 222 | 128 | 75 |
| libdeflate | 322 | 262 | 226 | 168 | 231 | 197 | 188 | 307 | 221 | 220 | 220 | 130 | 67 |
| libdeflate + PRs | 317 | 261 | 225 | 168 | 229 | 198 | 186 | 279 | 203 | 221 | 220 | 130 | 69 |
| zlib | 283 | 226 | 190 | 137 | 191 | 191 | 66 | 232 | 166 | 201 | 170 | 92 | 63 |
| ISA-L | 214 | 135 | 106 | 83 | 142 | 153 | 69 | 111 | 83 | 137 | 112 | 59 | 22 |

1 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **570** | **443** | **374** | **306** | **380** | **378** | **282** | **637** | **425** | **384** | **358** | **239** | **127** |
| libdeflate | 445 | 358 | 336 | 257 | 330 | 289 | 279 | 469 | 334 | 339 | 321 | 200 | 113 |
| libdeflate + PRs | 441 | 357 | 333 | 256 | 324 | 286 | 282 | 458 | 326 | 340 | 321 | 200 | 114 |
| zlib-ng | 386 | 301 | 279 | 214 | 270 | 273 | 201 | 420 | 280 | 314 | 279 | 161 | 92 |
| ISA-L | 343 | 260 | 245 | 197 | 249 | 247 | 188 | 192 | 138 | 223 | 196 | 114 | 59 |
| zlib | 258 | 206 | 182 | 149 | 174 | 176 | 136 | 258 | 174 | 201 | 186 | 109 | 61 |

4 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **948** | **763** | **594** | **448** | **593** | **624** | **437** | **1,117** | **691** | **564** | **522** | **342** | **169** |
| libdeflate | 748 | 596 | 577 | 457 | 550 | 514 | 472 | 852 | 571 | 597 | 559 | 347 | 207 |
| libdeflate + PRs | 739 | 594 | 583 | 456 | 547 | 515 | 472 | 837 | 561 | 599 | 559 | 348 | 207 |
| zlib-ng | 680 | 542 | 507 | 398 | 484 | 477 | 387 | 809 | 514 | 557 | 503 | 293 | 171 |
| ISA-L | 652 | 502 | 470 | 380 | 464 | 453 | 363 | 275 | 195 | 315 | 282 | 166 | 86 |
| zlib | 398 | 316 | 290 | 242 | 278 | 274 | 239 | 434 | 279 | 321 | 297 | 177 | 100 |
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

Not measured here: CPUs without AVX2 or NEON, large files, other kinds of data, and libraries that are rarely the fastest, such as zlib-rs, miniz_oxide and QPL.

## How to renew this page

```sh
bench/setup.sh ~/bench-data          # once for each machine: the other libraries and the test data
bench/cpus.sh >raw.tsv               # on each machine, about four minutes
bench/cpus.py add zen5 raw.tsv       # its name, from the list in cpus.py
bench/cpus.py                        # writes this page, the tables in docs/design.md, and the pictures
```
