# zmash

A DEFLATE, zlib and gzip library in Rust, made for speed. Work in progress: see [the design](docs/design.md) for the plan and [the results](RESULTS.md) for where it stands.

- The library itself is `src/`. It needs Rust 1.100, has no dependencies, and works without the standard library.
- `capi/` makes a small C library out of it: `cargo build --release -p zmash-capi`, with [this header](capi/include/zmash.h).
- `bench/` compares it with [every other library](bench/README.md).

Unsafe code is denied by default. The few modules that need some are listed in [src/lib.rs](src/lib.rs).
