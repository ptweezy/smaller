#!/usr/bin/env python3
"""test_results.py - checks with made-up numbers that results.py calls a loss a loss, and that run.py picks the right libraries.
test.sh runs it."""
import csv, os, sys, tempfile
from xml.etree import ElementTree

sys.dont_write_bytecode = True
import chart, results, run

BYTES = 1 << 20


def line(lib, speed, ratio=2.0, mode="d", level=6, file="a", time=None):
    """What bench says about a library that does speed MB/s"""
    time = time or BYTES / speed * 1000
    return ["x", mode, "raw", lib, level, "zlib" if mode == "d" else "-", file, 1024, 1024, BYTES, round(BYTES / ratio), time, time, 25]


def write(path, lines):
    with open(path, "w", newline="") as f:
        csv.writer(f, delimiter="\t", lineterminator="\n").writerows(lines)


def page(folder, tests, levels="1,9"):
    os.makedirs(f"{folder}/x", exist_ok=True)
    write(f"{folder}/x/machine.txt", [["Architecture: x86_64"], ["Model name: Test CPU"]])
    write(f"{folder}/x/libraries.tsv", [["zmash", "1.0", levels, "raw", "c d"], ["libdeflate", "2.0", "1,2", "raw", "c d"]])
    for name, lines in tests.items():
        write(f"{folder}/x/{name}.1.tsv", lines)
    return results.document("zmash", folder, folder)[0]


def expect(text, *parts):
    for part in parts:
        if part not in text:
            sys.exit(f"{text}\n\nThis is missing on the page above:\n{part}")


unpacking = [line("zmash", 100), line("libdeflate", 50), line("isa-l", 200), line("zlib", 102), line("miniz", 80)]
packing = [
    line("zmash", 90000, 1.0, "c", 0),  # everybody compresses better than not at all, so this isn't a win
    line("zmash", 300, 2.5, "c", 1),
    line("libdeflate", 600, 2.4, "c", 1),  # its output is larger, so this isn't the level to beat
    line("libdeflate", 200, 2.6, "c", 2),
    line("isa-l", 900, 2.2, "c", 1),  # has no level that is as small
    line("zlib", 400, 2.499, "c", 1),  # as good as the same size
    line("miniz", 100, 2.3, "c", 1),
]
smallest = [
    line("zmash", 300, 2.5, "c", 1),
    line("zmash", 100, 2.8, "c", 2),
    line("libdeflate", 50, 2.75, "c", 9),
    line("libdeflate", 16, 2.9, "c", 12),
    line("zlib", 60, 2.7, "c", 9),
    line("ect", 5, 2.95, "c", 9),
]
nothing = float("inf")  # what a library is up against whose output is always larger
assert results.together([0.5]) == results.spread([0.5]) == results.together([0.5, 0.5]) == "**0.50 loss**"
assert results.together([0.6, 0.5]) == "**0.50 to 0.60 loss**"
assert results.together([2.0, 0.5, 1.5]) == "**0.50 loss** to 2.00 win"
assert results.together([2.0, 0, 0.5]) == "**loss: none as small** or **0.50 loss** to 2.00 win"
assert results.spread([0.6, 0.5]) == "**2 losses**: 0.50 to 0.60, mean 0.55"
assert results.spread([0.501, 0.502]) == results.spread([0.5, 0.5]) == "**2 losses**: 0.50"
assert results.together([nothing, nothing]) == results.spread([nothing]) == "win: none as small"
assert results.together([nothing, 1.5]) == "1.50 win or win: none as small"
assert results.together([0, 0]) == results.spread([0]) == "**loss: none as small**"  # the other way round
assert results.spread([0, 0.5, 1.0, 3.0]) == "**2 losses**, 1 tie, 1 win: 0.50 to 3.00, mean 1.14, and 1 with nothing as small"

assert [results.some_levels("c-whole", them) for them in ([2], [1, 3, 4], [1, 4, 5, 6])] == ["-2", "-1, -3 and -4", "-1 and -4 to -6"]

