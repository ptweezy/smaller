#!/usr/bin/env python3
"""results.py [OPTION...] [DIR] - writes RESULTS.md and its pictures from the numbers that run.py has collected in DIR.

  -n NAME  the library that is compared with all others. Default: zmash
  -o FILE  where to write the page. Default: RESULTS.md in this checkout. The pictures go to docs/ beside it.
  -s DIR   the sources of the other libraries, to count their unsafe code. Default: $BENCH_DATA/libraries/src

DIR is $BENCH_DATA/results/COMMIT by default, like in run.py. If something has to be said about a machine's numbers, for example
that it wasn't idle, write it into DIR/MACHINE/notes.txt.
"""
import csv, datetime, getopt, glob, math, os, re, sys
from collections import defaultdict

import chart, run, unsafe

MACHINES = {"zen5": "Zen 5", "alderlake": "Alder Lake", "m4": "Apple M4", "m1": "Apple M1"}  # others go by their CPU's name
MAIN = {"libdeflate": "libdeflate", "isa-l": "ISA-L", "zlib": "zlib"}  # the most similar ones have columns of their own
NAMES = {  # of the others, where the benchmark's own name says too little
    "isa-l": "ISA-L", "libdeflate+488": "libdeflate + #488", "libdeflate+501": "libdeflate + #501", "7zip": "7-Zip", "zopfli": "Zopfli",
    "ect": "ECT", "aocl": "AOCL", "qpl-sw": "QPL without its accelerator", "cloudflare": "Cloudflare's zlib", "chromium": "Chromium's zlib",
    "dougallj": "dougallj's zlib", "klauspost": "klauspost/compress", "apple": "Apple's libcompression", "apple-zlib": "Apple's zlib",
    "zlib-small": "zlib for small inputs", "crc32fast+simd-adler32": "crc32fast, simd-adler32",
}  # fmt: skip
TWO_CRATES = {"crc32fast+simd-adler32": ("crc32fast", "simd-adler32")}  # in one shared object, each with a checksum
BEST = "the best other"
BY_FILE = "d-whole", "d-made", "c-whole", "c-kinds", "c-full"  # tests with a table that has every file in it
SMALLEST = "c-max", "c-max-kinds", "c-max-1024"  # tests about who makes the smallest output, however long it takes
FEW = 6  # tables with more rows than this have all machines in one line, and each for itself in a fold
SHOWN = 25  # so many losses are listed outside of a fold
WIN = 1.03  # less can come from where the linker happens to put a loop
SAME = 1.001  # up to 0.1% more output still counts as the same size
WHOLE = 1 << 30  # stands for the size of a whole file

SILESIA = "The complete files of the Silesia corpus: 5 to 51 MB each, 212 MB together."
FILES_1M = "1 MiB from the middle of each file of the Silesia corpus, 12 files that many compressors are tested with (texts, programs, databases, pictures)"
KINDS = "1 MiB each of other things that people compress, some of them unusual."
OTHER_KINDS = {  # what the files of these tests are, where the name doesn't say it
    "zeros": "nothing but zeros", "period7": "7 bytes, again and again", "period256": "256 bytes, again and again",
    "period1000": "1000 bytes, again and again", "words": "a list of words, in order", "syscsv": "a real CSV table",
    "csv": "a CSV table, made up", "enwik8-2m": "Wikipedia", "elf": "a program for Linux", "hex": "random bytes as hexadecimal digits",
    "base64": "random bytes as base64", "headers": "C and C++ headers", "dna": "random DNA letters", "sysxml": "a real XML file",
    "sysjson": "real JSON files", "jsonrec": "JSON records, made up", "log": "a log, made up", "html": "web pages",
    "manpages": "manuals, compressed already", "mozilla.gz8m": "a gzip file", "text": "a text", "binary": "a program",
}  # fmt: skip
SHAPES = {"1": "a single block", "2": "blocks of 100 symbols", "3": "no matches", "4": "codes of up to 15 bits", "5": "a flush every 1000 bytes"}
OLD = (
    "x86 CPUs from before 2013 lack AVX2, and so do most of Intel's Pentium, Celeron and Atom CPUs up to 2021, and virtual machines "
    "that hide it. The libraries only see SSE4.2, POPCNT, PCLMULQDQ and AES here (`bench -x 2`), but it is still this CPU that runs the code."
)
PIECES = "The files of 1 MB as streams: input and room for the output come in pieces of"
TESTS = {  # what they are called, and what one has to know about them
    "d-whole": ("files of 1 MB", f"{FILES_1M}, compressed by zlib -6, libdeflate -12, libdeflate -1 and ISA-L -1."),
    "d-full": ("large files", SILESIA),
    "d-kinds": ("20 other kinds of data", KINDS),
    "d-made": (
        "streams of many compressors",
        "The files of 1 MB again. Every compressor makes other kinds of blocks. ISA-L -10 is its fastest level with static "
        "codes. The unusual ones are valid, but no usual compressor makes them.",
    ),
    "d-one-block": ("one huge block", "The complete files of the Silesia corpus, each as a single block."),
    "d-zlib": ("zlib format", "With its header and Adler-32 checksum."),
    "d-gzip": ("gzip format", "With its header and CRC-32 checksum."),
    "d-new": (
        "with a new decompressor each time",
        "Programs that only call a library now and then also pay for making its context and for freeing it. In all other "
        "tests, one context does everything. Pieces of the files of 1 MB, compressed by zlib -6.",
    ),
    "ds-64k": ("in pieces of 64 KB", f"{PIECES} 64 KB."),
    "ds-4k": ("in pieces of 4 KB", f"{PIECES} 4 KB."),
    "c-whole": ("files of 1 MB", f"{FILES_1M}."),
    "c-full": ("large files", f"{SILESIA} Only those levels take part that do more than about 30 MB/s."),
    "c-kinds": ("20 other kinds of data", KINDS),
    "c-max": ("the smallest output", "The files of 1 MB, beside the compressors that take as long as they like."),
    "c-max-kinds": ("the smallest output, 20 other kinds of data", KINDS),
    "c-max-1024": ("the smallest output, pieces of 1 KB", "From all over the files of 1 MB."),
    "c-new": ("1 KB with a new compressor each time", "What it takes to make its context and to free it counts, too."),
    "cs-64k": ("in pieces of 64 KB", f"{PIECES} 64 KB. libdeflate can't do that."),
    "cs-1k": (
        "messages of 1 KB",
        "The files of 1 MB, sent in parts of 1 KB. Behind each part is a flush, so that whoever gets it can use it at once. "
        "libdeflate can't do that.",
    ),
    "c-stored": (
        "level 0",
        "It only stores the data, without compressing it. With small pieces, a call takes a few nanoseconds, and then it "
        "matters where code and data happen to lie in memory: copies of the same library were up to a quarter apart.",
    ),
    "k-0": ("CRC-32", ""),
    "k-1": ("Adler-32", ""),
    "d-plain": ("x86 CPUs without AVX2", f"{OLD} Pieces of the files of 1 MB, compressed by zlib -6."),
    "c-plain": ("x86 CPUs without AVX2", f"{OLD} Pieces of 64 KB from the files of 1 MB."),
    "kplain-0": ("CRC-32, x86 CPUs without AVX2", OLD),
    "kplain-1": ("Adler-32, x86 CPUs without AVX2", OLD),
}
for mode in "dc":
    TESTS |= {f"{mode}-{s}": (f"{s} bytes" if s < 1024 else f"{s >> 10} KB", "") for s in run.SMALL}
