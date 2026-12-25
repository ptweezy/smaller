#!/usr/bin/env python3
"""test_results.py - checks with made-up numbers that results.py calls a loss a loss, and that run.py picks the right libraries.
test.sh runs it."""
import csv, os, sys, tempfile

sys.dont_write_bytecode = True
import results, run

BYTES = 1 << 20


def line(lib, speed, ratio=2.0, mode="d", level=6, file="a", time=None):
    """What bench says about a library that does speed MB/s"""
    time = time or BYTES / speed * 1000
    return ["x", mode, "raw", lib, level, "zlib" if mode == "d" else "-", file, 1024, 1024, BYTES, round(BYTES / ratio), time, time, 25]


def write(path, lines):
    with open(path, "w", newline="") as f:
        csv.writer(f, delimiter="\t", lineterminator="\n").writerows(lines)


def page(folder, tests):
    os.makedirs(f"{folder}/x", exist_ok=True)
    write(f"{folder}/x/machine.txt", [["Architecture: x86_64"], ["Model name: Test CPU"]])
    write(f"{folder}/x/libraries.tsv", [["zmash", "1.0", "1,9", "raw", "c d"], ["libdeflate", "2.0", "1,2", "raw", "c d"]])
    for name, lines in tests.items():
        write(f"{folder}/x/{name}.1.tsv", lines)
    return results.document("zmash", folder, folder)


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
with tempfile.TemporaryDirectory() as folder:
    expect(
        page(folder, {"d-1024": unpacking, "c-1024": packing}),
        "there are **2 losses**: 0.50 to 0.75, mean 0.61.",
        "| 1 KB | Test CPU | 100 | 2.00 win | **0.50 loss** | 0.98 tie | **0.50 loss** (isa-l) |",
        "| 1 | 2.500 | 300 | 1.50 win (-2) | win: none as small | **0.75 loss** (-1) | **0.75 loss** (zlib -1) |",
        "| libdeflate -2 | 2.600 | 200 | **loss: none as small** |",
        "| Decompression, 1 KB | **0.50 loss** |\n| Compression, 1 KB | **0.75 loss** (level 1); beats 0 of 4 |",
        "Not measured: Decompression, files of 1 MB;",
    )
    others = {k: v for k, v in run.read(f"{folder}/x/c-1024.1.tsv").items() if k[0] != "zmash"}
    assert run.best_compressors(others) == [("isa-l", 1), ("libdeflate", 1), ("zlib", 1), ("libdeflate", 2)]

    # A wrong result has no speed, and everybody gets to know about it
    unpacking[0] = line("zmash", 0, time="FAILED")
    unpacking[1] = line("libdeflate", 0, time="FAILED")
    expect(
        page(folder, {"d-1024": unpacking}),
        "there are **1 loss**: 0.75.",
        "**zmash was wrong here:**\n\n- Test CPU, mode d, raw, a stream of zlib -6, a, size 1024\n",
        "have no number there: libdeflate (1 time).",
    )

    # Who is the best with only one of the files has to be there, too
    both = [line("isa-l", 200), line("isa-l", 200, file="b"), line("zlib", 100), line("zlib", 210, file="b"), line("miniz", 50), line("miniz", 205, file="b")]
    write(f"{folder}/both.tsv", both)
    assert run.best_decoders(run.read(f"{folder}/both.tsv"), 1) == [("isa-l", 0), ("zlib", 0)]
print("The page about the results says what it has to say.")