with tempfile.TemporaryDirectory() as folder:
    # What nobody has timed yet is something else than what isn't there yet, such as checksums in page()
    expect(
        page(folder, {"d-256": unpacking}),
        "| Decompression in pieces | **not there yet** | - | - | - | - | - | - | - |\n| Compression in pieces | **not there yet** |",
        "| CRC-32 and Adler-32 | **not there yet** |",
        "; Compression, level 0; Decompression, x86 CPUs without AVX2; Compression, x86 CPUs without AVX2; Binary size; Memory.\n",
        f"## Compression\n\n{results.INTRO['Compression']}\n\nNot measured.\n",
        f"## Checksums\n\n{results.INTRO['Checksums']}\n\nNot there yet.\n",
    )
    os.remove(f"{folder}/x/d-256.1.tsv")

    expect(
        page(folder, {"d-1024": unpacking, "c-1024": packing}),
        "Beside the best other library in 6 comparisons: **6 losses**.",
        "| Beside the best other | slower | none as small | tie | faster | no other as small | times as fast: lowest | mean | highest |\n",
        "| Decompression, 64 bytes to 64 KB | **1** | - | - | - | - | 0.50 | 0.50 | 0.50 |\n"
        "| Compression, 64 bytes to 64 KB | **1** | - | - | - | - | 0.75 | 0.75 | 0.75 |\n"
        "| Compression, 64 bytes to 64 KB: the others' best levels | **3** | **1** | - | - | - | 0.33 | 0.50 | 0.75 |\n",
        "| Beside the best other | Test CPU |\n| --- | ---: |\n| Decompression, 64 bytes to 64 KB | **1 loss** |\n",
        "| Size | Test CPU |\n| --- | ---: |\n| 1 KB | **100 (0.50×)** |\n",
        "\n\nIn 1 more, a level of another library makes output that is smaller than anything zmash makes,",
        "\n- Compression, 1 KB: libdeflate -2\n",
        "In 4 comparisons, zmash is slower than the best other library.",
        "| Compression, 1 KB: -1, ratio 2.500 | ISA-L -1, ratio 2.200 | **0.33** (300 against 900) |\n"
        "| Decompression, 1 KB | ISA-L | **0.50** (100 against 200) |\n"
        "| Compression, 1 KB: -1, ratio 2.500 | libdeflate -1, ratio 2.400 | **0.50** (300 against 600) |\n"
        "| Compression, 1 KB: -1, ratio 2.500 | zlib -1, ratio 2.499 | **0.75** (300 against 400) |\n",
        "| 1 KB | Test CPU | 100 | 2.00 win | **0.50 loss** | 0.98 tie | **0.50 loss** (ISA-L) |",
        "| 1 | 2.500 | 1.50 win (-2) | win: none as small | **0.75 loss** (-1) | **0.75 loss** (zlib -1) |",
        "| 1 | 2.500 | 300 | 1.50 win (-2) | win: none as small | **0.75 loss** (-1) | **0.75 loss** (zlib -1) |",
        "| libdeflate -2 | 2.600 | 200 | **loss: none as small** |",
        "| [Decompression, 1 KB](#decompression-64-bytes-to-64-kb) | 2.00 win | **0.50 loss** | 0.98 tie | **0.50 loss** |\n"
        "| [Compression, 1 KB](#compression-1-kb) | 1.50 win | win: none as small |",
        "(#decompression-64-bytes-to-64-kb) | **0.50 loss** |\n| [Compression, 1 KB](#compression-1-kb) | **0.75 loss** (level 1); beats 0 of 4 |",
        "\n### Decompression, 64 bytes to 64 KB\n",
        "\n### Compression, 1 KB\n",
        "**Not measured:** Decompression, files of 1 MB;",
        "\n**Not measured on the Test CPU:** Compression, 1 KB (only 1 of 2 parts, so some files are missing).\n",
    )
    others = {k: v for k, v in run.read(f"{folder}/x/c-1024.1.tsv").items() if k[0] != "zmash"}
    assert run.best_compressors(others) == [("isa-l", 1), ("libdeflate", 1), ("zlib", 1), ("libdeflate", 2)]

    # The smallest output is a loss for as long as somebody makes a smaller one, however slow that is
    os.remove(f"{folder}/x/c-1024.1.tsv")
    os.remove(f"{folder}/x/d-1024.1.tsv")
    expect(
        page(folder, {"c-max": smallest}),
        "in 4 comparisons: **2 losses**, 2 wins.",
        "| Compression to the smallest output | - | **2** | - | 2 | - | 1.67 | 1.83 | 2.00 |\n",
        "| Compression to the smallest output | **1 loss**, 1 win: 2.00, and 1 with nothing as small | - | 1.67 win |\n",
        "| zlib -9 | 2.700 | 60; 1.67 win (-2) |\n| libdeflate -9 | 2.750 | 50; 2.00 win (-2) |\n| libdeflate -12 | 2.900 | 16; **loss: none as small** |",
        "| Best compression ratio, files of 1 MB | 2.800 (-2) | 2.900 (-12) | - | 2.700 (-9) | ECT 2.950 (-9) | **loss** |",
        "zmash isn't slower than the best other library anywhere.\n\nIn 2, a level of another library makes output",
        "\n- Compression, the smallest output: libdeflate -12 and ECT -9\n",
    )
    # Some only take part in that test, and the page has to say so. The first table looks there before it says that nobody is as small.
    whole = [*smallest[:2], line("zlib", 60, 2.7, "c", 9)]
    expect(
        page(folder, {"c-whole": whole, "c-max": [*whole, line("ect", 5, 2.8, "c", 9)]}),
        "| 1 | 2.500 | 300 (5.00×) |\n| 2 | 2.800 | 100 (20×) |\n",
        "whose output is as small. ECT only takes part in the tests to the smallest output. In all others",
        " ECT's -10060 stands for its strongest settings",
        f"{results.INTRO['Compression']} ECT only takes part in the tests",
    )
    expect(page(folder, {"c-max": whole}), "| 2 | 2.800 | 100 (no other is as small) |\n", f"{results.INTRO['Compression']}\n\n")
    os.remove(f"{folder}/x/c-max.1.tsv")
    expect(page(folder, {}), "| 2 | 2.800 | 100 (no other in this test is as small) |\n")
    os.remove(f"{folder}/x/c-whole.1.tsv")
    write(f"{folder}/x/c-max.1.tsv", smallest)
    write(f"{folder}/x/d-1024.1.tsv", unpacking)
    write(f"{folder}/x/c-1024.1.tsv", packing)

    # The table with every library: the levels are the fastest one, level 6, and the one with the smallest output
    unpacked = [line("zmash", 100), line("libdeflate", 50), line("zlib", 200), ["x", "d", "raw", "ect", "6", "zlib", "a", "0", "1", "1048576", "400000", "FAILED", "-"]]
    packed = smallest[:2] + [line("zlib", 400, 2.3, "c", 1), line("zlib", 60, 2.7, "c", 6), line("zlib", 20, 2.81, "c", 9), line("zlib-small", 60, 2.7, "c", 6)]
    assert run.ends(run.read(f"{folder}/x/c-max.1.tsv")) == {"zmash": (1, None, 2), "libdeflate": (9, None, 12), "zlib": (9, None, 9), "ect": (9, None, 9)}
    expect(
        page(folder, {"c-all": packed, "d-all": unpacked}),
        "| zlib | **0.50 loss** | **0.75 loss** (-1) | 1.67 win (-6) | **loss: none as small** (-9) |\n",
        "| ECT | can't do all files | **loss: none as small** (-9) | - | **loss: none as small** (-9) |\n",
        "| libdeflate | 2.00 win | 2.00 win (-9) | - | **loss: none as small** (-12) |\n",
    )
    for name in "c-max", "c-all", "d-all":
        os.remove(f"{folder}/x/{name}.1.tsv")

    # Twice as fast is twice as high, faster is to the right, and every library has a line. The names of all others are there.
    data = {name: {"x": results.load(f"{folder}/x", "d-1024" if name == "d-whole" else name)} for name in ("d-1024", "d-whole", "c-1024")}
    lines = [line.get("points").split() for line in ElementTree.fromstring(results.decompression(data, "zmash")).findall(".//{*}polyline")]
    best, zlib, isal, _, ours = [chart.HEIGHT - chart.BOTTOM - float(line[1].split(",")[1]) for line in lines]
    assert len(lines[0]) == 2 and best == isal and abs(isal / zlib - 200 / 102) < 0.01 and abs(ours / zlib - 100 / 102) < 0.01
    picture = ElementTree.fromstring(results.compression({"c-whole": data["c-1024"]}, "zmash"))
    lines = [[float(p.split(",")[0]) for p in line.get("points").split()] for line in picture.findall(".//{*}polyline")]
    assert [len(line) for line in lines] == [1, 1, 1, 2, 1] and lines[4][0] < lines[3][0] < lines[2][0]
    assert {"-1", "miniz", "Test CPU"} <= {t.text for t in picture.findall(".//{*}text")}
    picture = ElementTree.fromstring(results.overview("zmash", {"An area": [0, 0.5, 1, 2, 2, nothing], "Another one: all ties": [1]}))
    dots = [(float(c.get("cx")), float(c.get("cy")), c.get("fill")) for c in picture.findall(".//{*}circle[@class='dot']")]
    assert len(set(dots)) == 7 and dots[:6] == sorted(dots[:6]) and len({x for x, _, _ in dots}) == 5  # two are at 2, and two at 1
    assert dots[0][2] == dots[1][2] != dots[2][2] == dots[6][2] != dots[3][2] == dots[4][2] == dots[5][2]

    # What somebody has written about a machine is there, too
    write(f"{folder}/x/notes.txt", [["It wasn't idle."]])
    expect(page(folder, {}), " runs at the same time, except where it says so below.\n", "\n- Test CPU: It wasn't idle.\n")
    os.remove(f"{folder}/x/notes.txt")

    # A wrong result has no speed, and everybody gets to know about it
    unpacking[0] = line("zmash", 0, time="FAILED")
    unpacking[1] = line("libdeflate", 0, time="FAILED")
    expect(
        page(folder, {"d-1024": unpacking}),
        "in 5 comparisons: **5 losses**.",
        "**zmash was wrong here:**\n\n- Test CPU, mode d, raw, a stream of zlib -6, a, size 1024\n",
        "have no number there: libdeflate (1 time).",
    )

    # A tie with all files together, but one of them is lost at two of three levels, and that has to be there, too
    files = [line("zmash", speed, 2 + level / 9, "c", level, file) for level in (1, 2, 3) for file, speed in (("a", 300), ("b", 295 if level == 2 else 100))]
    files += [line("zlib", speed, 2.5, "c", 9, file) for file, speed in (("a", 100), ("b", 300))]
    text = page(folder, {"c-whole": files})
    expect(text, "| Compression, files of 1 MB, `b` | **0.33** (-1 and -3) |\n", "| 1 | 2.111 | - | - | 1.00 tie (-9) |", "| Level | ratio | Test CPU |\n| --- | ---: | ---: |\n| 1 | 2.111 | 150 (1.00×) |\n")
    os.remove(f"{folder}/x/c-whole.1.tsv")

    # Nobody wins alone, and a library without a compressor can't win where one is needed
    sizes = [["own", "zmash", 20000, "-", 9000, "-"]]
    expect(page(folder, {"sizes": sizes}), "KB added to a C program that decompresses, x86-64 (Linux) | 9.0 | - | - | - |  | not measured |", "It has 20,000 at the moment, so it is within that goal.")
    sizes += [["own", "zlib", 60000, 30000, 15000, 40000, 70000], ["own", "miniz", 30000, 16000, 8000, 24000, 36000]]
    sizes += [["Os", "zlib", 50000, 1, 1, 1], ["package Some Linux", "zlib 1.3", 55000, "-", "-", "-", 95000]]
    expect(
        page(folder, {"sizes": sizes}, "0"),
        "KB of code and read-only data in all, x86-64 (Linux) | 20.0 | - | - | 55.0 | miniz 30.0 | not there yet |",
        "| Library | its own settings | its whole file | -Os | in Some Linux |\n",
        "| zlib | 60,000 | 70,000 | 50,000 | 55,000; file 95,000 (version 1.3) |",
        "KB of the whole file, x86-64 (Linux) | - | - | - | 70.0 | miniz 36.0 | not there yet |",
        "These have even less than the goal: zlib with its own settings and -Os (50,000 to 60,000 bytes), and ",
        "KB added to a C program that decompresses, x86-64 (Linux) | 9.0 | - | - | 15.0 | miniz 8.0 | **loss** to miniz |",
    )

    needs = [["zmash", "d", 0, 90000, 10000], ["zmash", "c", 1, 40000, 0], ["zmash", "c", 6, 50000, 0], ["isa-l", "d", 0, 20000, 0], ["isa-l", "c", 3, 60000, 0]]
    expect(
        page(folder, {"memory": needs}),
        "| KB of memory to decompress 1 MB at once | 100.0 | - | 20.0 | - |  | **loss** to ISA-L |",
        "| KB of memory to compress it with level 6, or the next one below it | 50.0 | - | 60.0 | - |  | win |",
        "| **zmash** | 100 | - | 40 (-1), 50 (-6) | - |",
    )

    # Two machines of the same kind have one table
    for m in "mac1", "mac2":
        os.makedirs(f"{folder}/{m}")
        write(f"{folder}/{m}/machine.txt", [["Apple Test"]])
        write(f"{folder}/{m}/sizes.1.tsv", [["own", "zmash", 70000, 1, 9000, 1]])
    text, lines = results.binary_sizes(folder, "zmash", True)
    assert text.count("complete shared library, 64-bit ARM") == text.count("complete shared library, x86-64") == 1 and len(lines) == 8
    expect(text, "library, 64-bit ARM (macOS). The whole file", "at most 60,000 bytes on Linux with", "It has 70,000 on macOS at the moment, so it is above that goal.")

    # Who is the best with only one of the files has to be there, too
    both = [line("isa-l", 200), line("isa-l", 200, file="b"), line("zlib", 100), line("zlib", 210, file="b"), line("miniz", 50), line("miniz", 205, file="b")]
    write(f"{folder}/both.tsv", both)
    assert run.best_decoders(run.read(f"{folder}/both.tsv"), 1) == [("isa-l", 0), ("zlib", 0)]
print("The page about the results says what it has to say.")
