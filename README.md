# zmash

A DEFLATE, zlib and gzip library in C, made for speed. Work in progress: see [the design](docs/design.md) for the plan and [the results](RESULTS.md) for where it stands.

```sh
make          # build/libzmash.a and .so (.dylib on macOS)
make check    # tests, also with sanitizers (needs zlib)
make fuzz     # compares the decompressor with zlib on damaged and unusual streams
```

The API is in [include/zmash.h](include/zmash.h), the benchmark in [bench/](bench/README.md), and the experiments behind the design in [lab/](lab/).
