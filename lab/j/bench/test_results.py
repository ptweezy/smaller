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
nothing = float("inf")  # what a library is up against whose output is always larger
assert results.together([0.5]) == results.spread([0.5]) == results.together([0.5, 0.5]) == "**0.50 loss**"
assert results.together([0.6, 0.5]) == "**0.50 to 0.60 loss**"
assert results.together([2.0, 0.5]) == "**1 loss**, 1 win: 0.50 to 2.00, mean 1.00"
assert results.spread([0.6, 0.5]) == "**2 losses**: 0.50 to 0.60, mean 0.55"
assert results.spread([0.501, 0.502]) == "**2 losses**: 0.50"
assert results.together([nothing, nothing]) == results.spread([nothing]) == "win: none as small"
assert results.together([nothing, 1.5]) == "2 wins: 1.50, or none as small"

with tempfile.TemporaryDirectory() as folder:
    # What nobody has timed yet is something else than what isn't there yet, such as checksums in page()
    expect(
        page(folder, {"d-256": unpacking}),
        "\nNot there yet: Decompression in pieces; Compression in pieces; CRC-32 and Adler-32.\n",
        "; Compression, level 0; Decompression, old x86 CPUs; Compression, old x86 CPUs; Binary size; Memory.\n",
        f"## Compression\n\n{results.INTRO['Compression']}\n\nNot measured.\n",
        f"## Checksums\n\n{results.INTRO['Checksums']}\n\nNot there yet.\n",
    )
    os.remove(f"{folder}/x/d-256.1.tsv")

    expect(
        page(folder, {"d-1024": unpacking, "c-1024": packing}),
        "beside the best of all others: **2 losses**: 0.50 to 0.75, mean 0.61.",
        "| 1 KB | Test CPU | 100 | 2.00 win | **0.50 loss** | 0.98 tie | **0.50 loss** (isa-l) |",
        "| 1 | 2.500 | 1.50 win (-2) | win: none as small | **0.75 loss** (-1) | **0.75 loss** (zlib -1) |",
        "| 1 | 2.500 | 300 | 1.50 win (-2) | win: none as small | **0.75 loss** (-1) | **0.75 loss** (zlib -1) |",
        "| libdeflate -2 | 2.600 | 200 | **loss: none as small** |",
        "| Decompression, 1 KB | 2.00 win | **0.50 loss** | 0.98 tie | **0.50 loss** |\n| Compression, 1 KB | 1.50 win | win: none as small |",
        "| Decompression, 1 KB | **0.50 loss** |\n| Compression, 1 KB | **0.75 loss** (level 1); beats 0 of 4 |",
        "Not measured: Decompression, files of 1 MB;",
    )
    others = {k: v for k, v in run.read(f"{folder}/x/c-1024.1.tsv").items() if k[0] != "zmash"}
    assert run.best_compressors(others) == [("isa-l", 1), ("libdeflate", 1), ("zlib", 1), ("libdeflate", 2)]

    # Twice as fast is twice as high, faster is to the right, and every library has a line. The names of all others are there.
    data = {name: {"x": results.load(f"{folder}/x", "d-1024" if name == "d-whole" else name)} for name in ("d-1024", "d-whole", "c-1024")}
    lines = [line.get("points").split() for line in ElementTree.fromstring(results.decompression(data, "zmash")).findall(".//{*}polyline")]
    best, zlib, isal, _, ours = [chart.HEIGHT - chart.BOTTOM - float(line[1].split(",")[1]) for line in lines]
    assert len(lines[0]) == 2 and best == isal and abs(isal / zlib - 200 / 102) < 0.01 and abs(ours / zlib - 100 / 102) < 0.01
    picture = ElementTree.fromstring(results.compression({"c-whole": data["c-1024"]}, "zmash"))
    lines = [[float(p.split(",")[0]) for p in line.get("points").split()] for line in picture.findall(".//{*}polyline")]
    assert [len(line) for line in lines] == [1, 1, 1, 2, 1] and lines[4][0] < lines[3][0] < lines[2][0]
    assert {"-1", "miniz", "Test CPU"} <= {t.text for t in picture.findall(".//{*}text")}

    # A wrong result has no speed, and everybody gets to know about it
    unpacking[0] = line("zmash", 0, time="FAILED")
    unpacking[1] = line("libdeflate", 0, time="FAILED")
    expect(
        page(folder, {"d-1024": unpacking}),
        "beside the best of all others: **0.75 loss**.",
        "**zmash was wrong here:**\n\n- Test CPU, mode d, raw, a stream of zlib -6, a, size 1024\n",
        "have no number there: libdeflate (1 time).",
    )

    # Nobody wins alone, and a library without a compressor can't win where one is needed
    sizes = [["own", "zmash", 20000, "-", 9000, "-"]]
    expect(page(folder, {"sizes": sizes}), "KB added to a C program that decompresses, x86-64 | 9.0 | - | - | - |  | not measured |")
    sizes += [["own", "zlib", 60000, 30000, 15000, 40000], ["own", "miniz", 30000, 16000, 8000, 24000]]
    expect(
        page(folder, {"sizes": sizes}, "0"),
        "KB of code and data in all, x86-64 | 20.0 | - | - | 60.0 | miniz 30.0 | not there yet |",
        "KB added to a C program that decompresses, x86-64 | 9.0 | - | - | 15.0 | miniz 8.0 | **loss** to miniz |",
    )

    # Who is the best with only one of the files has to be there, too
    both = [line("isa-l", 200), line("isa-l", 200, file="b"), line("zlib", 100), line("zlib", 210, file="b"), line("miniz", 50), line("miniz", 205, file="b")]
    write(f"{folder}/both.tsv", both)
    assert run.best_decoders(run.read(f"{folder}/both.tsv"), 1) == [("isa-l", 0), ("zlib", 0)]
print("The page about the results says what it has to say.")
