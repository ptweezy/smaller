# Changes

What is new in each version, for people who use the library.

## Unreleased

The first version.

- Decompresses DEFLATE, zlib and gzip data that is in memory as a whole or comes in pieces (`StreamDecompressor`), also with preset dictionaries.
- Compresses such data at ten levels, as a whole or in pieces (`StreamCompressor`), with flushes and preset dictionaries.
- `CompressWriter` and `DecompressReader` do both for everything that is written or read.
- Computes CRC-32 and Adler-32 checksums.
- Has an interface for Rust and one for C. Neither needs any other library, or Rust's standard library.
- Comes as a package for JavaScript, with WebAssembly, for browsers, Node.js, Deno and Bun.
- Comes as a C library for almost every platform that Rust knows. The list of platforms says for each whether it was tested on a real CPU, in an emulator, or not at all.
