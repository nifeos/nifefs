# nifefs

[![check](https://github.com/nifeos/nifefs/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/nifeos/nifefs/actions/workflows/ci.yml?query=branch%3Amain)
[![proofs](https://github.com/nifeos/nifefs/actions/workflows/proofs.yml/badge.svg?branch=main)](https://github.com/nifeos/nifefs/actions/workflows/proofs.yml?query=branch%3Amain)
[![license](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](https://github.com/nifeos/nifefs#license)
[![minimum Rust version](https://img.shields.io/badge/rust-1.88%2B-blue.svg)](https://github.com/nifeos/nifefs/blob/main/Cargo.toml)

A read-only, flat, fixed-size archive format, and the one crate that defines it. A writer packs an
image with `write_image`, a reader parses it with `Fs::parse`, and both sides agree because they
share this code. The crate is `no_std`, holds no `unsafe` and no dependency, and offers a choice of
the MIT or the Apache-2.0 license.

## What it does

An image holds a superblock and a directory in its first 14 blocks, then file data, each file
starting on a 512-byte block. The superblock is the magic `CRKR0002` and a little-endian count; the
directory holds one 40-byte entry per file, a 32-byte NUL (null)-padded name and two 32-bit words,
the absolute start block and the length. The format holds up to 178 files. `Fs` borrows the whole
image and decodes an entry on demand, so a reader costs a slice and a count and never an entry
array. The crate's `docs/format.md` covers the layout, the version rule and the limits.

## EXAMPLES

```rust
use nifefs::{Fs, image_size, write_image};

let files: [(&str, &[u8]); 2] = [("motd", b"welcome to the archive\n"), ("init", b"\x7fELF")];
let mut image = vec![0u8; image_size(&files)];
write_image(&files, &mut image).unwrap();

let fs = Fs::parse(&image).unwrap();
assert_eq!(fs.len(), 2);
assert_eq!(fs.read("motd"), Some(&b"welcome to the archive\n"[..]));
assert_eq!(fs.read("missing"), None);
```

## What is proven

Two Kani harnesses carry the parser's safety:

- `the_validation_implies_reads_slice_is_in_bounds` proves the arithmetic that `parse` and `read`
  share: for any start block, length and image length, an accepted entry lies inside the image, so
  `read` cannot index past it. The harness calls the same function the two entry points call, so it
  proves something about the shipped code and not about a copy of its arithmetic.
- `a_short_image_is_refused_not_indexed` proves that an image one byte shorter than the directory
  span comes back `Truncated` from the length guard, before any entry read. The harness uses an
  array of 7,167 bytes with symbolic contents, so it proves one short length and not every length
  below the directory span.

Two properties stay outside the proofs. A whole-parse totality proof over a symbolic image did not
converge, so nothing here proves that `parse` terminates over every image. `name_str` is not proved
either: its panic surface is a slice bounded by `position()`, and its UTF-8 half is `core`'s
validator.

### Prerequisites

Install Rust with [rustup](https://rustup.rs), which provides `cargo` and `rustc`, and install a C
compiler and linker: `build-essential` on Ubuntu (`apt-get install -y build-essential`), or the
equivalent for your system. The falsification replay below also uses `patch`.

### Running the proofs

Install Kani 0.68.0, then set it up. The setup step downloads a model checker and installs the
nightly toolchain that Kani uses through rustup, so it needs network access.

```sh
cargo install --locked kani-verifier --version 0.68.0
cargo kani setup
```

Run both harnesses with `cargo kani`. On an x86_64 Linux host with Kani 0.68.0, a full run took
7.2 seconds on a fresh build and peaked at 335,880 KiB. Later runs took about 5 to 7 seconds and
peaked at 53,192 KiB, 83,364 KiB and 336,560 KiB. To run one harness, give the full module path,
because `--exact` refuses a bare name:

```sh
cargo kani
```

```sh
cargo kani --harness verification::the_validation_implies_reads_slice_is_in_bounds --exact
```

A passing run prints a few lines that look alarming and mean nothing: `use of an unstable feature`,
`Found the following unsupported constructs`, `aborting path on assume(false)`, and checks described
as unreachable code. The answer is the last line, `Complete - N successfully verified harnesses, 0
failures, N total.`

### Running one falsification patch

Each harness carries a patch that turns it red, which shows what the proof holds against. Replay one
from the crate root:

```sh
patch -p1 --no-backup-if-mismatch < falsifications/verification.a_short_image_is_refused_not_indexed.patch
cargo kani --harness verification::a_short_image_is_refused_not_indexed --exact   # ends VERIFICATION:- FAILED
git checkout -- src
```

The failing run ends `VERIFICATION:- FAILED` and does not name the harness assertion. With the
length guard weakened to one block, `parse` accepts an image one byte short of the directory span.
The output shows `2 of 167 failed (165 undetermined)`: a failed check `unwinding assertion loop 0`
in `Fs::parse`, and a placeholder message from the standard library's `panicking.rs` that says Kani
does not support a message formatted at runtime. The replay of
`falsifications/verification.the_validation_implies_reads_slice_is_in_bounds.patch` prints only that
placeholder message, although its header expects `an entry begins at its own block`, a string that
does not occur in the log. The replay of `a_short_image_is_refused_not_indexed` takes about 80
seconds and peaks near five gigabytes of memory, so it is the slow half of a proof run. Restore
the source with the last line, or the next run still holds the weakened guard.

## Using the crate

The crate carries `publish = false` in `Cargo.toml`, so crates.io has no package and no release tag
exists. Depend on it by a git revision, and name the package because the repository holds two
packages, `nifefs` and the `fuzz` crate:

```sh
cargo add --git https://github.com/nifeos/nifefs nifefs
```

Pin a commit revision in `Cargo.toml` when you need a fixed version, since the repository has no
tags. Build the API documentation locally with `cargo doc --no-deps`; docs.rs has no page for this
crate.

## Building and testing

```sh
cargo test
rustup target add aarch64-unknown-none-softfloat riscv64imac-unknown-none-elf x86_64-unknown-none
cargo build --lib --target aarch64-unknown-none-softfloat
cargo build --lib --target riscv64imac-unknown-none-elf
cargo build --lib --target x86_64-unknown-none
```

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the local checks and the shared workflows. The fuzz
target and its commands are in [fuzz/README.md](fuzz/README.md).

## BUGS

- The writer refuses a name over 32 bytes or one holding a NUL, and never truncates it: two names
  agreeing up to the cut would become one.
- A duplicate name is no error, and the first entry wins; only the writer keeps names unique.
- `MAXIMUM_FILES` grows with the suite, not the system, so a resize lands on whoever merges.
- `write_image` does not refuse a file longer than 4,294,967,295 bytes (4 GiB minus one); it stores
  the low 32 bits of the length, so `read` returns a shorter slice than the file holds.
- The falsification of `a_short_image_is_refused_not_indexed` takes about 80 seconds and peaks near
  five gigabytes of solver memory, so it is the slow half of a proof run.
- A reader holding one block sees only the first 12 files, and nothing in the format says so.
- No directories, writes or permissions: the format is read-only by design.
- `Fs::parse` checks an entry's data bounds but not that `start_block >= DIRECTORY_BLOCKS`, so an
  accepted image can make `read` return header bytes.
- A name that is not valid UTF-8 yields `None` from `name_str`, so `read(&str)` cannot address it.

## Minimum Rust version

Rust 1.88. Check it with the toolchain pinned to that release:

```sh
rustup toolchain install 1.88 --profile minimal
cargo +1.88 test
rustup +1.88 target add aarch64-unknown-none-softfloat
cargo +1.88 build --lib --target aarch64-unknown-none-softfloat
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option.
