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
| 3 | Decompression, files of 1 MB | Cortex-A72 | **0.77×** | 1.7× | libdeflate | every CPU |
| 4 | Decompression, 64 KB | Cortex-A72 | **0.78×** | 1.7× | libdeflate | 11 of 13 CPUs |
| 5 | Compression, 4 KB: others are faster, with larger output | Cortex-A72 | **0.55×** | a win | libslz -1, ratio 1.52 | every CPU |
| 6 | Decompression, 4 KB | Cortex-A72 | **0.81×** | 1.5× | libdeflate + PRs | every CPU |
| 7 | Compression, 4 KB, level 1 | Cortex-A72 | **0.81×** | 1.5× | libdeflate + PRs -1 | every CPU |
| 8 | Compression, files of 1 MB: others are faster, with larger output | Cortex-A72 | **0.68×** | a win | libslz -1, ratio 1.89 | 5 of 13 CPUs |
| 9 | Checksums, CRC-32, 64 bytes | Cortex-A76 | **0.77×** | a win | zlib-ng | Cortex-A72, Apple M4, Apple M1 |
| 10 | Checksums, Adler-32, 64 bytes | Cortex-A72 | **0.79×** | a win | ISA-L | Core i5-12400T, Cortex-A76, Apple M1 |
| 11 | Checksums, CRC-32, 1 KB | Cortex-A72 | **0.89×** | a win | ISA-L | 5 of 13 CPUs |
| 12 | Checksums, CRC-32, 1 MB | Cortex-A72 | **0.92×** | a win | zlib | Ryzen 7 9800X3D, Apple M1, Core i5-12400T |
| 13 | Checksums, Adler-32, 1 KB | Cortex-A72 | **0.96×** | a win | libdeflate | Core i5-12400T, Cortex-A76, Ryzen 7 9800X3D |

### Ties: within 3% of the best other library

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 14 | Decompression, 1 KB | Core i7-8700B | **0.99×** | 1.5× | libdeflate + PRs | every CPU |
| 15 | Compression, 256 bytes, level 1 | Cortex-A72 | **1.02×** | 1.5× | libdeflate + PRs -1 | every CPU |
| 16 | Checksums, Adler-32, 1 to 1024 bytes | Core i5-12400T | **1.03×** | 1.2× | libdeflate | Cortex-A72 |
| 17 | Checksums, Adler-32, 1 MB | Cortex-A72 | **0.99×** | a win | libdeflate | only there |

### Wins that are below the goal

<details><summary>7 of them</summary>