AREAS = {  # the rows of the summary: what they are called, and which tests they are about
    "Decompression, 1 MB and more": ["d-whole", "d-full", "d-kinds", "d-made", "d-one-block"],
    "Decompression, 64 bytes to 64 KB": [*(f"d-{s}" for s in run.SMALL), "d-new"],
    "Decompression of zlib and gzip data": ["d-zlib", "d-gzip"],
    "Decompression in pieces": ["ds-64k", "ds-4k"],
    "Compression, 1 MB and more": ["c-whole", "c-full", "c-kinds"],
    "Compression, 64 bytes to 64 KB": [*(f"c-{s}" for s in run.SMALL), "c-new"],
    "Compression to the smallest output": ["c-max", "c-max-kinds", "c-max-1024"],
    "Compression in pieces": ["cs-64k", "cs-1k"],
    "Level 0, which only stores": ["c-stored"],
    "CRC-32 and Adler-32": ["k-0", "k-1"],
    "Everything on x86 CPUs without AVX2": ["d-plain", "c-plain", "kplain-0", "kplain-1"],
}
CRATES = {  # whose unsafe code is counted: where its sources are, and what it does
    "zlib-rs": ("zlib-rs/zlib-rs", "decoder, encoder, checksums"),
    "libz-rs-sys": ("zlib-rs/libz-rs-sys", "the C interface of zlib-rs"),
    "miniz_oxide": ("miniz_oxide/miniz_oxide", "decoder, encoder, Adler-32"),
    "zune-inflate": ("zune-image/crates/zune-inflate", "decoder"),
    "fdeflate": ("fdeflate", "decoder, encoder"),
    "crc32fast": ("crc32fast", "CRC-32"),
    "simd-adler32": ("simd-adler32", "Adler-32"),
}
SETTINGS = {  # of sizes.py, for programs
    "own": "a C program with each project's own settings",
    "O2": "a C program with -O2 for all",
    "O3": "a C program with -O3 for all",
    "Os": "a C program with -Os for all",
    "rust": "a Rust program",
}
COMPLETE = {"own": "its own settings", "O2": "-O2", "O3": "-O3", "Os": "-Os"}  # the same for complete shared libraries
GOALS = {"x86-64": 72000, "64-bit ARM": 60000}  # bytes: see docs/design.md and size.sh
OLDER = {"x86-64": "the older libdeflate 1.19 in Ubuntu 24.04 (62,288 bytes)"}
NOTHING, UNKNOWN = "not there yet", "not measured"
WORDS = """- **Speed** is that of a single thread, in MB/s: 1,000,000 bytes per second of the data as it is without compression, in both directions.
- The **ratio** is the size of the data divided by the size of the compressed output. At 2.500, a million bytes become 400,000. Larger is better.
- **Levels** say how hard a compressor tries: higher ones take longer and make smaller output. "-6" is level 6. The numbers mean something else in each library (Zopfli's are its iterations, and ECT's -10060 has 60 of them), so they aren't compared with each other: a level of {us} stands beside the fastest level of the other library whose output is not larger. (0.1% more still counts as the same size.)
- **In pieces** means that the data arrives bit by bit, as from a network, and the library never sees all of it at once.
- **2.00 win** means that {us} is twice as fast at the same work, and **0.50 loss** that it is half as fast. A win is more than {WIN} times as fast, and a loss less than {LOSS} times. What is in between is a **tie**: such small differences can come from chance, for example from where the code lies in memory. "None as small" means that one of the two has no level whose output is as small as the other's, so there is no speed to compare. That is a win or a loss, too.
- **The best other** is the fastest of all others that take part in the same test, which can be another one in each comparison. "libdeflate + #488" and "libdeflate + #501" are libdeflate with an open pull request that no release contains yet: a faster decoder, and a faster level 1.
"""
TWO_WAYS = """Compression has two lines. In one of them, each level of {us} stands beside the fastest level of all others whose output isn't larger. "The others' best levels" are the other way round: all levels of other libraries that no other one beats on both speed and size, and beside each the fastest level of {us} whose output isn't larger. That shows where others are faster with larger output, or make smaller output than {us} can.

"""
INTRO = {
    "Decompression": "MB/s are 1,000,000 bytes of output per second.",
    "Compression": "MB/s are 1,000,000 bytes of input per second. In brackets is the level of the other library: always its "
    "fastest one whose output isn't larger.",
    "Checksums": "MB/s are 1,000,000 bytes per second, for pieces of different sizes from all over a file of 1 MiB.",
    "Binary size": "Never for a certain CPU: every library contains versions of its code for several CPUs, and picks one at run time. "
    '"Its own settings" are those that a project makes a release with if nobody changes anything, here from its newest source code. On Linux, '
    "gcc and clang both do that, and the smaller number counts. The other columns are the same settings for all. The system's package is often an "
    "older version, and can be smaller: then the table at the top of this page has that number. First the complete shared libraries, then what a "
    "library adds to a program: a small "
    "static C program that only decompresses, only compresses, or does both gets larger by this much, in KB of 1,000 bytes. What "
    "it can't reach is left out there. In a C program, zlib-rs brings Rust's standard library along, and on Linux 7-Zip that of "
    "C++. The Rust program is what `cargo build --release` makes if nobody changes its settings, and its format is zlib.",
    "Memory": "The most KB of 1,000 bytes that a library needs for a file, with its context, but without the file and the room "
    "for the output: for all of it at once, or in pieces of 64 KB. Measured with a file of 1 MB (`mozilla`) by "
    "`bench/memory.c`. The levels are in brackets.",
    "Unsafe code": "Counted by `bench/unsafe.py`, without tests, comments and strings.",
}


# ---- Texts


def number(x):
    return f"{x:,.0f}" if x >= 100 or x == int(x) else f"{x:.1f}" if x >= 10 else f"{x:.2f}"


def times(x):
    return f"{x:.{2 if x >= 0.095 else 3}f}" if x < 9.95 else f"{x:,.0f}"


def title_of(name):
    return {"c": "Compression, ", "d": "Decompression, ", "k": ""}[name[0]] + TESTS[name][0]


def heading_of(name):
    """The heading of the section about a test. All sizes of pieces that get decompressed are in one."""
    return "Decompression, 64 bytes to 64 KB" if name[0] == "d" and name[2:].isdigit() else title_of(name)


def link_to(name):
    """The title of a test, as a link to its section. GitHub makes the name of a heading's anchor like this."""
    return f"[{title_of(name)}](#{re.sub(r'[^a-z0-9 -]', '', heading_of(name).lower()).replace(' ', '-')})"


def called(lib, level=None):
    return NAMES.get(lib, lib) + f" -{level}" * (level is not None)


# How many times as fast we are can also be infinite, if nothing else makes output this small, or 0, if we have nothing as small.


def outcome(x):
    return "loss" if x < 1 / WIN else "win" if x > WIN else "tie"


def verdict(x):
    if x in (0, float("inf")):
        return "win: none as small" if x else "**loss: none as small**"
    return f"**{times(x)} loss**" if outcome(x) == "loss" else f"{times(x)} {outcome(x)}"


def mean(factors):
    """The geometric mean. Where one side has nothing as small, there is no number, and that only counts if it is so everywhere."""
    logs = [math.log(f) for f in factors if 0 < f < float("inf")]
    return math.exp(sum(logs) / len(logs)) if logs else min(factors, default=float("inf"))


def score(factors):
    """How many of them are losses, ties and wins"""
    many = {"loss": "losses", "tie": "ties", "win": "wins"}
    counts = [(o, sum(outcome(f) == o for f in factors)) for o in many]
    return ", ".join(("**{} {}**" if o == "loss" else "{} {}").format(n, o if n == 1 else many[o]) for o, n in counts if n)


def spread(factors):
    """Many comparisons in a few words"""
    if len(set(factors)) == 1:
        return verdict(factors[0]) if len(factors) == 1 or factors[0] in (0, float("inf")) else f"{score(factors)}: {times(factors[0])}"
    numbers = sorted(f for f in factors if 0 < f < float("inf"))
    ends = list(dict.fromkeys(times(f) for f in (numbers[:1] + numbers[-1:])))
    text = score(factors) + f": {' to '.join(ends)}" * bool(ends) + f", mean {times(mean(numbers))}" * (len(ends) > 1)
    ours, theirs = factors.count(0), factors.count(float("inf"))
    return text + f", and {ours} with nothing as small" * bool(ours) + f", and {theirs} where nothing else is as small" * bool(theirs)


def together(factors):
    """The same comparison on several machines, in as few words as possible: from the worst to the best one"""
    words = [verdict(0)] if 0 in factors else []
    if numbers := sorted(f for f in factors if 0 < f < float("inf")):
        low, high = numbers[0], numbers[-1]
        if outcome(low) != outcome(high):
            words.append(f"{verdict(low)} to {verdict(high)}")
        else:
            text = " to ".join(dict.fromkeys((times(low), times(high)))) + f" {outcome(low)}"
            words.append(f"**{text}**" if "loss" in text else text)
    return " or ".join(words + [verdict(float("inf"))] * (float("inf") in factors))


def ratios(numbers):
    """One ratio, or the lowest and the highest one if CPUs get different output"""
    return " to ".join(dict.fromkeys(f"{x:.3f}" for x in (min(numbers), max(numbers))))


def size_text(size):
    return "whole files" if size == WHOLE else f"{size} byte{'s' * (size > 1)}" if size < 1024 else f"{size >> 10} KB"


def listed(names):
    """Names in a sentence. If there is an "and" in one of them already, commas come between all."""
    last = ", and " if any(" and " in n for n in names) else " and "
    return ", ".join(names[:-1]) + last * (len(names) > 1) + names[-1]


