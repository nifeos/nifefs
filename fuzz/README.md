# Fuzz target of `nifefs`

The target uses cargo-fuzz and needs a nightly toolchain. From the repository root:

```sh
cargo install --locked cargo-fuzz
cargo +nightly fuzz list
cargo +nightly fuzz build
```

The weekly workflow runs every target for five minutes. To run one by hand, give libFuzzer a scratch
directory first, so that what it finds does not land among the committed inputs:

```sh
mkdir -p "$TMPDIR/work"
cargo +nightly fuzz run nifefs_roundtrip "$TMPDIR/work"
```

The first run starts from `fuzz/seeds/nifefs_roundtrip` when that directory holds inputs, and
libFuzzer writes new inputs to `fuzz/corpus/nifefs_roundtrip`, which stays out of the tree. A crash
input becomes a regression test in the crate, beside the code it broke.

## `nifefs_roundtrip`

The two Kani harnesses prove the bound arithmetic and the short-image guard. A whole-parse totality
proof did not converge, so nothing proves `Fs::parse` panic-free over every image. What can go wrong
unseen is the writer and the reader disagreeing. The target packs a set of (name, contents) pairs the
writer accepts, parses the image back, and checks that every name reads back its own bytes and that
the directory holds exactly those names. A name over the limit that the writer truncated instead of
refusing would put two distinct files under one name and lose the second, and a reader that returned
another file's bytes would still hold every entry. A data-loss bug in an archive format is worse
than a panic, and much quieter.

Duplicate names are legal input and `read` answers with the first entry, so the target asserts
against the first entry for each name.
