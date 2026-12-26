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
| Decompression | Works for whole buffers. On 64-bit ARM and on x86-64 CPUs with AVX2, blocks of more than a few KB are decoded in ten places at once. Streams that arrive in pieces come next |
| Compression | Works for whole buffers and for streams in pieces, with flushes and preset dictionaries. There are levels 0 to 9. Level 0 stores the data, 1 to 3 are the fast ones, 4 to 8 look at every position for smaller output, and 9 makes the smallest output, however long that takes. Something between 8 and 9 comes next |
| CRC-32 and Adler-32 | Work, with SIMD on x86-64 and 64-bit ARM, and with plain code on other CPUs |
| Binary size | **Not reached yet.** The library has 76 KB of code and tables on x86-64 and 58 KB on 64-bit ARM. The limit is 72 KB and 60 KB, which is a little less than the libdeflate that comes with Ubuntu 26.04, and there are still parts to come. So all of them are being made smaller |

[The results](RESULTS.md) will show how it does beside the best other libraries, losses first. [The design](docs/design.md) explains the ideas and what experiments have shown so far, with first measurements of each part. An earlier decoder in C, its tests and those experiments are in the Git history, at commit `4807407`.

## Using it

```rust
use zmash::{Compressor, Decompressor, Format};

let compressed = Compressor::new(6).unwrap().compress_to_vec(Format::Gzip, b"hello");
let mut out = [0; 5];
Decompressor::new().decompress(Format::Gzip, &compressed, &mut out).unwrap();
assert_eq!(&out, b"hello");
```

Data that is too large for memory, or that is made bit by bit, can be compressed in pieces. `CompressWriter` compresses everything that is written to it:

```rust
use std::{fs::File, io};
use zmash::{CompressWriter, Format};

fn pack(from: &str, to: &str) -> io::Result<()> {
    let mut packed = CompressWriter::new(6, Format::Gzip, File::create(to)?).unwrap();
    io::copy(&mut File::open(from)?, &mut packed)?;
    packed.finish()?;
    Ok(())
}
```

Where there is no writer, `StreamCompressor` takes the pieces as they come, and needs no standard library. It also has flushes, for messages that have to arrive at once, and preset dictionaries.

It isn't on crates.io, so clone the repository to try it. It needs Rust 1.100 or newer, because recent versions can do more without unsafe code. It has no dependencies and works without the standard library. Unsafe code is denied by default, and the few modules that need some are listed in [src/lib.rs](src/lib.rs).

- `cargo test` builds and tests it. [What the tests do](tests/README.md)
- `cargo build --release -p zmash-capi` makes a C library out of it, with [this header](capi/include/zmash.h). That part needs unsafe code for C's pointers.
- `bench/` compares it with [other libraries](bench/README.md).

A project that has zmash as a dependency gets neither the compiler settings in [.cargo/config.toml](.cargo/config.toml) nor those for a release build in [Cargo.toml](Cargo.toml). zmash works the same without them, but its code is up to a quarter larger. You can copy the `[build]` section into the `.cargo/config.toml` of your project, and `lto`, `codegen-units` and `panic` into the `[profile.release]` of its `Cargo.toml`. There, they apply to all of your crates, and a future compiler may not accept the options for LLVM any more.

## Licence

You can use it under the [Apache License, Version 2.0](LICENSE-APACHE), or under the [MIT licence](LICENSE-MIT), whichever you prefer.

Unless you explicitly state otherwise, any contribution that you intentionally submit for inclusion in this library, as defined in the Apache-2.0 licence, is licensed under both of them, without any additional terms or conditions.