def table(head, rows):
    lines = [head, ["---" if i == 0 or h in ("CPU", "compilers", "what it is") else "---:" for i, h in enumerate(head)], *rows]
    return "\n".join("| " + " | ".join(map(str, r)) + " |" for r in lines) + "\n"


def fold(title, text):
    return f"<details><summary>{title}</summary>\n\n{text}\n</details>\n"


# ---- Numbers


def load(folder, name):
    """All parts of a test together, in run.read's form"""
    d = defaultdict(dict)
    file, _, sum = name.partition("-") if name[0] == "k" else (name, "", "")
    for path in glob.glob(f"{folder}/{file}.[0-9]*.tsv"):
        for (lib, level), cells in run.read(path).items():
            if not sum:
                d[lib, level].update(cells)
            elif level == int(sum):
                d[TWO_CRATES.get(lib, (lib, lib))[level], 0].update(cells)
    return d


def all_cases(d):
    return sorted(set().union(*d.values()))


class Row:
    """Our library at one level for some cases of a test on one machine, beside the most similar ones and the best of all
    others. Each of them takes part with its fastest level whose output isn't larger."""

    def __init__(self, d, us, cases, level=0):
        time, bytes, size = run.total({c: d[us, level][c] for c in cases})
        self.speed, self.ratio = bytes / time * 1000, bytes / size if size else 0
        self.ratios, others = {}, {}  # of the other libraries: {(library, level): what}
        for key, cells in d.items():
            if key[0] != us and all(c in cells for c in cases):
                t, _, s = run.total({c: cells[c] for c in cases})
                self.ratios[key] = bytes / s if s else 0
                others[key] = t / time if s <= size * SAME else float("inf")
        self.against = {}  # {who: (how many times as fast we are, (library, level))}. Infinite: nothing of it is as small
        for who in [*MAIN, BEST]:
            own = {k: f for k, f in others.items() if who in (k[0], BEST)}
            if own:
                best = min(own, key=own.get)
                self.against[who] = own[best], best

    def factor(self):
        return self.against[BEST][0] if BEST in self.against else float("inf")

    def cell(self, who, level=False):
        if who not in self.against:
            return "-"
        factor, (lib, q) = self.against[who]
        name = f"{called(lib) if who == BEST else ''}{f' -{q}' * level}".strip()
        return verdict(factor) + f" ({name})" * (bool(name) and factor != float("inf"))


class Back(Row):
    """The same the other way round: one level of another library, beside our fastest level whose output isn't larger. The
    factor is 0 if we have none."""

    def __init__(self, d, us, key, speed, ratio, factor, level, best):
        self.other_speed, self.other_ratio, self.level, self.speed = speed, ratio, level, speed * factor
        if factor:
            _, bytes, size = run.total(d[us, level])
            self.ratio = bytes / size
        self.ratios = {key: ratio}
        self.against = {who: (factor, key) for who in (key[0], BEST) if who in MAIN or who == BEST and best}


def compare(data, us, group, level=0):
    """{row: {machine: Row}}, where group tells the row of a case (file, size, stream)"""
    rows = defaultdict(dict)
    for machine, d in data.items():
        groups = defaultdict(list)
        for c in all_cases(d):
            groups[group(c)].append(c)
        for row, cases in groups.items():
            if all(c in d.get((us, level), {}) for c in cases):
                rows[row][machine] = Row(d, us, cases, level)
    return rows


def complete(d):
    """{(library, level): (time, bytes, compressed bytes) of all files together}, for those that did all of them"""
    cases = all_cases(d)
    return {k: run.total(v) for k, v in d.items() if len(v) == len(cases)}


def fastest_as_small(full, us, size):
    """The time and the level of our fastest one whose output isn't larger, or (0, None) if there is none"""
    return min(((t, level) for (lib, level), (t, _, s) in full.items() if lib == us and s <= size * SAME), default=(0, None))


def best_others(d, us, main=False):
    """What the best levels of other libraries are up against: {(library, level): (MB/s, ratio, factor, our level)}. Best are
    those that no other one beats on both speed and size; the factor is that of our fastest level that is as small. Whoever
    doesn't make the data smaller doesn't count. main: all levels of the most similar ones, too."""
    full = {k: t for k, t in complete(d).items() if k[0] == us or t[2] * 1.01 < t[1]}
    out = {}
    best = run.frontier({k: v for k, v in full.items() if k[0] != us})
    for k in dict.fromkeys([*[k for lib in MAIN for k in sorted(full) if k[0] == lib and main], *best]):
        time, bytes, size = full[k]
        ours = fastest_as_small(full, us, size)
        out[k] = bytes / time * 1000, bytes / size, ours[0] and time / ours[0], ours[1]
    return out


# ---- The section of a test


SAME_LEVELS = {}  # {(test, level): the last one of those behind it that make the same output}


def level_name(name, level):
    last = SAME_LEVELS.get((name, level))
    return f"{level} to {last}" if last else str(level)


def some_levels(name, them):
    """Several levels in a few words"""
    rows = []
    for level in them:
        if not rows or level > rows[-1][-1] + 1:
            rows.append([])
        rows[-1].append(level)
    return listed([w for row in rows for w in ([f"-{row[0]} to -{row[-1]}"] if len(row) > 2 else [f"-{level_name(name, level)}" for level in row])])


def has_levels(name):
    return name[0] == "c" and name != "c-stored"


def not_everywhere(data, us):
    """A sentence about the libraries that only take part in the tests about the smallest output"""
    names = [name for name in data if has_levels(name)]
    those = lambda smallest: {called(lib) for name in names if (name in SMALLEST) == smallest for d in data[name].values() for lib, _ in d}
    only = sorted(those(True) - those(False) - {called(us)}) if those(False) else []
    return only and f"""{listed(only)} only take{'s' * (len(only) == 1)} part in the tests to the smallest output. In all others, "as small" is about the rest."""


def rows_of(name):
    """What the rows of a test's table are, and to which one a case belongs"""
    if name in ("d-whole", "d-made"):
        return "Stream", lambda c: c[2]
    if name[0] == "k" or name in ("d-zlib", "d-gzip", "d-new", "d-plain", "c-stored") or name[2:].isdigit():
        return "Size", lambda c: c[1] or WHOLE
    return "File", lambda c: c[0]


def comparisons(name, data, us):
    """All rows of a test's table: {row: {machine: Row}}"""
    if not has_levels(name):
        return compare(data, us, rows_of(name)[1])
    if name in SMALLEST:  # only who makes less counts there, so the rows are the levels of the others
        return other_way(data, us)
    ours = sorted({level for d in data.values() for lib, level in d if lib == us and level})  # level 0 has a test of its own
    rows, last = {}, None
    for level in ours:
        if by := compare(data, us, lambda c: "all", level).get("all"):
            sizes = {(m, c): size for m, d in data.items() for c, (_, _, size) in d.get((us, level), {}).items()}
            if last and sizes == last[1]:  # small inputs get the same from several levels, and that counts once
                rows[last[0]] = by | rows[last[0]]
                SAME_LEVELS[name, last[0]] = level
            else:
                rows[level], last = by, (level, sizes)
    return rows


def other_way(data, us):
    """All levels of MAIN and the best ones of all others, each beside our fastest one that is as small: {(library, level): {machine: Back}}"""
    rows = defaultdict(dict)
    for m, d in data.items():
        best = best_others(d, us)
        for key, numbers in best_others(d, us, True).items():
            rows[key][m] = Back(d, us, key, *numbers, key in best)
    return dict(sorted(rows.items(), key=lambda row: next(iter(row[1].values())).other_ratio))


def worst(by):
    return min(row.factor() for row in by.values())


def in_order(kind, rows):
    """Sizes in their order, and all others by how badly they do"""
    return sorted(rows) if kind == "Size" else sorted(rows, key=lambda r: worst(rows[r]))


def name_of(kind, row):
    if kind == "Size":
        return size_text(row)
    if kind == "Stream":
        lib, _, level = row.rpartition("-")
        return f"unusual: {SHAPES[level]}" if lib == "shapes" else called(lib, level)
    return f"`{row}`" + (f" ({OTHER_KINDS[row]})" if row in OTHER_KINDS else "")


def beside_all(kind, rows):
    """A table with a line for each row and machine, and columns for the most similar ones and the best of all others"""
    lines = []
    for row in in_order(kind, rows):
        for i, (m, r) in enumerate(rows[row].items()):
            lines.append([name_of(kind, row) if i == 0 else "", MACHINES[m], number(r.speed), *(r.cell(who) for who in [*MAIN, BEST])])
    return table([kind, "CPU", "MB/s", *MAIN.values(), BEST], lines)


