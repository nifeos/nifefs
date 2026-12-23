# The nifefs format

nifefs is a read-only, flat, fixed-size archive. A kernel receives one as an initial ramdisk, and a
program on the host writes one with `write_image` from this crate; this repository carries no
separate disk tool to make or inspect an image. One crate defines the format and every reader uses
it, so a format change reaches all of them at once.

## The layout

The writer produces an image whose length is a whole number of 512-byte blocks. The first 14 blocks
carry the superblock and the directory; file data begins at block 14. A file starts at its own
block, and any tail in its last block stays unused.

| offset | bytes | what |
|---|---|---|
| 0 | 8 | magic, `CRKR0002` |
| 8 | 4 | entry count, little-endian `u32` |
| 12 | 40 each | one directory entry per file |

The 12-byte header is the magic plus the count. Each 40-byte entry holds a 32-byte name, padded with
NUL (null) bytes, then the file's absolute start block and its length, each a little-endian 32-bit
word. The constants carry these names: `HEADER_BYTES` is 12, `ENTRY_BYTES` is 40,
`MAXIMUM_NAME_BYTES` is 32, `DIRECTORY_BLOCKS` is 14 and `BLOCK` is 512.

## The magic and the version

The last four bytes of the magic carry a version. A change a reader can detect bumps it. A wider
entry is such a change: a reader striding the old width finds a plausible name at the wrong offset
and returns the wrong file rather than an error. A move of `DIRECTORY_BLOCKS` does not bump it,
because `start_block` is absolute and every reader finds the same data at the same offsets.

## The numbers, and why

`DIRECTORY_BLOCKS = 14` puts `MAXIMUM_FILES` at 178: the directory span past the header, in whole
entries, `(14 * 512 - 12) / 40`. Fifty entries of headroom sit over a large suite image, because
independent changes grow an image and cannot see each other, so the cost of a ceiling reached lands
on whoever merges. Fourteen blocks cost 7,168 bytes of every image. The one other cost belongs to a
raise: `a_short_image_is_refused_not_indexed` proves its boundary for an array of
`DIRECTORY_BLOCKS * BLOCK - 1` bytes with symbolic contents, and that harness's own time is what to
watch.

`MAXIMUM_NAME_BYTES = 32` clears the longest settled program name, 25 bytes, by seven. A larger
limit takes a byte off every directory entry in every image for no name that exists, and a raise
costs no data migration, because every image regenerates from this crate.

`Fs` holds a borrowed image and a count, and no entry array. That keeps `MAXIMUM_FILES` off the
stack of any caller that holds an `Fs`, and the host test `fs_does_not_grow_with_maximum_files`
pins it. Entries decode on demand, a few instructions per lookup on a path that runs a handful of
times per boot.

## Reading an image

`Fs::parse` validates the whole directory up front:

- the image is at least `DIRECTORY_BLOCKS * BLOCK` bytes, or `parse` returns `Truncated`;
- the first eight bytes are the magic, or it returns `BadMagic`;
- the count is at most `MAXIMUM_FILES`, or it returns `TooManyFiles`;
- every entry's `start_block * BLOCK + len` is at most the image length, or it returns
  `OutOfBounds`.

`Fs::parse` does not require the image length to be a whole number of `BLOCK` bytes; a partial last
block passes when every entry fits.

A returned `Fs` has nothing left to check. `entries()` decodes one entry at a time, and
`read(name)` returns the first entry with that name as a slice into the borrowed image.

## Duplicates and names

A duplicate name is legal. `read` returns the first entry whose name matches, so packing two files
under one name hides the second. The writer checks names for length and for NUL bytes before it
writes anything, because a name over the limit or one holding a NUL would otherwise merge with
another entry or become unfindable.

A name is the bytes up to the first NUL, and `name_str` returns `None` when those bytes are not
valid UTF-8. Such an entry exists in the directory and `read(&str)` cannot address it; `entries()`
still yields it.

## A reader with one block

Entries pack from the header with no per-block padding, so one may straddle a block boundary. A
reader holding the whole image does not care. A reader with one 512-byte buffer must stop at
`ENTRIES_IN_FIRST_BLOCK`, which is 12: the entries that fit entirely inside block 0. Past that
count, the next entry's bytes may not be in the buffer. The format states no such limit, so a
one-block reader that walks the whole directory needs to know this rule from outside the image.

## What the proofs cover

Two Kani harnesses carry the parser's safety.

`the_validation_implies_reads_slice_is_in_bounds` proves, for every entry value and image length,
that an accepted entry lies inside the image, so `read` cannot index past it. It calls the function
that `parse` and `read` share, so the check and the indexing cannot drift apart.

`a_short_image_is_refused_not_indexed` proves that an image one byte shorter than the directory
span comes back `Truncated` from the length guard, before any entry read. The harness uses an array
of `DIRECTORY_BLOCKS * BLOCK - 1` bytes with symbolic contents, so it proves one short length and
not every length below the directory span. The harness carries `#[kani::unwind(9)]`; on the correct
tree no loop is reachable, so the bound removes no path and adds no unwinding assertion.

A whole-parse totality proof over a symbolic image did not converge, so nothing proves that `parse`
terminates over every image, nor the `u32le` and `copy_from_slice` indexing it would add. `name_str`
stays outside the proofs too: its panic surface is a slice bounded by `position()`, and its UTF-8
half is `core`'s validator.

## Limits

- No directories, no writes and no permissions. The format is read-only by design.
- `MAXIMUM_FILES` grows with the suite, not with the system. A directory whose size sits in the
  superblock would let a reader learn it from the image instead of from a constant every reader
  agrees on; the format does not have one.
- `parse` checks an entry's data bounds but not that `start_block >= DIRECTORY_BLOCKS`, so an
  accepted image can make `read` return header bytes.
- A file's length is a 32-bit little-endian word, so the format holds at most 4,294,967,295 bytes
  per file. `write_image` does not check a longer slice and stores the low 32 bits of its length,
  so `read` returns a shorter slice than the file holds.
