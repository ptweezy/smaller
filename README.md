# zmash

A DEFLATE, zlib and gzip library in Rust.

## Goals

- Better compression ratios than all other libraries
- Faster than all other libraries
- Smaller binary than libdeflate, ISA-L and zlib, with its growth kept extremely limited
- Memory-safe
- As portable as possible, with all solutions applying as widely as possible on all CPUs

## Where it stands

**These are goals, not results. This is an early work in progress, and not ready for use.** What works today:

| Part | State |
|---|---|
| Decompression | Works, one position at a time. Decoding large inputs in several places at once comes next |
| Compression | Level 0 stores the data. Level 1 compresses it, but a simple match finder still stands in for the real one. The real levels exist, and are being made smaller before they go in |
| CRC-32 and Adler-32 | Work, with SIMD on x86-64 and 64-bit ARM, and with plain code on other CPUs |

The fast versions are being written. Once they are in, [the results](RESULTS.md) will show how they do beside the best other libraries, losses first. [The design](docs/design.md) explains the ideas behind them and what experiments have shown so far. An earlier decoder in C, its tests and those experiments are in the Git history, at commit `4807407`.

## Using it

```rust
use zmash::{Compressor, Decompressor, Format};

let compressed = Compressor::new(1).unwrap().compress_to_vec(Format::Gzip, b"hello");
let mut out = [0; 5];
Decompressor::new().decompress(Format::Gzip, &compressed, &mut out).unwrap();
assert_eq!(&out, b"hello");
```

It isn't on crates.io, so clone the repository to try it. It needs Rust 1.100 or newer, because recent versions can do more without unsafe code. It has no dependencies and works without the standard library. Unsafe code is denied by default, and the few modules that need some are listed in [src/lib.rs](src/lib.rs).

- `cargo test` builds and tests it. [What the tests do](tests/README.md)
- `cargo build --release -p zmash-capi` makes a C library out of it, with [this header](capi/include/zmash.h). That part needs unsafe code for C's pointers.
- `bench/` compares it with [other libraries](bench/README.md).

## Licence

You can use it under the [Apache License, Version 2.0](LICENSE-APACHE), or under the [MIT licence](LICENSE-MIT), whichever you prefer.

Unless you explicitly state otherwise, any contribution that you intentionally submit for inclusion in this library, as defined in the Apache-2.0 licence, is licensed under both of them, without any additional terms or conditions.