def beside_each(by, level=False):
    """The cells of a row with all machines in it: beside each library of MAIN, and beside the best of all others"""
    cells = []
    for who in [*MAIN, BEST]:
        against = [row.against[who] for row in by.values() if who in row.against]
        names = {f"{called(lib) if who == BEST else ''}{f' -{q}' * level}".strip() for factor, (lib, q) in against if factor != float("inf")} - {""}
        cells.append(together([factor for factor, _ in against]) + f" ({' or '.join(sorted(names))})" * (0 < len(names) < 3) if against else "-")
    return cells


def speeds(name, data, us, rows):
    """All tables of a test without levels"""
    kind = rows_of(name)[0]
    if len(rows) <= FEW or len(data) == 1:
        text = beside_all(kind, rows) + "\n"
    else:
        lines = [[name_of(kind, row), *beside_each(rows[row])] for row in in_order(kind, rows)]
        text = table([kind, *MAIN.values(), BEST], lines) + "\n" + fold("Each CPU for itself, and MB/s", beside_all(kind, rows))
    if name in BY_FILE:
        text += fold("File by file", beside_all("File", compare(data, us, lambda c: c[0])))
    return text


def levels(name, data, us, rows):
    """All tables of a test with levels"""
    lines = [[level_name(name, level), ratios([r.ratio for r in by.values()]), *beside_each(by, True)] for level, by in rows.items()]
    text = table(["Level", "ratio", *MAIN.values(), BEST], lines) + "\n"

    for m, d in data.items():
        mine = {level: by[m] for level, by in rows.items() if m in by}
        lines = [[level_name(name, level), f"{r.ratio:.3f}", number(r.speed), *(r.cell(who, True) for who in [*MAIN, BEST])] for level, r in mine.items()]
        inside = table(["Level", "ratio", "MB/s", *MAIN.values(), BEST], lines)

        lines = []
        for (lib, level), (speed, ratio, factor, ours) in best_others(d, us, True).items():
            lines.append([called(lib, level), f"{ratio:.3f}", number(speed), verdict(factor) + f" (-{ours})" * bool(factor)])
        inside += f"\nThe other way round: the others' best levels, and the fastest one of {us} whose output is as small.\n\n"
        inside += table(["Library and level", "ratio", "MB/s", us], lines)

        if name in BY_FILE:
            files = {level: compare({m: d}, us, lambda c: c[0], level) for level in mine}
            order = sorted(set().union(*files.values()), key=lambda f: min(worst(r[f]) for r in files.values() if f in r))
            lines = [[name_of("File", f), *(verdict(r[f][m].factor()) if f in r else "-" for r in files.values())] for f in order]
            inside += "\nEvery file at every level, beside the best other.\n\n" + table(["File", *(f"-{level_name(name, level)}" for level in files)], lines)
        text += fold(f"More for {MACHINES[m]}", inside)
    return text


def smallest_output(name, data, us, rows):
    """The table of a test about the smallest output: the others' levels, and how fast we are if we have something as small"""
    lines = []
    for (lib, level), by in rows.items():
        cells = [f"{number(by[m].other_speed)}; {verdict(factor := by[m].against.get(BEST, by[m].against.get(lib))[0])}" + f" (-{by[m].level})" * bool(factor) if m in by else "-" for m in data]
        lines.append([called(lib, level), ratios([r.other_ratio for r in by.values()]), *cells])
    text = f"The others' levels with their MB/s, and beside each the fastest level of {us} whose output is as small.\n\n"
    return text + table(["Library and level", "ratio", *(MACHINES[m] for m in data)], lines)


def section_of(name, data, us, rows):
    words = TESTS[name][1]
    text = (smallest_output if name in SMALLEST else levels if has_levels(name) else speeds)(name, data, us, rows)
    return f"### {heading_of(name)}\n\n" + f"{words}\n\n" * bool(words) + text + "\n"


def small_sizes(data, us, rows):
    """d-64 to d-65536 have one table for all of them"""
    there = [name for name in (f"d-{s}" for s in run.SMALL) if name in data]
    if not there:
        return ""
    text = f"### {heading_of(there[0])}\n\nPieces from all over the files of 1 MB, compressed by zlib -6 and libdeflate -12.\n\n"
    return text + beside_all("Size", {size: by for name in there for size, by in rows[name].items()}) + "\n"


# ---- Pictures


def decompression(data, us):
    """How many times as fast as zlib they decompress streams of zlib -6, from small to large ones, for each machine"""
    sizes = {f"d-{s}": s for s in run.SMALL} | {"d-whole": 1 << 20}
    panels = {}
    for name, size in sizes.items():
        for m, row in compare(data.get(name, {}), us, lambda c: c[2]).get("zlib-6", {}).items():
            if "zlib" in row.against:
                lines = panels.setdefault(MACHINES[m], {who: [] for who in (us, *MAIN, BEST)})
                times_zlib = row.against["zlib"][0]
                lines[us].append((size, times_zlib))
                for who, (factor, _) in row.against.items():
                    lines[who].append((size, times_zlib / factor))
    title = f"Decompression with {us} and other libraries, compared with zlib"
    names = [us, *MAIN.values(), BEST]
    x_ticks = {s: size_text(s).replace(" bytes", " B") if s < 1 << 20 else "1 MB" for s in sizes.values()}
    return panels and chart.draw(title, "size of the output", "times as fast as zlib", panels, names, x_ticks, start=0)


def compression(data, us):
    """How fast they compress and how well at all levels, for each machine"""
    panels, labels = {}, {}
    for m, d in data.get("c-whole", {}).items():
        full = {k: run.total(v) for k, v in d.items() if len(v) == len(all_cases(d)) and k != (us, 0)}
        libs = [us, *MAIN, *sorted({lib for lib, _ in full} - {us, *MAIN})]
        levels = {lib: sorted(level for name, level in full if name == lib) for lib in libs}
        points = {k: (bytes / time * 1000, bytes / size) for k, (time, bytes, size) in full.items()}
        panels[MACHINES[m]] = {lib: [points[lib, level] for level in levels[lib]] for lib in libs}
        labels[MACHINES[m]] = {lib: {None: called(lib).replace("libdeflate ", "")} for lib in libs[4:]} | {us: {levels[us].index(q): f"-{q}" for q in levels[us][:1] + levels[us][-1:]}}
    title = f"Speed and compression ratio of {us} and other libraries"
    return panels and chart.draw(title, "MB/s", "compression ratio", panels, [us, *MAIN.values(), "others"], labels=labels)


def overview(us, factors):
    """All comparisons beside the best other, for each area: {title: [factor]}"""
    is_a = lambda what: lambda f: outcome(f) == what
    kinds = {f"{us} is slower": ("#d1362f", is_a("loss")), "a tie": ("#8a8a8a", is_a("tie")), f"{us} is faster": ("#257de0", is_a("win"))}
    ends = f"{us} isn't: as small", "no other one: is as small"
    return chart.dots(f"How fast {us} is beside the best other library", "times as fast as the best other library", factors, kinds, ends)


PICTURES = (
    ("Decompression", decompression, "How many times as fast as zlib each library decompresses what zlib -6 makes of the files of 1 MB, and of pieces of them. Where no gray line can be seen, one of the three others is the best one."),
    ("Compression", compression, 'All levels with the files of 1 MB: the farther up and to the right, the better. "+ #501" is libdeflate with that pull request.'),
)


# ---- Summaries


def factors_of(names, rows):
    """All numbers of these tests: beside each library of MAIN, and beside the best of all others"""
    measured = [row for n in names for by in rows.get(n, {}).values() for row in by.values()]
    return [[row.against[who][0] for row in measured if who in row.against] for who in [*MAIN, BEST]]


def in_numbers(factors):
    """How many comparisons end in which way, and the lowest, the mean and the highest factor, for the first table"""
    numbers = [f for f in factors if 0 < f < float("inf")]
    slower, ties, faster = (sum(outcome(f) == o for f in numbers) for o in ("loss", "tie", "win"))
    lost = [f"**{n}**" if n else "-" for n in (slower, factors.count(0))]
    ends = [times(x) for x in (min(numbers), mean(numbers), max(numbers))] if numbers else ["-"] * 3
    return [*lost, *(n or "-" for n in (ties, faster, factors.count(float("inf")))), *ends]


