# Benchmark

`bench` times every library through the same small interface (`library.h`). Each library is built as a shared object that only exports `library_get()`. Every output is decoded and compared before timing starts.

- `setup.sh DIR` prepares everything on a new machine: it downloads the test data and the other libraries' sources, and builds them.
- `build_libraries.sh SRC OUT TAG [NAMES]` builds the libraries and the benchmark itself.
- `run_baseline.sh OUT CORPUS RESULTS [PARTS]` runs the full set of tests on one machine. Each library runs in the build (gcc or clang) listed at the top of the script, which was the faster one in a first test.
- `report.py [-m] FILES` and `top.py RESULTS_DIR...` summarise the results.

One run by hand:

```sh
bench -m c -f raw -L libdeflate=1,6 -R libdeflate.so,isal.so -- files
```

| Option | Meaning |
|---|---|
| `-m` | `c` compress, `d` decompress, `cs` and `ds` the same in pieces, `k` checksums |
| `-f` | `raw`, `zlib` or `gzip` |
| `-s` | piece sizes in bytes, 0 for the whole file |
| `-L name=levels` | levels to run, by the library's own name (such as `isa-l`). Without it, all levels run |
| `-S lib.so:level` | who makes the streams for decompression |
| `-r`, `-T`, `-B` | rounds, seconds and bytes per measurement |
| `-V` | extra decoders that check the output |

Columns of the output: machine, mode, format, library, level, stream source, file, piece size, number of pieces, bytes, compressed bytes, best time and median time in nanoseconds. A row can say `FAILED`, for example when QPL meets a match further back than its 4 KB window.

## On GitHub's machines

The workflow "Run a command" (`.github/workflows/run.yml`) runs any command on them, with a prepared benchmark if needed. Their speed varies from run to run, because other people's jobs run on the same computers. So the only timings worth comparing are those taken in turns within one run, and the results in this repository come from other machines.
