# Tests, packages and releases

Everything here runs on GitHub's machines, and most of it also on your own.

**A part of this is still a plan.** What works today: `test.yml`, `benchmark.yml` (compares the speed of two versions, see
[bench/README.md](../bench/README.md)), and `ci/package.sh` with `ci/test-package.sh`, for packages that only have the static
library, except for testing those for MSVC.

## Workflows

| | When | What |
|---|---|---|
| `test.yml` | every push to `main`, every pull request | tests that take a few minutes |
| `performance.yml` | the same | whether this version is slower or larger than the one before |
| `packages.yml` | nightly, release | the C library for every platform that isn't Apple's or Windows |
| `bundles.yml` | nightly, release | the C library for Apple's platforms and Windows; an XCFramework, a package for Android, a WebAssembly module |
| `emulators.yml` | nightly, release | other CPUs, older x86 CPUs, WebAssembly, and systems without an operating system, on Linux |
| `systems.yml` | nightly, release | Windows, Apple's systems and simulators, BSDs and other systems in virtual machines |
| `exhaustive.yml` | nightly, release | tests with new random numbers and a lot more work, fuzzing, sanitizers, Miri, mistakes on purpose, real files |
| `nightly.yml` | every night in which something is new | all of the above |
| `release.yml` | a tag `v1.2.3`, or by hand as a rehearsal | all of the above, then a draft of the release |

Each of them can be started by hand (`gh workflow run NAME.yml --ref BRANCH`), and has the input `only`: a regular expression
that chooses some of its jobs or platforms.

## Packages

`ci/targets.py` lists the platforms, `ci/package.sh TARGET` builds the package for one (with `REUSE=1` only if it is missing). It is called
`zmash-VERSION-TARGET.tar.gz`, or `.zip` for Windows, and has one folder with the same name:

| | |
|---|---|
| `include/zmash.h` | |
| `lib/libzmash.a` | the static library, `zmash.lib` for Windows with MSVC |
| `lib/libzmash.so` | the shared one (`.dylib`, `bin/zmash.dll`), where the platform has such a thing |
| `lib/pkgconfig/zmash.pc`, `lib/cmake/zmash/` | so that build systems find it, wherever the folder is |
| `README.md`, `LICENSE-MIT`, `LICENSE-APACHE` | |

Beside it, `zmash-VERSION-TARGET.json` says what is in it.

## Tests

`ci/test-package.sh PACKAGE` tests a package with two programs in C: `tests/capi.c` has what the header promises, and
`tests/portable.c` makes random data and streams, and decodes them with a simple decoder of its own. The second one doesn't
even need an operating system. Where Rust's standard library exists, all tests in `tests/` run, too.

What passed gets written down with `ci/tested.sh`. The list of platforms in a release is made from these notes, so it says for
each platform whether it was tested on a real CPU, in an emulator, or only built.