def areas(machines, rows, back):
    """What the two tables on top and their picture are about, with the areas that lose most often in front: {title: (the
    factors beside the best other on each machine, those of all machines beside each of MAIN and the best other)}"""
    out = {}
    for area, names in AREAS.items():
        for title, rows_ in (area, rows), (f"{area}: the others' best levels", back):
            factors = factors_of(names, rows_)
            if factors[-1]:
                by = [[row.against[BEST][0] for n in names for r in rows_.get(n, {}).values() if m in r and BEST in (row := r[m]).against] for m in machines]
                out[title] = by, factors
    share = lambda title: sum(outcome(f) == "loss" for f in out[title][1][-1]) / len(out[title][1][-1])
    return {title: out[title] for title in sorted(out, key=share, reverse=True)}


def at_a_glance(data, us, rows, machines):
    """Two short tables: all levels with the files of 1 MB, and decompression from small to large"""
    def cells(by, everyone=machines):
        for m in machines:
            factor = (row := by.get(m)) and row.factor()
            nobody = f"no other{' in this test' * (m not in everyone)} is as small"
            text = row and f"{number(row.speed)} ({f'{times(factor)}×' if factor < float('inf') else nobody})"
            yield f"**{text}**" if row and outcome(factor) == "loss" else text or "-"

    def beside_everyone(level, by):
        """The same, but where no other one is as small, beside those that only take part in the test about the smallest output"""
        same_files = {m: d for m, d in data.get("c-max", {}).items() if m in by and all_cases(d) == all_cases(data["c-whole"][m])}
        slow = compare(same_files, us, lambda c: "all", level).get("all", {})
        return cells({m: slow.get(m, row) if row.factor() == float("inf") else row for m, row in by.items()}, slow)

    names, text = [MACHINES[m] for m in machines], ""
    if "c-whole" in rows:
        lines = [[level_name("c-whole", level), ratios([r.ratio for r in by.values()]), *beside_everyone(level, by)] for level, by in rows["c-whole"].items()]
        text += f"The files of 1 MB at every level of {us}: MB/s, and in brackets, how many times as fast as the best other library that is.\n\n" + table(["Level", "ratio", *names], lines) + "\n"
    sizes = {size_text(s): f"d-{s}" for s in run.SMALL} | {"1 MB": "d-whole"}
    unpacked = {size: by for size, name in sizes.items() if (by := compare(data.get(name, {}), us, lambda c: c[2]).get("zlib-6"))}
    if unpacked:
        text += "The same for decompressing what zlib -6 makes of these files, and of pieces of them:\n\n"
        text += table(["Size", *names], [[size, *cells(by)] for size, by in unpacked.items()]) + "\n"
    return text


def beside_everybody(folder, machines, us):
    """A table with a line for every other library, from the tests in which all take part and the one about the smallest output:
    how many times as fast we are at decompressing the files of 1 MB, and at making something as small of them as its fastest
    level, level 6 and the one with the smallest output"""
    cells = defaultdict(lambda: [[], [], [], []])  # {library: [[(factor, level) on each machine] for each column]}
    for m in machines:
        full = complete(load(f"{folder}/{m}", "d-all"))
        for lib, level in full:
            if lib != us and (us, 0) in full:
                cells[lib][0].append((full[lib, level][0] / full[us, 0][0], None))
        there = set()
        for name in "c-all", "c-max":
            d = load(f"{folder}/{m}", name)
            full = complete(d)
            for lib, levels in run.ends(d).items():
                if lib == us or lib in there or not any(k[0] == us for k in full):
                    continue
                there.add(lib)
                for i, level in enumerate(levels, 1):
                    if level is not None:
                        time, _, size = full[lib, level]
                        ours = fastest_as_small(full, us, size)[0]
                        cells[lib][i].append((ours and time / ours, level))
    failed = look_through(folder, machines, "d-all")[0]
    lines = []
    for lib in sorted(cells, key=lambda lib: min(f for column in cells[lib] for f, _ in column)):
        line = [called(lib)]
        for column in cells[lib]:
            by_level = defaultdict(list)  # the fastest level can be another one on another machine
            for factor, level in column:
                by_level[level].append(factor)
            line.append("; ".join(together(f) + f" (-{level})" * (level is not None) for level, f in by_level.items()) or "-")
        if not cells[lib][0] and lib in failed:
            line[1] = "can't do all files"
        lines.append(line)
    return lines and table(["Library", "decompression", "its fastest level", "level 6", "its smallest output"], lines)


def losses(rows, back, machines):
    """Every comparison with the best other that we lose, the worst first, unless we have nothing as small: how many there are,
    and a line for each library that wins at something, with all machines in it"""
    lost, listed = defaultdict(dict), set()  # {(test, row, our level, library, its level): {machine: Row}}
    for name, tests in [*rows.items(), *back.items()]:
        for row, by in tests.items():
            for m, r in by.items():
                factor, (lib, level) = r.against.get(BEST, (1, (None, 0)))
                if not factor or outcome(factor) != "loss" or isinstance(r, Back) and (name, m, lib, level) in listed:
                    continue
                listed.add((name, m, lib, level))
                ours = r.level if isinstance(r, Back) else row if has_levels(name) else None
                lost[name, None if has_levels(name) else row, ours, lib, level][m] = r
    lines = []
    for (name, row, ours, lib, level), by in lost.items():
        what, theirs = title_of(name), called(lib)
        if has_levels(name):
            what += f": -{ours}, ratio {ratios([r.ratio for r in by.values()])}"
            theirs = f"{called(lib, level)}, ratio {ratios([r.ratios[lib, level] for r in by.values()])}"
        elif name[0] == "k" or not name[2:].isdigit():
            what += f", {name_of(rows_of(name)[0], row)}"
        factor = {m: r.against[BEST][0] for m, r in by.items()}
        cells = [f"**{times(factor[m])}** ({number(by[m].speed)} against {number(by[m].speed / factor[m])})" if m in by else "-" for m in machines]
        lines.append((min(factor.values()), [what, theirs, *cells]))
    return sum(map(len, lost.values())), [line for _, line in sorted(lines, key=lambda x: x[0])]


def lost_files(data, rows, machines, us):
    """The losses with single files, in tests whose rows are about all files together: a line for each file"""
    lines = []
    for name in (n for n in BY_FILE if n in data):
        cells = defaultdict(lambda: defaultdict(dict))  # {file: {machine: {level: factor}}}
        for level in rows[name] if has_levels(name) else [0]:
            for file, by in compare(data[name], us, lambda c: c[0], level).items():
                for m, r in by.items():
                    if outcome(r.factor()) == "loss":
                        cells[file][m][level] = r.factor()
        for file, by in cells.items():
            line = [f"{title_of(name)}, {name_of('File', file)}"]
            for m in machines:
                numbers = " to ".join(dict.fromkeys(times(f(by[m].values())) for f in (min, max))) if m in by else ""
                line.append(f"**{numbers}**" + f" ({some_levels(name, [*by[m]])})" * has_levels(name) if numbers else "-")
            lines.append((min(f for them in by.values() for f in them.values()), line))
    return [line for _, line in sorted(lines, key=lambda x: x[0])]


def test_by_test(data, rows):
    """All tests, with all machines in one line"""
    lines = []
    for name in data:
        factors = factors_of([name], rows)
        lines.append((mean(factors[-1]), [link_to(name), *(spread(f) if f else "-" for f in factors)]))
    return [line for _, line in sorted(lines, key=lambda x: x[0])]


def lost_words(count, rows, back, us):
    """What to say about the losses, and about those that aren't in the list because we have nothing as small"""
    text = f"In {count} comparison{'s' * (count > 1)}, {us} is slower than the best other library. The worst ones come first, with the MB/s of both."
    if any(isinstance(r, Back) for tests in back.values() for by in tests.values() for r in by.values()):
        text += f" Where the ratio of the other one is lower, its output is larger, but no level of {us} is as fast. What is in both lines about compression in the first table is here only once."
    if not count:
        text = f"{us} isn't slower than the best other library anywhere."
    without, more = [], 0
    for name, tests in [*back.items(), *((n, t) for n, t in rows.items() if n in SMALLEST)]:
        those = defaultdict(list)
        for (lib, level), by in tests.items():
            if n := sum(r.against.get(BEST, (1,))[0] == 0 for r in by.values()):
                those[lib].append(level)
                more += n
        if those:
            names = [f"{called(lib)} {listed([f'-{level}' for level in sorted(them)])}" for lib, them in those.items()]
            without.append(f"- {title_of(name)}: {listed(names)}")
    if without:
        text += f"\n\nIn {more}{' more' if count else ''}, a level of another library makes output that is smaller than anything {us} makes, which is a loss, too, whatever its speed is:\n\n" + "\n".join(without)
    return text