| | What | Where it is worst | Now | Goal | Best other library there | Below the goal on |
|---:|---|---|---:|---:|---|---|
| 18 | Compression, 64 bytes, level 1 | Ryzen 7 9800X3D | **1.72×** | 5× | libdeflate + PRs -1 | every CPU |
| 19 | Compression, 64 bytes, level 8 | Ryzen 7 9800X3D | **1.78×** | 5× | libdeflate + PRs -1 | every CPU |
| 20 | Checksums, CRC-32, 1 to 64 bytes | Cortex-A72 | **1.18×** | 2× | dougallj's zlib | Core i5-12400T, Cortex-A76 |
| 21 | Checksums, Adler-32, 1 to 64 bytes | Ryzen 7 9800X3D | **1.22×** | 2× | libdeflate | Cortex-A72, Cortex-A76, Core i5-12400T |
| 22 | Decompression, 256 bytes | Core i7-8700B | **1.32×** | 1.5× | libdeflate + PRs | 5 of 13 CPUs |
| 23 | Checksums, CRC-32, 1 to 1024 bytes | Cortex-A76 | **1.09×** | 1.2× | dougallj's zlib | Cortex-A72 |
| 24 | Decompression, 64 bytes | Core i7-8700B | **1.48×** | 1.5× | libdeflate | only there |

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
| Size of the library, macOS | 59 KB | less than libdeflate, which has 52 KB |
| Decompression in pieces | planned | faster than ISA-L and zlib-ng |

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
| Files of 1 MB | 1.62× | 1.65× | 1.41× | 1.22× | 1.62× | 1.60× | 1.39× |
| 64 KB | 1.71× | 1.72× | 1.39× | 1.18× | 1.53× | 1.68× | 1.32× |
| 4 KB | 1.27× | 1.28× | 1.02× | 0.98× | 1.11× | 1.21× | **0.92×** |
| 1 KB | 1.25× | 1.22× | 1.10× | 1.18× | 1.14× | 1.30× | 0.99× |
| 256 bytes | 1.63× | 1.63× | 1.50× | 1.62× | 1.52× | 1.59× | 1.32× |
| 64 bytes | 1.85× | 1.88× | 1.79× | 1.98× | 1.91× | 1.77× | 1.48× |
| **Compression, files of 1 MB** |  |  |  |  |  |  |  |
| Level 1 | 2.19× | 2.20× | 2.28× | 2.59× | 2.57× | 1.64× | 2.74× |
| Level 2 | 3.99× | 4.03× | 3.58× | 3.30× | 3.91× | 3.78× | 3.40× |
| Level 3 | 3.59× | 3.66× | 3.18× | 2.90× | 3.39× | 3.32× | 3.28× |
| Level 4 | 4.66× | 4.73× | 4.43× | 4.07× | 4.45× | 4.62× | 5.27× |
| Level 5 | 3.72× | 3.78× | 3.51× | 3.16× | 3.65× | 3.73× | 4.22× |
| Level 6 | 11.7× | 11.6× | 10.9× | 10.0× | 12.0× | 12.1× | 15.5× |
| Level 7 | 9.67× | 9.51× | 8.96× | 8.01× | 9.91× | 9.92× | 12.8× |
| Level 8 | 7.49× | 7.37× | 6.79× | 5.98× | 7.35× | 7.37× | 8.39× |
| **Compression, small inputs** |  |  |  |  |  |  |  |
| 4 KB, level 1 | 1.04× | 1.07× | 1.03× | **0.95×** | **0.93×** | **0.96×** | **0.94×** |
| 1 KB, level 1 | 6.37× | 6.30× | 6.46× | 5.90× | 7.09× | 7.08× | 7.35× |
| 256 bytes, level 1 | 1.16× | 1.15× | 1.16× | 1.07× | 1.06× | 1.07× | 1.12× |
| 64 bytes, level 1 | 1.72× | 1.76× | 1.87× | 1.88× | 1.88× | 1.76× | 1.92× |
| 4 KB, level 8 | 4.11× | 4.08× | 4.01× | 3.67× | 4.36× | 4.41× | 4.32× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 1.78× | 1.79× | 1.88× | 1.84× | 1.86× | 1.78× | 1.94× |
| **Checksums** |  |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.00× | - | - | - | 1.00× | - | - |
| CRC-32, 1 KB | 1.03× | - | - | - | 1.02× | - | - |
| CRC-32, 64 bytes | 1.24× | - | - | - | 1.09× | - | - |
| CRC-32, 1 to 1024 bytes | 1.35× | - | - | - | 1.25× | - | - |
| CRC-32, 1 to 64 bytes | 2.82× | - | - | - | 1.23× | - | - |
| Adler-32, 1 MB | 1.03× | - | - | - | 1.23× | - | - |
| Adler-32, 1 KB | 1.00× | - | - | - | 0.99× | - | - |
| Adler-32, 64 bytes | 1.09× | - | - | - | **0.96×** | - | - |
| Adler-32, 1 to 1024 bytes | 1.43× | - | - | - | 1.03× | - | - |
| Adler-32, 1 to 64 bytes | 1.22× | - | - | - | 1.87× | - | - |

