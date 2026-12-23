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
- `a_short_image_is_refused_not_indexed` proves that every image shorter than the directory span
  comes back `Truncated` from the length guard, before any entry read.

Two properties stay outside the proofs. A whole-parse totality proof over a symbolic image did not
converge, so nothing here proves that `parse` terminates over every image. `name_str` is not proved
either: its panic surface is a slice bounded by `position()`, and its UTF-8 half is `core`'s
validator.

### Running the proofs

Install Kani 0.68.0, then set it up. The setup step downloads a model checker, so it needs network
access.

```sh
cargo install --locked kani-verifier --version 0.68.0
cargo kani setup
```

A full run takes 5 to 7 seconds, with a peak of about 300 MiB on a fresh build and about 50 MiB on
a warm rerun, measured on an x86_64 Linux host with Kani 0.68.0. To run one harness, give the full
module path, because `--exact` refuses a bare name:

```sh
cargo kani --harness verification::the_validation_implies_reads_slice_is_in_bounds --exact
```

A passing run prints a few lines that look alarming and mean nothing: `use of an unstable feature`,
`Found the following unsupported constructs`, `aborting path on assume(false)`, checks described as
unreachable code, and future-compatibility warnings from Kani's toolchain. The answer is the last
line, `Complete - N successfully verified harnesses, 0 failures, N total.`

### Running one falsification patch

Each harness carries a patch that turns it red, which shows what the proof holds against. Replay one
from the crate root:

```sh
patch -p1 --no-backup-if-mismatch < falsifications/verification.a_short_image_is_refused_not_indexed.patch
cargo kani --harness verification::a_short_image_is_refused_not_indexed --exact   # ends VERIFICATION:- FAILED
git checkout -- src
```

The failing run prints `VERIFICATION:- FAILED` and names the assertion that broke: with the length
guard weakened to one block, `parse` accepts an image one byte short of the directory span. The
replay takes about a minute and peaks near five gigabytes of memory, so it is the slow half of a
proof run. Restore the source with the last line, or the next run still holds the weakened guard.

## Building and testing

```sh
cargo test
rustup target add aarch64-unknown-none-softfloat riscv64imac-unknown-none-elf x86_64-unknown-none
cargo build --lib --target aarch64-unknown-none-softfloat
cargo build --lib --target riscv64imac-unknown-none-elf
cargo build --lib --target x86_64-unknown-none
```

## BUGS

- The writer refuses a name over 32 bytes or one holding a NUL, and never truncates it: two names
  agreeing up to the cut would become one.
- A duplicate name is no error, and the first entry wins; only the writer keeps names unique.
- `MAXIMUM_FILES` grows with the suite, not the system, so a resize lands on whoever merges.
- `write_image` refuses a file longer than 4,294,967,295 bytes (4 GiB minus one), the most the
  format's 32-bit length field holds.
- The falsification of `a_short_image_is_refused_not_indexed` takes about a minute and peaks near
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
cargo +1.88 build --lib --target aarch64-unknown-none-softfloat
```

## License

Licensed under either of the MIT license (`LICENSE-MIT`) or the Apache License, Version 2.0
(`LICENSE-APACHE`), at your option.