def by_cpu(machines, data, us, rows):
    """All tests on each machine, beside the best of all others"""
    lines = []
    for name, by in data.items():
        cells = {}
        for m, d in by.items():
            mine = {row: r[m].factor() for row, r in rows[name].items() if m in r}
            if has_levels(name):
                others = [o[2] for o in best_others(d, us).values()]
                beats = f"beats {sum(f > WIN for f in others)} of {len(others)}"
                level = min(mine, key=mine.get)
                cells[m] = (min(others), beats) if name in SMALLEST else (mine[level], f"{verdict(mine[level])} (level {level_name(name, level)}); {beats}")
            else:
                cells[m] = mean(mine.values()), verdict(mean(mine.values()))
        lines.append((min(f for f, _ in cells.values()), [link_to(name), *(cells[m][1] if m in cells else "-" for m in machines)]))
    return [line for _, line in sorted(lines, key=lambda x: x[0])]


def smallest(data, us):
    """Lines about who makes the smallest output, for the second table"""
    lines = []
    for name, what in (("c-max", "files of 1 MB"), ("c-max-kinds", "20 other kinds of data"), ("c-max-1024", "pieces of 1 KB")):
        if name not in data:
            continue
        d = next(iter(data[name].values()))
        n, best = len(all_cases(d)), {}  # {library: (ratio, level)}
        for (lib, level), cells in d.items():
            if len(cells) == n:
                _, bytes, size = run.total(cells)
                best[lib] = max(best.get(lib, (0, 0)), (bytes / size, level))
        mine = best.pop(us, (0, "none"))
        order = sorted(best, key=best.get, reverse=True)
        top = best[order[0]][0]
        word = "win" if mine[0] > top * SAME else "**loss**" if mine[0] * SAME < top else "tie"
        show = lambda lib: f"{best[lib][0]:.3f} (-{best[lib][1]})" if lib in best else "-"
        others = ", ".join(f"{called(lib)} {show(lib)}" for lib in [lib for lib in order if lib not in MAIN][:2])
        lines.append([f"Best compression ratio, {what}", f"{mine[0]:.3f} (-{mine[1]})", *map(show, MAIN), others, word])
    return lines


def complete_libraries(cpu, system, rows, us):
    """The part about complete shared libraries: {settings: {library: sizes}} for one kind of CPU"""
    package = next((s for s in rows if s.startswith("package ")), None)
    packages = {lib.split()[0]: (lib.split()[1:], sizes[0], sizes[4]) for lib, sizes in rows.get(package, {}).items()}
    own, files = ({lib: sizes[i] for lib, sizes in rows["own"].items() if sizes[i]} for i in (0, 4))
    if us not in own:
        return ""
    lines = []
    for lib in sorted(own, key=own.get):
        line = [number(rows[s].get(lib, [0])[0] or 0) if rows[s].get(lib, [0])[0] else "-" for s in COMPLETE if s in rows]
        line = [called(lib), line[0], number(files[lib]) if lib in files else "-", *line[1:]]
        if package:
            version, code, file = packages.get(lib, ([], 0, 0))
            line.append(f"{code:,}" + f"; file {file or 0:,}" * bool(file) + f" (version {version[0] if version else ''})" * bool(version) if code else "-")
        lines.append([f"**{x}**" for x in line] if lib == us else line)
    text = f"Bytes of code and read-only data in the complete shared library, {cpu} ({system}). The whole file has more, such as tables for "
    text += "the loader and for unwinding the stack. It is that of the first column, without the symbols that nobody needs (`strip`):\n\n"
    titles = [title for s, title in COMPLETE.items() if s in rows]
    text += table(["Library", titles[0], "its whole file", *titles[1:], *([f"in {package[8:]}"] if package else [])], lines) + "\n"
    if not (goal := GOALS.get(cpu)):
        return text
    text += f"The goal for {us} on {cpu} is at most {goal:,} bytes on Linux with everything in it ([why](docs/design.md)). "
    text += f"It has {own[us]:,}{f' on {system}' * (system != 'Linux')} at the moment, so it is {'above' if own[us] > goal else 'within'} that goal."
    small = []
    for lib in "libdeflate", "zlib":
        less = {title: size for s, title in COMPLETE.items() if (size := (rows.get(s, {}).get(lib) or [None])[0]) and size < goal}
        if less:
            ends = " to ".join(f"{size:,}" for size in dict.fromkeys((min(less.values()), max(less.values()))))
            small.append(f"{called(lib)} with {listed([*less])} ({ends} bytes)")
    small += [OLDER[cpu]] if cpu in OLDER else []
    return text + (f" These have even less than the goal: {listed(small)}." if small else "") + "\n\n"


def who_needs_less(title, amounts, us, done="win"):
    """A line of the second table, about something of which less is better: {library: KB}. done: what it says if nobody needs less"""
    show = lambda lib: f"{amounts[lib]:,.{1 if amounts[lib] < 1000 else 0}f}"
    order = sorted(amounts, key=amounts.get)
    less = [called(lib) for lib in order if amounts[lib] < amounts.get(us, 0)]
    others = ", ".join(f"{called(lib)} {show(lib)}" for lib in [lib for lib in order if lib not in [us, *MAIN]][:2])
    return [title, *(show(lib) if lib in amounts else "-" for lib in [us, *MAIN]), others, f"**loss** to {listed(less)}" if less else done]


def binary_sizes(folder, us, complete):
    """The section about binary sizes, and lines for the second table. A library that isn't complete can't win there."""
    text, short, names, cpus = "", [], {file: lib for lib, file in run.FILES.items()}, set()
    for path in sorted(glob.glob(f"{folder}/*/sizes.1.tsv"), reverse=True):
        with open(f"{os.path.dirname(path)}/machine.txt") as f:
            about = f.read()
            cpu, system = "x86-64" if "x86_64" in about else "64-bit ARM", "Linux" if "Architecture:" in about else "macOS"
        if cpu in cpus:  # it is the same on all of these
            continue
        cpus.add(cpu)
        rows = defaultdict(dict)
        with open(path, newline="") as f:
            for settings, file, *sizes in csv.reader(f, delimiter="\t"):
                rows[settings][names.get(file, file)] = [int(x) if x.isdigit() else None for x in (*sizes, "-")[:5]]
        text += complete_libraries(cpu, system, rows, us)
        for settings, title in SETTINGS.items():
            if not (libs := rows[settings]):
                continue
            columns = {"a program that decompresses": 2, "compresses": 1, "does both": 3}
            libs = {lib: sizes for lib, sizes in libs.items() if any(sizes[1:])}
            order = sorted(libs, key=lambda lib: (libs[lib][2] or 1e9, libs[lib][1] or 0, lib))
            lines = [[called(lib), *(f"{x / 1000:.1f}" if x else "-" for x in (libs[lib][i] for i in columns.values()))] for lib in order]
            t = table(["Library", *columns], [[f"**{x}**" for x in line] if line[0] == us else line for line in lines])
            head = f"What it adds to {title}, in KB, {cpu} ({system})"
            text += f"{head}:\n\n{t}\n" if settings in ("own", "rust") else fold(head, t)
        text += "\n"
        package = next((sizes for settings, sizes in rows.items() if settings.startswith("package ")), {})
        released = {lib.split()[0]: sizes for lib, sizes in package.items()}
        libs = {lib: [min(filter(None, both), default=None) for both in zip(v, released.get(lib, v))] for lib, v in rows["own"].items()}
        for column, what in ((0, "KB of code and read-only data in all"), (4, "KB of the whole file"), (2, "KB added to a C program that decompresses"), (3, "KB added to one that also compresses")):
            size = {lib: v[column] / 1000 for lib, v in libs.items() if v[column]}
            done = NOTHING if us not in size or not complete and column != 2 else "win" if len(size) > 1 else UNKNOWN
            short.append(who_needs_less(f"{what}, {cpu} ({system})", size, us, done))
    return text, short


def by_level(needs):
    """What the levels of a compressor need, from [(level, bytes)]. Levels that need about the same share a number."""
    ranges = []  # [first level, last level, most bytes]
    for level, size in sorted(needs):
        if ranges and abs(size / ranges[-1][2] - 1) < 0.05:
            ranges[-1][1:] = level, max(size, ranges[-1][2])
        else:
            ranges.append([level, level, size])
    levels = lambda a, b: f" (-{a}{f' to -{b}' * (b > a)})"
    return ", ".join(f"{number(size / 1000)}{levels(a, b) * (len(ranges) > 1)}" for a, b, size in ranges) or "-"