| Times as fast as the best other library | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|
| **Decompression** |  |  |  |  |  |  |
| Files of 1 MB | 1.50× | 1.47× | 1.29× | 1.13× | 0.98× | **0.77×** |
| 64 KB | 1.66× | 1.72× | 1.15× | 1.09× | 0.97× | **0.78×** |
| 4 KB | 1.28× | 1.16× | **0.94×** | **0.93×** | **0.91×** | **0.81×** |
| 1 KB | 1.28× | 1.09× | 1.13× | 1.11× | 1.11× | 1.13× |
| 256 bytes | 1.74× | 1.49× | 1.50× | 1.49× | 1.50× | 1.54× |
| 64 bytes | 2.13× | 1.92× | 1.88× | 1.92× | 1.75× | 1.77× |
| **Compression, files of 1 MB** |  |  |  |  |  |  |
| Level 1 | 3.58× | 3.32× | 2.37× | 2.19× | 2.17× | 1.53× |
| Level 2 | 3.95× | 3.62× | 2.74× | 2.86× | 2.70× | 2.13× |
| Level 3 | 3.53× | 3.24× | 2.49× | 2.53× | 2.39× | 1.85× |
| Level 4 | 4.60× | 4.34× | 3.01× | 2.84× | 2.89× | 2.44× |
| Level 5 | 3.76× | 3.56× | 2.35× | 2.17× | 2.20× | 1.83× |
| Level 6 | 9.45× | 9.62× | 7.21× | 6.70× | 7.28× | 5.68× |
| Level 7 | 7.58× | 7.70× | 5.83× | 5.29× | 5.76× | 4.50× |
| Level 8 | 5.71× | 5.83× | 4.54× | 3.80× | 4.30× | 2.88× |
| **Compression, small inputs** |  |  |  |  |  |  |
| 4 KB, level 1 | 1.23× | 1.20× | 1.02× | 1.01× | **0.96×** | **0.81×** |
| 1 KB, level 1 | 8.18× | 6.53× | 6.54× | 6.03× | 6.89× | 7.18× |
| 256 bytes, level 1 | 1.47× | 1.23× | 1.18× | 1.12× | 1.13× | 1.02× |
| 64 bytes, level 1 | 2.06× | 2.03× | 1.78× | 1.88× | 2.04× | 1.91× |
| 4 KB, level 8 | 3.19× | 3.58× | 2.58× | 2.67× | 2.95× | 2.27× |
| 1 KB, level 8 | smallest | smallest | smallest | smallest | smallest | smallest |
| 256 bytes, level 8 | smallest | smallest | smallest | smallest | smallest | smallest |
| 64 bytes, level 8 | 2.08× | 2.03× | 1.81× | 1.89× | 2.05× | 1.91× |
| **Checksums** |  |  |  |  |  |  |
| CRC-32, 1 MB | 1.09× | 0.99× | - | - | 1.43× | **0.92×** |
| CRC-32, 1 KB | 0.99× | **0.90×** | - | - | 1.07× | **0.89×** |
| CRC-32, 64 bytes | **0.89×** | **0.90×** | - | - | **0.77×** | **0.89×** |
| CRC-32, 1 to 1024 bytes | 1.62× | 1.55× | - | - | 1.09× | 1.11× |
| CRC-32, 1 to 64 bytes | 2.74× | 2.52× | - | - | 1.37× | 1.18× |
| Adler-32, 1 MB | 1.38× | 1.37× | - | - | 1.26× | 0.99× |
| Adler-32, 1 KB | 1.13× | 1.04× | - | - | 1.00× | **0.96×** |
| Adler-32, 64 bytes | 1.16× | 1.00× | - | - | 0.98× | **0.79×** |
| Adler-32, 1 to 1024 bytes | 1.46× | 1.43× | - | - | 1.33× | 1.13× |
| Adler-32, 1 to 64 bytes | 2.05× | 2.04× | - | - | 1.87× | 1.40× |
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
| libslz, level 1 | 1.892 | 894 | 727 | 608 | 532 | 707 | 638 | 491 | 900 | 663 | 684 | 642 | 365 | 160 |
| ISA-L, level 0 | 2.153 | 884 | 702 | 566 | 466 | 643 | 600 | 526 | 526 | 375 | 453 | 419 | 231 | 106 |
| zlib-ng, level 1 | 2.429 | 401 | 316 | 277 | 241 | 290 | 270 | 227 | 386 | 294 | 325 | 293 | 175 | 84 |
| ISA-L, level 1 | 2.450 | 879 | 702 | 573 | 474 | 665 | 649 | 448 | 378 | 288 | 256 | 243 | 132 | 77 |
| libdeflate + PRs, level 1 | 2.490 | 906 | 727 | 585 | 504 | 688 | 644 | 491 | 825 | 610 | 620 | 551 | 297 | 129 |
| ISA-L, level 2 | 2.503 | 833 | 672 | 543 | 460 | 629 | 613 | 452 | 336 | 260 | 253 | 240 | 130 | 71 |
| **zmash, level 1** | 2.509 | **1,173** | **942** | **702** | **542** | **829** | **774** | **503** | **1,165** | **825** | **659** | **553** | **307** | **109** |
| ISA-L, level 3 | 2.537 | 535 | 428 | 308 | 208 | 323 | 472 | 161 | 235 | 167 | 173 | 146 | 78 | 38 |
| zlib-ng, level 2 | 2.583 | 254 | 206 | 163 | 145 | 195 | 179 | 140 | 268 | 190 | 209 | 188 | 111 | 51 |
| libdeflate, level 1 | 2.585 | 324 | 268 | 239 | 209 | 249 | 242 | 183 | 325 | 248 | 278 | 253 | 141 | 71 |
| **zmash, level 2** | 2.625 | **1,028** | **821** | **615** | **475** | **729** | **676** | **431** | **994** | **707** | **572** | **482** | **267** | **93** |
| zlib-ng, level 3 | 2.643 | 230 | 187 | 159 | 137 | 175 | 162 | 112 | 231 | 174 | 175 | 155 | 91 | 42 |
| libdeflate + PRs, level 2 | 2.677 | 257 | 204 | 172 | 144 | 186 | 179 | 127 | 251 | 195 | 209 | 169 | 99 | 44 |
| **zmash, level 3** | 2.690 | **825** | **659** | **486** | **377** | **572** | **534** | **342** | **803** | **569** | **458** | **381** | **213** | **72** |
| libdeflate + PRs, level 3 | 2.707 | 230 | 180 | 153 | 130 | 168 | 161 | 89 | 227 | 175 | 184 | 151 | 89 | 39 |
| libdeflate + PRs, level 4 | 2.728 | 214 | 167 | 141 | 119 | 158 | 151 | 104 | 213 | 164 | 169 | 140 | 84 | 37 |
| zlib-ng, level 6 | 2.734 | 131 | 106 | 87 | 78 | 100 | 92 | 69 | 153 | 116 | 109 | 102 | 61 | 25 |
| zlib, level 6 | 2.780 | 44 | 36 | 28 | 25 | 33 | 30 | 25 | 46 | 34 | 36 | 34 | 20 | 9 |
| libdeflate + PRs, level 5 | 2.782 | 195 | 157 | 127 | 111 | 137 | 132 | 85 | 188 | 143 | 157 | 124 | 72 | 33 |
| zlib, level 9 | 2.803 | 21 | 17 | 13 | 12 | 15 | 14 | 11 | 24 | 17 | 17 | 16 | 9 | 4 |
| zlib-ng, level 9 | 2.810 | 59 | 48 | 40 | 36 | 47 | 42 | 35 | 74 | 57 | 51 | 49 | 30 | 13 |
| libdeflate + PRs, level 6 | 2.813 | 172 | 138 | 111 | 97 | 120 | 115 | 74 | 164 | 126 | 136 | 110 | 64 | 29 |
| libdeflate + PRs, level 7 | 2.827 | 140 | 113 | 90 | 80 | 101 | 96 | 60 | 130 | 101 | 108 | 91 | 53 | 24 |
| **zmash, level 4** | 2.831 | **465** | **370** | **281** | **222** | **309** | **305** | **206** | **402** | **292** | **214** | **180** | **104** | **41** |
| libdeflate + PRs, level 8 | 2.843 | 100 | 78 | 63 | 55 | 69 | 66 | 39 | 87 | 67 | 71 | 63 | 36 | 17 |
| **zmash, level 5** | 2.843 | **371** | **296** | **222** | **172** | **254** | **246** | **165** | **328** | **240** | **168** | **137** | **79** | **31** |
| libdeflate + PRs, level 9 | 2.844 | 86 | 67 | 54 | 46 | 60 | 57 | 30 | 75 | 57 | 60 | 54 | 31 | 14 |
| **zmash, level 6** | 2.862 | **364** | **292** | **217** | **168** | **242** | **233** | **152** | **302** | **222** | **163** | **131** | **76** | **29** |
| **zmash, level 7** | 2.870 | **301** | **239** | **178** | **134** | **200** | **191** | **125** | **242** | **178** | **132** | **103** | **60** | **23** |
| **zmash, level 8** | 2.883 | **233** | **185** | **135** | **100** | **148** | **142** | **82** | **183** | **135** | **103** | **74** | **45** | **15** |
| libdeflate + PRs, level 10 | 2.928 | 31 | 25 | 20 | 17 | 20 | 19 | 10 | 32 | 23 | 23 | 20 | 10 | 5 |
| libdeflate + PRs, level 11 | 2.934 | 24 | 19 | 15 | 13 | 15 | 15 | 6 | 24 | 17 | 17 | 14 | 8 | 4 |
| libdeflate + PRs, level 12 | 2.934 | 19 | 15 | 12 | 10 | 12 | 12 | 6 | 19 | 13 | 13 | 11 | 6 | 3 |
<!-- end -->

