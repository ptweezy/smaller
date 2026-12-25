# Benchmark

`bench` times every library through the same small interface (`library.h`), in one process and in turns. Before timing starts, all output is checked, by a small decoder of its own (`judge.h`) or by comparing it with the original.

On a new machine:

```sh
bench/setup.sh ~/bench-data
cd ~/bench-data/libraries/out
./bench -m c -L libdeflate=1,6 -R gcc/libdeflate.so,gcc/isal.so -- ~/bench-data/corpus/s1/* >results.tsv
python3 PATH_TO_THIS_FOLDER/quick.py results.tsv
```

`setup.sh DIR [NAMES]` downloads the test data and the other libraries' sources, and builds them. Without names, it takes zlib, zlib-ng, ISA-L, and libdeflate with and without two open pull requests (#488 and #501). It needs Git, Python 3, CMake, Make, GCC and Clang, and on x86 also NASM.

| Script | What it does |
|---|---|
| `build_libraries.sh SRC OUT TAG [NAMES]` | builds the benchmark and the libraries, each as a shared object that only exports `library_get()` |
| `corpus.py DIR` | makes the test data |
| `time.sh` | builds variants of this library and times them beside others |
| `run_baseline.sh OUT CORPUS RESULTS [PARTS]` | runs the full set of tests for all other libraries |
| `quick.py`, `top.py`, `report.py` | print results as tables |
| `streams.py` | makes compressed streams from files |
| `machine.sh` | says what CPU and compilers a machine has |
| `size.sh` | fails if the C library has grown past its limit. The tests on GitHub run it |

The top of `bench.c` explains all options. The most important ones:

| Option | Meaning |
|---|---|
| `-m` | `c` compress, `d` decompress, `cs` and `ds` the same in pieces, `k` checksums |
| `-f` | `raw`, `zlib` or `gzip` |
| `-R` | the libraries to time |
| `-L name=levels` | levels to run, by the library's own name (such as `isa-l`). Without it, all levels run |
| `-S lib.so:level` | who makes the streams for decompression |
| `-s` | piece sizes in bytes, 0 for the whole file |
| `-r`, `-T`, `-B` | rounds, seconds and bytes per measurement |

A row of the output can say `FAILED`, for example when QPL meets a match further back than its 4 KB window.

## On GitHub's machines

The workflow "Run a command" (`.github/workflows/run.yml`) runs any command on them, with a prepared benchmark if needed. Their speed varies from run to run, because other people's jobs run on the same computers. So the only timings worth comparing are those taken in turns within one run, and the results in this repository come from other machines.