def memory(folder, us):
    """The section about memory, and lines for the second table"""
    lines, names = [], defaultdict(lambda: defaultdict(list))
    for path in sorted(glob.glob(f"{folder}/*/memory.1.tsv"), reverse=True)[:1]:  # it is about the same everywhere
        with open(path, newline="") as f:
            for lib, mode, level, heap, stack in csv.reader(f, delimiter="\t"):
                names[lib][mode].append((int(level), int(heap) + int(stack)))
    for lib, needs in names.items():
        lines.append((needs["d"] or [(0, float("inf"))], [f"**{lib}**" if lib == us else called(lib), *(by_level(needs[mode]) for mode in ("d", "ds", "c", "cs"))]))
    if us not in names:
        return "", []
    short = []
    for mode, what in ("d", "decompress 1 MB at once"), ("c", "compress it with level 6, or the next one below it"):
        needs = {lib: max(n for n in needs[mode] if n[0] <= 6)[1] / 1000 for lib, needs in names.items() if needs[mode]}
        short.append(who_needs_less(f"KB of memory to {what}", needs, us))
    return table(["Library", "to decompress", "in pieces", "to compress", "in pieces"], [line for _, line in sorted(lines)]), short


def unsafe_code(sources, us, compresses):
    """The section about unsafe code, and a line for the second table"""
    crates = {us: unsafe.crate(run.ROOT), f"{us}'s C interface": unsafe.crate(f"{run.ROOT}/capi")}
    what = {us: "decoder, encoder, checksums" if compresses else "decoder, checksums"}
    for name, (folder, about) in CRATES.items():
        if os.path.isdir(f"{sources}/{folder}"):
            crates[name], what[name] = unsafe.crate(f"{sources}/{folder}"), about
    total = {name: unsafe.total(modules) for name, modules in crates.items()}
    part = {name: f"{number(n['lines'])} of {number(n['code'])}" for name, n in total.items()}
    head = ["Crate", "blocks", "functions", "traits", "lines in them, of all lines of code", "", "what it is"]
    lines = [[name, n["blocks"], n["functions"], n["traits"], part[name], f"{n['lines'] / n['code'] * 100:.1f}%", what.get(name, "")] for name, n in total.items()]
    text = table(head, lines) + "\n"
    modules = [[m, n["blocks"], n["functions"], n["traits"], n["lines"]] for m, n in crates[us].items() if n["lines"]]
    text += f"Where it is in {us}:\n\n" + table(["Module", "blocks", "functions", "traits", "lines"], modules)
    others = {name: n["lines"] for name, n in total.items() if "decoder" in what.get(name, "") and name != us}
    less = [name for name, n in others.items() if n < total[us]["lines"]]
    word = f"**loss** to {listed(less)}" if less else "win" if others else ""
    return text, [["Lines of unsafe code", part[us], *["in C"] * len(MAIN), ", ".join(f"{name} {part[name]}" for name in others), word]]


# ---- How it was measured


def machine_info(folder):
    """The CPU, its compilers and {library: version}, from what machine.sh and `bench -i` have said"""
    with open(f"{folder}/machine.txt") as f:
        lines = f.read().splitlines()
    cpu = next((line.split(": ", 1)[1] for line in lines if line.startswith("Model name:")), lines[0])
    cpu = re.sub(r"\((?:R|TM)\)|\d+th Gen |\d+-Core Processor| w/ .*", "", cpu).strip()
    compilers = [f"{m[1]} {m[2]}" for line in lines if (m := re.search(r"((?:Apple )?clang|gcc|rustc)\b.*?(\d+\.\d+\.\d+)", line))]
    with open(f"{folder}/libraries.tsv", newline="") as f:
        versions = {r[0]: r[1] for r in [*csv.reader(f, delimiter="\t")][::-1]}  # the first one counts
    return cpu, sorted(set(compilers), key=str.lower), versions


def look_through(folder, machines, tests="[cdk]*"):
    """{library: [what it did wrong]}, and the fewest and the most rounds that a number is from"""
    failed, rounds = defaultdict(list), []
    for m in machines:
        for path in sorted(glob.glob(f"{folder}/{m}/{tests}.[0-9]*.tsv")):
            with open(path, newline="") as f:
                for r in csv.reader(f, delimiter="\t"):
                    if "FAILED" in r:
                        level = f"level {r[4]}" if r[1][0] == "c" else f"a stream of {r[5]} -{r[4]}"
                        failed[r[3]].append(f"{MACHINES[m]}, mode {r[1]}, {r[2]}, {level}, {r[6]}, size {r[7]}")
                    elif len(r) > 13 and r[13].isdigit():
                        rounds.append(int(r[13]))
    return failed, min(rounds, default=0), max(rounds, default=0)


def method(us, about, data, failed, low, high, notes):
    whole = {crate: lib for lib, crates in TWO_CRATES.items() for crate in crates}
    took_part = sorted({whole.get(lib, lib) for by in data.values() for d in by.values() for lib, _ in d if lib != us}, key=str.lower)
    versions = [[called(lib), *(a[2].get(lib, "-") for a in about.values())] for lib in [us, *took_part]]
    alike = [f"the {MACHINES[like]}'s for the {MACHINES[m]}" for m, like in run.LIKE.items() if m in about]
    endless = " ECT's -10060 stands for its strongest settings: -20100 takes four times as long, and makes the files of 1 MB 0.007% smaller." * ("ect" in took_part)
    alike = f" Where a CPU has no such run of its own, the one of a similar CPU counts: {listed(alike)}." if alike else ""
    text = f"""{table(["", "CPU", "compilers"], [[MACHINES[m], a[0], ", ".join(a[1])] for m, a in about.items()])}
- Every library is a shared object with the same small interface. `bench/bench.c` calls them in turns, in another order in each round, and the best time counts. Slow libraries get fewer rounds, so that all have about the same time: {low}{f" to {high}" * (high > low)}. Everything runs in one thread, on Linux always on the same core, whose second thread stays idle if the kernel has core scheduling. No other test or build runs at the same time{", except where it says so below" * bool(notes)}.
- The others are compiled for exactly the CPU that they run on (`-march=native`, on Macs `-mcpu=native`), by gcc or clang, whichever makes them faster. Macs only have clang. {us} is the C library that everybody gets from `cargo build --release -p {us}-capi`, for any CPU. Only for the tests of x86 CPUs without AVX2, the others are compiled for all CPUs, too.
- Every output is checked before anything is timed, by a strict decoder in the benchmark. What the compressors make has to be right for libdeflate, zlib and ISA-L, too, except at level 0.
- Every library is in the tests that "Beside every other library" is made from: one for decompression, and two together for compression. For each other test and machine, `bench/run.py` picks the best ones from an earlier run with all of them (`bench/run_baseline.sh`). To save time, libraries with many levels only took part there with some of them, such as 1, 3, 6 and 9 for zlib.{endless}{alike}
"""
    if failed:
        wrong = ", ".join(f"{called(lib)} ({len(cases)} time{'s' * (len(cases) > 1)})" for lib, cases in failed.items())
        text += f"- Some couldn't do everything, and have no number there: {wrong}." + " QPL only follows matches up to 4 KB back." * ("qpl-sw" in failed) + "\n"
    text += "".join(f"- {MACHINES[m]}: {note}\n" for m, note in notes.items())
    return text + "\n" + fold("Versions of the libraries", f"The exact commits are in `bench/setup.sh`.\n\n{table(['Library', *(MACHINES[m] for m in about)], versions)}")


# ---- The page


def collect(us, folder, machines):
    """What has been measured: {test: {machine: what run.read gives}}, {test: its rows}, {machine, or "" for all: the titles of tests
    that are missing there}, and the titles of what the library can't do yet"""
    able = lambda name, on=machines: any(run.library_can(name, f"{folder}/{m}", us) for m in on)
    data, rows, tests, missing = {}, {}, run.tests(), {m: [] for m in ("", *machines)}
    for name in [n for names in AREAS.values() for n in names]:
        d = {m: d for m in machines if (d := load(f"{folder}/{m}", name)) and any(k[0] == us for k in d)}
        if d:
            data[name], rows[name] = d, comparisons(name, d, us)
        elif able(name):
            missing[""].append(title_of(name))
        for m in machines if d else ():
            there, parts = len(glob.glob(f"{folder}/{m}/{name}.[0-9]*.tsv")), tests[name.partition("-")[0] if name[0] == "k" else name].parts
            if m not in d and able(name, [m]) and run.machine_can(name, f"{folder}/{m}"):
                missing[m].append(title_of(name))
            elif 0 < there < parts:  # each has some of the files
                missing[m].append(f"{title_of(name)} (only {there} of {parts} parts, so some files are missing)")
    absent = [title for title, names in AREAS.items() if not any(map(able, names))]
    return data, rows, missing, absent