## Decompression

Files of 1 MB, compressed by zlib -6:

<!-- cpus.py decoding table -->
| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **2,693** | **2,195** | **1,549** | **1,094** | **1,852** | **1,906** | **1,318** | **3,206** | **2,160** | **1,538** | **1,280** | **702** | **262** |
| libdeflate + PRs | 1,665 | 1,328 | 1,100 | 897 | 1,131 | 1,193 | 943 | 2,144 | 1,468 | 1,192 | 1,125 | 717 | 319 |
| libdeflate | 1,410 | 1,151 | 968 | 875 | 1,142 | 1,060 | 951 | 1,480 | 1,140 | 1,189 | 1,130 | 717 | 339 |
| zlib-ng | 1,227 | 984 | 892 | 762 | 957 | 899 | 817 | 1,298 | 965 | 1,015 | 964 | 584 | 314 |
| ISA-L | 1,318 | 1,050 | 948 | 808 | 985 | 920 | 831 | 426 | 320 | 489 | 463 | 272 | 136 |
| zlib | 597 | 471 | 438 | 377 | 449 | 425 | 399 | 577 | 434 | 488 | 471 | 283 | 150 |
<!-- end -->

<details><summary>Small inputs, compressed by zlib -6 and libdeflate -12</summary>

<!-- cpus.py small decoding table -->
64 bytes:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **647** | **534** | **423** | **346** | **460** | **435** | **278** | **679** | **435** | **492** | **426** | **243** | **133** |
| zlib-ng | 349 | 283 | 236 | 174 | 241 | 246 | 126 | 320 | 226 | 262 | 222 | 139 | 75 |
| libdeflate | 321 | 262 | 226 | 168 | 233 | 197 | 188 | 296 | 220 | 220 | 220 | 130 | 68 |
| libdeflate + PRs | 318 | 261 | 225 | 168 | 231 | 198 | 186 | 267 | 202 | 221 | 220 | 130 | 70 |
| zlib | 283 | 226 | 190 | 137 | 194 | 191 | 66 | 227 | 165 | 201 | 170 | 92 | 45 |
| ISA-L | 215 | 135 | 106 | 83 | 136 | 153 | 69 | 107 | 83 | 137 | 112 | 61 | 21 |

1 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **559** | **443** | **374** | **306** | **394** | **378** | **282** | **584** | **363** | **384** | **358** | **224** | **129** |
| libdeflate | 442 | 358 | 336 | 257 | 340 | 289 | 279 | 456 | 332 | 339 | 321 | 201 | 111 |
| libdeflate + PRs | 441 | 357 | 333 | 256 | 335 | 286 | 282 | 437 | 324 | 340 | 321 | 201 | 114 |
| zlib-ng | 382 | 301 | 279 | 214 | 274 | 273 | 201 | 407 | 280 | 314 | 279 | 164 | 92 |
| ISA-L | 341 | 260 | 245 | 197 | 258 | 247 | 188 | 185 | 136 | 223 | 196 | 114 | 60 |
| zlib | 255 | 206 | 182 | 149 | 180 | 176 | 136 | 250 | 174 | 201 | 186 | 109 | 58 |

4 KB:

| MB/s | Ryzen 7 9800X3D | EPYC 9V45 | EPYC 9V74 | EPYC 7763 | Core i5-12400T | Xeon 6975P-C | Core i7-8700B | Apple M4 | Apple M1 | Neoverse V3 | Neoverse N2 | Cortex-A76 | Cortex-A72 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **zmash** | **945** | **763** | **594** | **448** | **631** | **624** | **437** | **1,051** | **657** | **564** | **522** | **317** | **167** |
| libdeflate | 745 | 596 | 577 | 457 | 566 | 514 | 472 | 823 | 566 | 597 | 559 | 348 | 202 |
| libdeflate + PRs | 733 | 594 | 583 | 456 | 566 | 515 | 472 | 806 | 559 | 599 | 559 | 349 | 206 |
| zlib-ng | 682 | 542 | 507 | 398 | 495 | 477 | 387 | 790 | 510 | 557 | 503 | 302 | 175 |
| ISA-L | 648 | 502 | 470 | 380 | 478 | 453 | 363 | 268 | 194 | 315 | 282 | 164 | 89 |
| zlib | 395 | 316 | 290 | 242 | 286 | 274 | 239 | 418 | 276 | 321 | 297 | 177 | 95 |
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

**Sizes at random.** If all messages have the same size, a CPU learns when each one ends, and never guesses wrong. That flatters every checksum. Real messages have different sizes, so there are also tests with 1 to 64 and 1 to 1024 bytes at random, in another order in each round. The servers and the Core i7 still have to time the checksums, so there is a dash.

Not measured here: CPUs without AVX2 or NEON, large files, other kinds of data, and libraries that are rarely the fastest, such as zlib-rs, miniz_oxide and QPL.

## How to renew this page

```sh
bench/setup.sh ~/bench-data          # once for each machine: the other libraries and the test data
bench/cpus.sh >raw.tsv               # on each machine, about three minutes
bench/cpus.py add zen5 raw.tsv       # its name, from the list in cpus.py
bench/cpus.py                        # writes this page, the tables in docs/design.md, and the pictures
```