def wins_and_losses(us, machines, rows, back, absent, rest):
    """The first section, and its picture"""
    summary = areas(machines, rows, back)
    every = factors_of(rows, rows)[-1] + factors_of(back, back)[-1]
    text = picture = ""
    if every:
        text += f"Beside the best other library in {len(every)} comparison{'s' * (len(every) > 1)}: {score(every)}. What is lost most often comes first.\n\n"
    if summary or absent:
        head = ["Beside the best other", "slower", "none as small", "tie", "faster", "no other as small", "times as fast: lowest", "mean", "highest"]
        lines = [[title, f"**{NOTHING}**", *["-"] * 7] for title in absent]
        text += table(head, lines + [[title, *in_numbers(factors[-1])] for title, (_, factors) in summary.items()]) + "\n"
    if every:
        text += f"""Slower is a loss, and so is "none as small": there, another library makes smaller output than any level of {us}. Faster is a win, by more than 3%, and so is it if no other library in the test has a level whose output is as small.{rest and f" {rest}"}

"""
        text += TWO_WAYS.format(us=us) * bool(back)
        picture = overview(us, {title: factors[-1] for title, (_, factors) in summary.items()})
        text += f"![Wins, ties and losses](docs/overview.svg)\n\nEvery dot is one of these comparisons, on any of the CPUs.\n\n"
        counts = [[title, *(score(f) or "-" for f in by)] for title, (by, _) in summary.items()]
        text += fold("Wins, ties and losses on each CPU", table(["Beside the best other", *(MACHINES[m] for m in machines)], counts))
        words = f"How many times as fast {us} is, from the worst to the best comparison on all CPUs together, with the geometric mean:\n\n"
        alone = [[title, *(spread(f) if f else "-" for f in factors[:-1])] for title, (_, factors) in summary.items()]
        text += fold(f"Beside {listed([*MAIN.values()])} alone", words + table([f"{us} beside", *MAIN.values()], alone)) + "\n"
    return text, picture


def by_test(us, machines, data, rows):
    """Every test in a line: on all CPUs together, and on each of them"""
    words = "Each CPU for itself, beside the best of all others: the geometric mean of a test's results."
    if any(name[0] == "c" for name in data):
        words += f" For compression, it is the level that does worst, and how many of the best levels of all other libraries are slower than a level of {us} that makes the same or a smaller size."
    text = f"Each line sums up a test on all CPUs together.\n\n{table(['Test', *MAIN.values(), BEST], test_by_test(data, rows))}\n"
    return text + f"{words}\n\n{table(['Test', *(MACHINES[m] for m in machines)], by_cpu(machines, data, us, rows))}\n"


def document(us, folder, sources):
    """The page, and its pictures: {path: SVG}"""
    machines = sorted((os.path.basename(os.path.dirname(p)) for p in glob.glob(f"{folder}/*/machine.txt")), key=lambda m: (*MACHINES, m).index(m))
    if not machines:
        sys.exit(f"There are no results in {folder}")
    about = {m: machine_info(f"{folder}/{m}") for m in machines}
    for m in machines:
        MACHINES.setdefault(m, about[m][0])
    data, rows, missing, absent = collect(us, folder, machines)
    levels, _ = run.levels_and_modes(f"{folder}/{machines[0]}", us)
    top = max(levels, default=0)
    if 0 < top < 9:
        absent.append(f"Levels above {top}, for the smallest output")

    sections, pictures = {"Decompression": "", "Compression": "", "Checksums": ""}, {}
    for title, draw, words in PICTURES:
        path = f"docs/{title.lower()}.svg"
        if picture := draw(data, us):
            pictures[path] = picture
            sections[title] = f"![{title}]({path})\n\n{words}\n\n"
    small = small_sizes(data, us, rows)
    for name, d in data.items():
        section = {"d": "Decompression", "c": "Compression", "k": "Checksums"}[name[0]]
        if name[2:].isdigit() and name[0] == "d":
            sections[section] += small
            small = ""
        else:
            sections[section] += section_of(name, d, us, rows[name])
    sections["Binary size"], sizes = binary_sizes(folder, us, top >= 9)
    sections["Memory"], needs = memory(folder, us)
    sections["Unsafe code"], code = unsafe_code(sources, us, top > 0)
    missing[""] += [title for title in ("Binary size", "Memory") if not sections[title]]

    failed, low, high = look_through(folder, machines)
    wrong = failed.pop(us, [])
    back = {name: other_way(d, us) for name, d in data.items() if has_levels(name) and name not in SMALLEST}
    files = lost_files(data, rows, machines, us)
    text = f"""# Results

How {us} does beside the best other libraries that compress and decompress DEFLATE, zlib and gzip data: speed, size of the output, size of the code, memory and unsafe code. `bench/results.py` makes this page from raw numbers, here those of version {os.path.basename(folder)}, on {datetime.date.today():%d %B %Y}. At the end, it says [what the words mean](#what-the-words-mean) and [how all this was measured](#how-this-was-measured).

"""
    if wrong:
        text += f"**{us} was wrong here:**\n\n" + "".join(f"- {f}\n" for f in wrong) + "\n"
    rest = not_everywhere(data, us) or ""
    first, picture = wins_and_losses(us, machines, rows, back, absent, rest)
    if picture:
        pictures["docs/overview.svg"] = picture
    text += f"## Where {us} wins, ties and loses\n\n{first}"
    if files:
        text += f"With {len(files)} single file{'s' * (len(files) > 1)}, {us} is slower than the best other library even where it wins with all files of a test together: they are at the end of [all losses](#all-losses).\n\n"
    for m, names in missing.items():
        where = f" on the {MACHINES[m]}" if m else ""
        text += f"**Not measured{where}:** {'; '.join(names)}.\n\n" * bool(names)
    if short := at_a_glance(data, us, rows, machines):
        text += f"## In short\n\n{short}"
    if all_of_them := beside_everybody(folder, machines, us):
        text += f"""## Beside every other library

How many times as fast {us} is with the files of 1 MB: at decompressing them, and at compressing them to the same size or a smaller one as three levels of each library do. A range is from the CPU where this is least to the one where it is most.

{all_of_them}
"""
    text += f"## Other things than speed\n\n{table(['', us, *MAIN.values(), 'the best others', ''], smallest(data, us) + sizes + needs + code)}\n"
    count, lost = losses(rows, back, machines)
    text += f"## All losses\n\n{lost_words(count, rows, back, us)}\n\n"
    if lost:
        head = [f"What {us} does", BEST, *(MACHINES[m] for m in machines)]
        text += table(head, lost[:SHOWN]) + "\n" + fold(f"The other {len(lost) - SHOWN}", table(head, lost[SHOWN:])) * (len(lost) > SHOWN) + "\n"
    if files:
        text += f"In these tests, a comparison is about all files together. With some files alone, {us} is slower than the best other library (at the levels in brackets), even where it wins with all of them:\n\n"
        text += table(["What", *(MACHINES[m] for m in machines)], files) + "\n"
    text += f"## Test by test\n\n{by_test(us, machines, data, rows)}"
    can = {"Decompression": "d-whole", "Compression": "c-whole", "Checksums": "k"}
    for title, body in sections.items():
        why = UNKNOWN if title not in can or any(run.library_can(can[title], f"{folder}/{m}", us) for m in machines) else NOTHING
        text += f"## {title}\n\n{INTRO[title]}{f' {rest}' * (title == 'Compression' and rest != '')}\n\n{body or f'{why.capitalize()}.' + chr(10)}\n"
    notes = {}
    for m in machines:
        if os.path.exists(path := f"{folder}/{m}/notes.txt"):
            with open(path) as f:
                notes[m] = f.read().strip()
    text += f"## What the words mean\n\n{WORDS.format(us=us, WIN=WIN, LOSS=f'{1 / WIN:.2f}')}\n"
    return text + "## How this was measured\n\n" + method(us, about, data, failed, low, high, notes), pictures


def main():
    try:
        options, args = getopt.gnu_getopt(sys.argv[1:], "n:o:s:")
    except getopt.GetoptError as e:
        sys.exit(f"{e}\n\n{__doc__}")
    options = dict(options)
    folder = args[0].rstrip("/") if args else os.path.expanduser(f"{run.DATA}/results/{run.commit()}")
    text, pictures = document(options.get("-n", "zmash"), folder, options.get("-s", os.path.expanduser(f"{run.DATA}/libraries/src")))
    page = os.path.abspath(options.get("-o", f"{run.ROOT}/RESULTS.md"))
    for path, content in {page: text, **pictures}.items():
        path = os.path.join(os.path.dirname(page), path)
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w") as f:
            f.write(content)


if __name__ == "__main__":
    main()
