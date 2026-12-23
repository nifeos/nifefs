//! **nifefs**: a read-only, flat, fixed-size archive format. One crate defines it: a writer packs
//! an image with [`write_image`] and a reader parses it with [`Fs::parse`], so one definition
//! serves both. Pure logic, host-tested, no `std`.
//!
//! Name: ratified 2026-08-01 (UTC) as `crickerfs`, later renamed. Refused `cricker_fs` (two words).
//!
//! The directory is [`DIRECTORY_BLOCKS`] blocks, holding up to [`MAXIMUM_FILES`] entries.
//! `start_block` is absolute, so a reader never needs [`DIRECTORY_BLOCKS`] to find data; only the
//! writer places it. A name is at most [`MAXIMUM_NAME_BYTES`] bytes and unterminated when full, so
//! readers compare [`MAXIMUM_NAME_BYTES`] bytes and stop at the first NUL (null) byte. The design
//! and the format reference are in the crate's own `docs/format.md`.
//!
//! ```text
//!   blocks 0..DIRECTORY_BLOCKS   the superblock and directory
//!     magic   "CRKR0002"         (8 bytes)
//!     count   u32 LE             how many files       <- HEADER_BYTES = 12 bytes so far
//!     ...then `count` directory entries, each ENTRY_BYTES = 40 bytes:
//!       name        MAXIMUM_NAME_BYTES = 32 bytes, NUL-padded
//!       start_block u32 LE  where the file's data begins (an absolute block number)
//!       len         u32 LE  the file's length in bytes
//!   blocks DIRECTORY_BLOCKS..    file data, each file block-aligned
//! ```
//!
//! # BUGS
//! - A name over [`MAXIMUM_NAME_BYTES`] ([`Error::NameTooLong`]) or holding a NUL
//!   ([`Error::NameHasNul`]) is refused, never truncated: two names agreeing up to the cut would
//!   become one.
//! - A duplicate name is not an error, and the first entry wins; only the writer keeps names
//!   unique.
//! - [`MAXIMUM_FILES`] grows with the suite, not the system, so a resize lands on whoever merges.
//! - `a_short_image_is_refused_not_indexed`'s falsification takes about 80 seconds and peaks near
//!   five gigabytes of solver memory, so it is the slow half of a proof run.
//! - A file longer than 4,294,967,295 bytes (4 GiB minus one) is refused ([`Error::FileTooLong`]).
//! - A reader holding one block sees only the first [`ENTRIES_IN_FIRST_BLOCK`] files, and nothing
//!   in the format says so.
//! - No directories, writes or permissions; the format is read-only by design.
//! - [`Fs::parse`] checks an entry's data bounds but not that `start_block >= DIRECTORY_BLOCKS`, so
//!   an accepted image can make [`Fs::read`] return header bytes.
//! - A name that is not valid UTF-8 yields `None` from [`Entry::name_str`], which `read(&str)`
//!   cannot address.

#![no_std]
#![forbid(unsafe_code)]

/// The block size, and the alignment of everything.
pub const BLOCK: usize = 512;

/// Superblock magic. Version in the last four bytes, so a format change is legible.
///
/// Bump it when a reader can tell. A wider entry is such a change: a reader striding the old width
/// would return the wrong file instead of [`Error::BadMagic`], and the bump also makes a stale
/// image left in a build directory fail loudly. A move of [`DIRECTORY_BLOCKS`] is not, since
/// `start_block` is absolute.
pub const MAGIC: [u8; 8] = *b"CRKR0002";

/// How many blocks the superblock-and-directory occupies. File data starts after it.
///
/// 14, which puts [`MAXIMUM_FILES`] at 178: fifty entries clear of a large suite image, because
/// changes that grow the image cannot see each other and the ceiling lands on whoever merges. A
/// raise needs no magic bump. Its one cost besides image bytes is
/// `a_short_image_is_refused_not_indexed`, which proves over a symbolic array of
/// `DIRECTORY_BLOCKS * BLOCK - 1` bytes; watch that harness's own time on a raise.
pub const DIRECTORY_BLOCKS: usize = 14;

/// The magic plus the count, before the first entry.
pub const HEADER_BYTES: usize = 12;

/// The longest archive name, in bytes. A name that uses all of them has no NUL terminator.
///
/// 32, which clears the longest settled program name, 25 bytes, by 7 bytes. Not larger, because
/// every extra byte is a byte off every directory entry in every image, and a raise costs no data
/// migration: every image regenerates from this crate.
pub const MAXIMUM_NAME_BYTES: usize = 32;

/// One directory entry: the name, then `start_block` and `len` as `u32`s.
pub const ENTRY_BYTES: usize = MAXIMUM_NAME_BYTES + 8;

/// How many entries fit **entirely inside block 0**, which is the bound for a reader that has only
/// one block buffered. 12 at `MAXIMUM_NAME_BYTES = 32`.
///
/// Entries pack from [`HEADER_BYTES`] with no per-block padding, so one may straddle a block
/// boundary. A reader that walks the directory inside one 512-byte buffer needs this bound;
/// without it, it would read past the last complete entry.
pub const ENTRIES_IN_FIRST_BLOCK: usize = (BLOCK - HEADER_BYTES) / ENTRY_BYTES;

/// The most files an archive can hold: the directory blocks, past the header, in whole entries.
/// **178 at `DIRECTORY_BLOCKS = 14` and `ENTRY_BYTES = 40`.** It costs image bytes and no stack,
/// because [`Fs`] holds no entry array.
///
/// Name: ratified 2026-10-27 (UTC).
pub const MAXIMUM_FILES: usize = (DIRECTORY_BLOCKS * BLOCK - HEADER_BYTES) / ENTRY_BYTES;

/// Why [`Fs::parse`] refused an image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// The first eight bytes are not the archive magic.
    BadMagic,
    /// The directory claims more entries than [`MAXIMUM_FILES`] allows.
    TooManyFiles,
    /// A name longer than [`MAXIMUM_NAME_BYTES`] bytes. Refused rather than truncated: two names
    /// agreeing in their first [`MAXIMUM_NAME_BYTES`] bytes would otherwise become one entry, and
    /// the reader would return whichever file was packed first. See the crate's BUGS section.
    NameTooLong,
    /// A name containing a NUL byte, which the format cannot represent.
    ///
    /// Names are NUL-padded and every reader stops at the first NUL, so `"a\0b"` would read back
    /// as `"a"` and `read("a\0b")` would find nothing: the same collision as
    /// [`Error::NameTooLong`], refused for the same reason. `fuzz/fuzz_targets/nifefs_roundtrip`
    /// holds the property.
    NameHasNul,
    /// A file's data runs past the end of the image.
    OutOfBounds,
    /// The image is smaller than the directory span ([`DIRECTORY_BLOCKS`] blocks).
    Truncated,
    /// A file is longer than 4,294,967,295 bytes (4 GiB minus one), the most the format's 32-bit
    /// length field holds.
    ///
    /// Name: provisional. It follows [`Error::NameTooLong`].
    FileTooLong,
}

impl core::fmt::Display for Error {
    /// The refusal as one lower-case sentence, with no closing period, so a caller can put it
    /// after a colon.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::BadMagic => "it does not start with the archive magic",
            Self::TooManyFiles => "its directory claims more entries than an archive holds",
            Self::NameTooLong => "an entry name is longer than the format allows",
            Self::NameHasNul => "an entry name contains a NUL byte",
            Self::OutOfBounds => "an entry's data runs past the end of the image",
            Self::Truncated => "the image is shorter than the directory",
            Self::FileTooLong => "a file is longer than the format allows",
        })
    }
}

impl core::error::Error for Error {}

/// One file: a name, and where its bytes are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// NUL-padded on disk; use [`name_str`](Self::name_str) or [`is_named`](Self::is_named)
    /// rather than reading this directly.
    pub name: [u8; MAXIMUM_NAME_BYTES],
    /// The block where this file's data begins.
    pub start_block: u32,
    /// The file's length in bytes (len, the nifefs format specification).
    ///
    /// The format's own word for the field is `len`; a caller reads `length`, so the alias keeps
    /// that spelling searchable.
    #[doc(alias = "length")]
    pub len: u32,
}

impl Entry {
    /// The name as a `&str` up to the first NUL, if it is valid UTF-8.
    ///
    /// Returns `None` when the bytes before the first NUL are not valid UTF-8, the one name the
    /// format admits and [`Fs::read`] cannot address.
    pub fn name_str(&self) -> Option<&str> {
        let end = self
            .name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(MAXIMUM_NAME_BYTES);
        core::str::from_utf8(&self.name[..end]).ok()
    }

    /// Whether this entry's name is exactly `name`.
    pub fn is_named(&self, name: &str) -> bool {
        self.name_str() == Some(name)
    }
}

/// A parsed superblock. Borrows the whole image so file lookups can return slices into it.
///
/// Holds no entry array: entries decode from the borrowed image on demand, so [`MAXIMUM_FILES`]
/// costs no stack for a caller that keeps an `Fs` on one. `fs_does_not_grow_with_maximum_files`
/// keeps it that way.
pub struct Fs<'a> {
    image: &'a [u8],
    count: usize,
}

impl<'a> Fs<'a> {
    /// Validate the whole directory up front: magic, entry count, and every entry's data bounds.
    /// A returned `Fs` has nothing left to check; decoding an entry and every lookup built on it
    /// trust this pass completely.
    ///
    /// # Errors
    /// - [`Error::Truncated`]: the image is shorter than [`DIRECTORY_BLOCKS`] blocks.
    /// - [`Error::BadMagic`]: the first eight bytes are not [`MAGIC`].
    /// - [`Error::TooManyFiles`]: the count is past [`MAXIMUM_FILES`].
    /// - [`Error::OutOfBounds`]: an entry's data runs past the end of the image.
    pub fn parse(image: &'a [u8]) -> Result<Self, Error> {
        // The directory blocks must be present before any entry offset (up to HEADER_BYTES +
        // MAXIMUM_FILES*ENTRY_BYTES, which sits inside DIRECTORY_BLOCKS) is read; this guard is
        // what makes those reads sound.
        if image.len() < DIRECTORY_BLOCKS * BLOCK {
            return Err(Error::Truncated);
        }
        if image[0..8] != MAGIC {
            return Err(Error::BadMagic);
        }

        let count = u32le(image, 8) as usize;
        if count > MAXIMUM_FILES {
            return Err(Error::TooManyFiles);
        }

        // Validate every entry now, so a reader rejects a corrupt image once rather than
        // mid-request.
        for i in 0..count {
            let e = Self::entry_at(image, i);
            Self::entry_bounds(image.len(), e.start_block, e.len)?;
        }

        Ok(Fs { image, count })
    }

    /// How many files the directory holds.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Whether the directory holds no files.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// Decode entry `i` out of the directory. Caller guarantees `i < count`, which every caller
    /// here does by construction; `parse` has already bounds-checked the directory span.
    fn entry_at(image: &[u8], i: usize) -> Entry {
        let off = HEADER_BYTES + i * ENTRY_BYTES;
        let mut name = [0u8; MAXIMUM_NAME_BYTES];
        name.copy_from_slice(&image[off..off + MAXIMUM_NAME_BYTES]);
        Entry {
            name,
            start_block: u32le(image, off + MAXIMUM_NAME_BYTES),
            len: u32le(image, off + MAXIMUM_NAME_BYTES + 4),
        }
    }

    /// The directory, decoded lazily. One `Entry` exists at a time rather than [`MAXIMUM_FILES`]
    /// of them.
    pub fn entries(&self) -> impl Iterator<Item = Entry> + '_ {
        (0..self.count).map(|i| Self::entry_at(self.image, i))
    }

    /// Where entry `(start_block, len)` lies in an image of `image_len` bytes, as `start..end`,
    /// or [`Error::OutOfBounds`] if it does not fit.
    ///
    /// A `start_block` whose byte offset overflows `usize` on the target is refused rather than
    /// wrapped: on a 32-bit target `start_block * BLOCK` can wrap back into the directory.
    ///
    /// [`Fs::parse`] validates every entry with this and [`Fs::read`] slices with it, so the check
    /// and the indexing cannot drift apart, and a model checker can quantify over it without a
    /// symbolic directory.
    fn entry_bounds(image_len: usize, start_block: u32, len: u32) -> Result<(usize, usize), Error> {
        let start = (start_block as usize)
            .checked_mul(BLOCK)
            .ok_or(Error::OutOfBounds)?;
        let end = start.checked_add(len as usize).ok_or(Error::OutOfBounds)?;
        if end > image_len {
            return Err(Error::OutOfBounds);
        }
        Ok((start, end))
    }

    /// The bytes of a file, by name.
    pub fn read(&self, name: &str) -> Option<&'a [u8]> {
        let e = self.entries().find(|e| e.is_named(name))?;
        // Cannot fail: `parse` accepted this entry through this same function, and an `Fs`
        // exists only if `parse` returned. Stated as an `expect` rather than an `ok()?` on
        // purpose: a `None` here would hide the impossible case as a missing file.
        let (start, end) = Self::entry_bounds(self.image.len(), e.start_block, e.len)
            .expect("parse validated every entry with this same function");
        Some(&self.image[start..end])
    }
}

fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The length the directory stores for a file of `size_bytes` bytes, or [`Error::FileTooLong`]
/// when the length does not fit the format's 32-bit length field.
fn stored_file_length(size_bytes: usize) -> Result<u32, Error> {
    u32::try_from(size_bytes).map_err(|_| Error::FileTooLong)
}

/// Refuse a file the directory cannot describe: a name over the limit or holding a NUL, or a length
/// of `size_bytes` bytes that does not fit the length field. [`write_image`] calls this for every
/// file before it writes a byte.
fn check_entry(name: &str, size_bytes: usize) -> Result<(), Error> {
    if name.len() > MAXIMUM_NAME_BYTES {
        return Err(Error::NameTooLong);
    }
    // The padding is a NUL and every reader stops at the first one, so a name holding one would be
    // an entry `read` could never match.
    if name.as_bytes().contains(&0) {
        return Err(Error::NameHasNul);
    }
    stored_file_length(size_bytes)?;
    Ok(())
}

/// Write a nifefs image containing `files` (name, contents) into `out`, returning the number
/// of bytes written. `out` must be at least [`image_size`] bytes, which is how a caller sizes it.
///
/// # Errors
/// - [`Error::TooManyFiles`]: `files` holds more than [`MAXIMUM_FILES`] entries.
/// - [`Error::NameTooLong`]: a name is longer than [`MAXIMUM_NAME_BYTES`].
/// - [`Error::NameHasNul`]: a name holds a NUL byte.
/// - [`Error::FileTooLong`]: a file is longer than 4,294,967,295 bytes (4 GiB minus one), the most
///   the format's 32-bit length field holds.
/// - [`Error::OutOfBounds`]: `out` is shorter than [`image_size`] of `files`.
///
/// Every check runs before the first byte is written, so a refused image leaves `out` unchanged.
///
/// A file longer than 4,294,967,295 bytes (4 GiB minus one) exceeds the format's 32-bit `len`
/// field, so this function returns [`Error::FileTooLong`] and writes nothing.
///
/// # Panics
/// None when `out` holds at least [`image_size(files)`](image_size) bytes, because the size guard
/// runs before any indexing of `out`.
///
/// # Examples
/// Pack two files and read one back:
///
/// ```
/// # use nifefs::{Fs, image_size, write_image};
/// let files: [(&str, &[u8]); 2] = [("motd", b"welcome\n"), ("init", b"\x7fELF")];
/// let mut img = vec![0u8; image_size(&files)];
/// write_image(&files, &mut img).unwrap();
///
/// let fs = Fs::parse(&img).unwrap();
/// assert_eq!(fs.read("motd"), Some(&b"welcome\n"[..]));
/// assert_eq!(fs.len(), 2);
/// ```
pub fn write_image(files: &[(&str, &[u8])], out: &mut [u8]) -> Result<usize, Error> {
    if files.len() > MAXIMUM_FILES {
        return Err(Error::TooManyFiles);
    }
    // Every name and file length is checked before a byte is written, so a rejected archive is not
    // a half-written one.
    for (name, data) in files {
        check_entry(name, data.len())?;
    }
    // The size guard, like the name checks, reads before it writes: a short buffer is an error
    // with no bytes written, not an image that stops halfway through its data.
    if out.len() < image_size(files) {
        return Err(Error::OutOfBounds);
    }

    for b in out.iter_mut() {
        *b = 0;
    }
    out[0..8].copy_from_slice(&MAGIC);
    out[8..HEADER_BYTES].copy_from_slice(&(files.len() as u32).to_le_bytes());

    let mut block = DIRECTORY_BLOCKS as u32; // data starts after the superblock and directory
    for (i, (name, data)) in files.iter().enumerate() {
        let off = HEADER_BYTES + i * ENTRY_BYTES;
        let n = name.len(); // checked against MAXIMUM_NAME_BYTES above
        out[off..off + n].copy_from_slice(&name.as_bytes()[..n]);
        out[off + MAXIMUM_NAME_BYTES..off + MAXIMUM_NAME_BYTES + 4]
            .copy_from_slice(&block.to_le_bytes());
        out[off + MAXIMUM_NAME_BYTES + 4..off + MAXIMUM_NAME_BYTES + 8].copy_from_slice(
            &stored_file_length(data.len())
                .expect("checked above")
                .to_le_bytes(),
        );

        let start = block as usize * BLOCK;
        let end = start + data.len();
        if end > out.len() {
            return Err(Error::OutOfBounds);
        }
        out[start..end].copy_from_slice(data);

        let blocks = data.len().div_ceil(BLOCK).max(1) as u32;
        block += blocks;
    }

    Ok(block as usize * BLOCK)
}

/// How many bytes an image holding `files` needs.
///
/// The result saturates at `usize::MAX` when the block count, or that count multiplied by
/// [`BLOCK`], does not fit in a `usize` on this target, so a caller never sizes a buffer from a
/// wrapped number.
/// [`write_image`]'s size guard reads this, so on a 32-bit target it refuses a short `out` for
/// such an image with [`Error::OutOfBounds`] before it writes a byte.
pub fn image_size(files: &[(&str, &[u8])]) -> usize {
    let mut blocks = DIRECTORY_BLOCKS;
    for (_, data) in files {
        blocks = blocks.saturating_add(data.len().div_ceil(BLOCK).max(1));
    }
    image_size_bytes(blocks)
}

/// How many bytes `blocks` blocks span, saturating at `usize::MAX` when the product does not fit
/// in a `usize` on this target.
fn image_size_bytes(blocks: usize) -> usize {
    blocks.saturating_mul(BLOCK)
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec;

    #[test]
    fn write_then_read_round_trips() {
        let files: [(&str, &[u8]); 2] = [("motd", b"welcome to the archive\n"), ("empty", b"")];
        let mut img = vec![0u8; image_size(&files)];
        let n = write_image(&files, &mut img).unwrap();
        assert_eq!(n, img.len());

        let fs = Fs::parse(&img).unwrap();
        assert_eq!(fs.len(), 2);
        assert_eq!(fs.read("motd"), Some(&b"welcome to the archive\n"[..]));
        assert_eq!(fs.read("empty"), Some(&b""[..]));
        assert_eq!(fs.read("nope"), None);
    }

    /// A file longer than one block pushes the next file to a later block.
    #[test]
    fn files_are_block_aligned() {
        let big = vec![0x41u8; 600]; // > 512, so 2 blocks
        let files: [(&str, &[u8]); 2] = [("big", &big), ("after", b"x")];
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();

        let fs = Fs::parse(&img).unwrap();
        let after = fs.entries().find(|e| e.is_named("after")).unwrap();
        assert_eq!(
            after.start_block as usize,
            DIRECTORY_BLOCKS + 2,
            "big took the two blocks after the directory, after should follow"
        );
        assert_eq!(fs.read("big").unwrap().len(), 600);
    }

    /// **The two derived capacity constants are the values their docs claim.** Nothing else pins
    /// them: every other test compares an image against the same constant it was built from, so an
    /// operator slip in the formula moves both sides together and no round trip notices. The values
    /// are load-bearing outside this crate: a reader buffering one block stops at
    /// `ENTRIES_IN_FIRST_BLOCK`, and a writer refuses at `MAXIMUM_FILES`. A deliberate resize of
    /// `DIRECTORY_BLOCKS` or `ENTRY_BYTES` updates this test in the same commit. The values:
    /// `(512 - 12) / 40 = 12` and `(7168 - 12) / 40 = 178`.
    #[test]
    fn the_capacity_constants_are_the_documented_values() {
        assert_eq!(ENTRIES_IN_FIRST_BLOCK, 12);
        assert_eq!(MAXIMUM_FILES, 178);
    }

    /// A full-directory-sized image, so the truncation guard passes and the magic check refuses it.
    #[test]
    fn bad_magic_is_refused() {
        let img = vec![0u8; DIRECTORY_BLOCKS * BLOCK];
        assert_eq!(Fs::parse(&img).err(), Some(Error::BadMagic));
    }

    #[test]
    fn a_truncated_image_is_refused() {
        assert_eq!(Fs::parse(&[0u8; 10]).err(), Some(Error::Truncated));
    }

    /// **One byte under the directory span is `Truncated`, at the exact boundary.** The guard must
    /// compare against the full `DIRECTORY_BLOCKS * BLOCK` = 7168 bytes; the 10-byte test above is
    /// under every plausible miscalculation of that span (a `+` slip gives 526), so only a
    /// just-under-the-line image proves the multiplication. A guard that let 7167 bytes through
    /// would report `BadMagic` here instead, and would let entry reads run off a short image.
    #[test]
    fn an_image_one_byte_under_the_directory_span_is_truncated() {
        let img = vec![0u8; DIRECTORY_BLOCKS * BLOCK - 1];
        assert_eq!(Fs::parse(&img).err(), Some(Error::Truncated));
    }

    /// **A file whose last byte is the image's last byte is legal, in the writer and the reader.**
    /// Both bounds checks are `end > len`, and every other test ends its data short of a block
    /// boundary, so the accept side of the exact-fit case would otherwise go untested in both
    /// directions: a check hardened to `>=` would refuse a valid archive whose final file is
    /// block-sized. One block of data after a 14-block directory ends at byte 7680 == image
    /// length exactly.
    #[test]
    fn a_file_ending_exactly_at_the_image_end_round_trips() {
        let body = vec![0x5au8; BLOCK];
        let files: [(&str, &[u8]); 1] = [("exact", &body)];
        let mut img = vec![0u8; image_size(&files)];
        let n = write_image(&files, &mut img).unwrap();
        assert_eq!(n, img.len());
        let fs = Fs::parse(&img).unwrap();
        assert_eq!(fs.read("exact"), Some(&body[..]));
    }

    /// `is_empty` had no caller in the tests at all, so all three of its mutations (constant true,
    /// constant false, inverted comparison) were invisible. Both sides pin it to `len() == 0`.
    #[test]
    fn an_empty_archive_is_empty_and_a_packed_one_is_not() {
        let none: [(&str, &[u8]); 0] = [];
        let mut img = vec![0u8; image_size(&none)];
        write_image(&none, &mut img).unwrap();
        let fs = Fs::parse(&img).unwrap();
        assert!(fs.is_empty());
        assert_eq!(fs.len(), 0);

        let files: [(&str, &[u8]); 1] = [("motd", b"hi")];
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();
        assert!(!Fs::parse(&img).unwrap().is_empty());
    }

    /// One entry whose `start_block` (100) lies far past the image.
    #[test]
    fn a_file_pointing_past_the_end_is_refused() {
        let mut img = vec![0u8; DIRECTORY_BLOCKS * BLOCK];
        img[0..8].copy_from_slice(&MAGIC);
        img[8..12].copy_from_slice(&1u32.to_le_bytes());
        let off = HEADER_BYTES;
        img[off + MAXIMUM_NAME_BYTES..off + MAXIMUM_NAME_BYTES + 4]
            .copy_from_slice(&100u32.to_le_bytes());
        img[off + MAXIMUM_NAME_BYTES + 4..off + MAXIMUM_NAME_BYTES + 8]
            .copy_from_slice(&1u32.to_le_bytes());
        assert_eq!(Fs::parse(&img).err(), Some(Error::OutOfBounds));
    }

    /// **A start block whose byte offset overflows `usize` is refused, not wrapped.** On a 32-bit
    /// target `0x800000 * BLOCK` is `2^32`. Unchecked, that product wraps to 0 in a release build,
    /// so `parse` accepts an entry inside the directory, and panics in a debug build. On a 64-bit
    /// target the offset lies past the image, so this test passes there with or without the check:
    /// run it with `cargo test --target i686-unknown-linux-musl`.
    #[test]
    fn a_start_block_that_overflows_usize_is_refused() {
        let mut img = vec![0u8; DIRECTORY_BLOCKS * BLOCK];
        img[0..8].copy_from_slice(&MAGIC);
        img[8..12].copy_from_slice(&1u32.to_le_bytes());
        let off = HEADER_BYTES;
        img[off + MAXIMUM_NAME_BYTES..off + MAXIMUM_NAME_BYTES + 4]
            .copy_from_slice(&0x800000u32.to_le_bytes());
        img[off + MAXIMUM_NAME_BYTES + 4..off + MAXIMUM_NAME_BYTES + 8]
            .copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(Fs::parse(&img).err(), Some(Error::OutOfBounds));
    }

    /// **A full directory is an archive, not an error**: exactly [`MAXIMUM_FILES`] entries write,
    /// parse, and read back by name, the last one included. With `too_many_files_is_refused` below
    /// it pins the ceiling from both sides, so a `DIRECTORY_BLOCKS` change that miscounts fails
    /// here.
    #[test]
    fn exactly_maximum_files_is_written_and_every_entry_reads_back() {
        let names: vec::Vec<std::string::String> =
            (0..MAXIMUM_FILES).map(|i| std::format!("f{i}")).collect();
        let files: vec::Vec<(&str, &[u8])> =
            names.iter().map(|n| (n.as_str(), n.as_bytes())).collect();
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();
        let fs = Fs::parse(&img).unwrap();
        assert_eq!(fs.len(), MAXIMUM_FILES);
        for n in &names {
            assert_eq!(fs.read(n), Some(n.as_bytes()), "{n} did not read back");
        }
    }

    #[test]
    fn too_many_files_is_refused() {
        let data: &[u8] = b"x";
        let files: vec::Vec<(&str, &[u8])> = (0..MAXIMUM_FILES + 1).map(|_| ("f", data)).collect();
        let mut img = vec![0u8; image_size(&files) + BLOCK];
        assert_eq!(
            write_image(&files, &mut img).err(),
            Some(Error::TooManyFiles)
        );
    }

    /// **A 25-byte name fits, and one byte more than the limit is refused.** The limit exists to
    /// bound a name, so the test walks its two edges: a name of the longest length the format
    /// needs to carry, then every one of the 32 bytes, which has no NUL terminator, the case
    /// `name_str` must handle. One byte past 32 is an error rather than a truncation that would
    /// merge two names.
    #[test]
    fn a_name_is_bounded_by_maximum_name_bytes_and_a_longer_one_is_refused() {
        let data: &[u8] = b"y";
        let settled = "abcdefghijklmnopqrstuvwxy";
        assert_eq!(settled.len(), 25, "a settled program name");
        assert!(settled.len() <= MAXIMUM_NAME_BYTES);

        let full = "x".repeat(MAXIMUM_NAME_BYTES);
        let files: [(&str, &[u8]); 2] = [(settled, data), (full.as_str(), data)];
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();
        let fs = Fs::parse(&img).unwrap();
        assert_eq!(fs.read(settled), Some(data));
        assert_eq!(fs.read(&full), Some(data));

        let over = "x".repeat(MAXIMUM_NAME_BYTES + 1);
        let files: [(&str, &[u8]); 1] = [(over.as_str(), data)];
        let mut img = vec![0u8; image_size(&files)];
        assert_eq!(
            write_image(&files, &mut img).err(),
            Some(Error::NameTooLong)
        );
    }

    /// **A name with a NUL in it is refused, not stored and then unfindable**, the regression for
    /// what `fuzz/fuzz_targets/nifefs_roundtrip` found. The empty name stays legal: it is
    /// representable (an all-NUL name field) and reads back as itself.
    #[test]
    fn a_name_with_a_nul_in_it_is_refused() {
        let data: &[u8] = b"z";
        for name in ["\0", "a\0b", "init\0", "\0\0"] {
            let files: [(&str, &[u8]); 1] = [(name, data)];
            let mut img = vec![0u8; image_size(&files)];
            assert_eq!(
                write_image(&files, &mut img).err(),
                Some(Error::NameHasNul),
                "{name:?} cannot be stored, so it must not be accepted"
            );
        }

        let files: [(&str, &[u8]); 1] = [("", data)];
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();
        assert_eq!(Fs::parse(&img).unwrap().read(""), Some(data));
    }

    /// **An output buffer shorter than the image is refused, and left byte for byte unchanged.**
    /// The writer once checked the size as it wrote, so a short buffer came back with the magic,
    /// the count and part of the directory in it: a half-written image at the caller, which is
    /// worse than an error. The empty buffer is the case that cannot even hold the header.
    #[test]
    fn an_output_shorter_than_the_image_is_refused_and_left_unchanged() {
        let files: [(&str, &[u8]); 1] = [("motd", b"hi")];
        let needed = image_size(&files);

        let mut empty: [u8; 0] = [];
        assert_eq!(
            write_image(&files, &mut empty).err(),
            Some(Error::OutOfBounds)
        );

        let mut short = vec![0x5au8; needed - 1];
        assert_eq!(
            write_image(&files, &mut short).err(),
            Some(Error::OutOfBounds)
        );
        assert!(
            short.iter().all(|&b| b == 0x5a),
            "a refused write left bytes behind"
        );
    }

    /// **The length field holds 4,294,967,295 bytes, and 4 GiB is one byte more.** The mutation gate
    /// caps the address space of each test process, so no test here holds a slice that long: this
    /// one pins the boundary on [`check_entry`], which the writer calls for every file. The name
    /// tests above go red when the writer stops calling it.
    #[test]
    fn a_file_length_fits_u32_at_its_boundary_and_one_more_is_refused() {
        assert_eq!(stored_file_length(u32::MAX as usize), Ok(u32::MAX));
        assert_eq!(check_entry("big", u32::MAX as usize), Ok(()));
        if let Some(over) = (u32::MAX as usize).checked_add(1) {
            assert_eq!(check_entry("big", over), Err(Error::FileTooLong));
        }
    }

    /// **A block count whose byte size overflows `usize` saturates instead of wrapping.** This pins
    /// the boundary on [`image_size_bytes`], since no test on a 64-bit host can hold a slice large
    /// enough to reach it through [`image_size`]; `image_size` calls the helper for every image.
    #[test]
    fn a_size_in_bytes_that_overflows_a_usize_saturates() {
        assert_eq!(image_size_bytes(usize::MAX / BLOCK + 1), usize::MAX);
        assert_eq!(
            image_size_bytes(usize::MAX / BLOCK),
            (usize::MAX / BLOCK) * BLOCK
        );
    }

    /// **On a 32-bit target, an image whose bytes do not fit in `usize` saturates and a short output
    /// is refused before it is written.** Sixteen entries sharing one 256 MiB slice need
    /// 4,294,974,464 bytes, which wrapped to 7,168 in a 32-bit `usize`; the size guard then passed a
    /// directory-sized output and wrote over it. `image_size` now returns `usize::MAX`, so
    /// `write_image` returns [`Error::OutOfBounds`] and leaves `out` unchanged.
    #[cfg(target_pointer_width = "32")]
    #[test]
    fn a_size_that_wraps_a_32_bit_usize_saturates_and_a_short_output_is_refused() {
        let shared = vec![0u8; 256 * 1024 * 1024];
        let files: [(&str, &[u8]); 16] = [("f", shared.as_slice()); 16];
        assert_eq!(image_size(&files), usize::MAX);
        // 8,192 entries of 524,288 blocks each: the block count itself passes `u32::MAX`.
        let many = vec![("f", shared.as_slice()); 8192];
        assert_eq!(image_size(&many), usize::MAX);

        let mut out = vec![0x5au8; DIRECTORY_BLOCKS * BLOCK];
        assert_eq!(
            write_image(&files, &mut out).err(),
            Some(Error::OutOfBounds)
        );
        assert!(
            out.iter().all(|&b| b == 0x5a),
            "a refused write left bytes behind"
        );
    }

    /// Every refusal is one lower-case sentence with no closing period, so a caller can put it
    /// after a colon, and every one stands as a `core::error::Error` without allocating.
    #[test]
    fn every_error_speaks_in_one_sentence() {
        let cases = [
            (Error::BadMagic, "it does not start with the archive magic"),
            (
                Error::TooManyFiles,
                "its directory claims more entries than an archive holds",
            ),
            (
                Error::NameTooLong,
                "an entry name is longer than the format allows",
            ),
            (Error::NameHasNul, "an entry name contains a NUL byte"),
            (
                Error::OutOfBounds,
                "an entry's data runs past the end of the image",
            ),
            (Error::Truncated, "the image is shorter than the directory"),
            (
                Error::FileTooLong,
                "a file is longer than the format allows",
            ),
        ];
        for (error, words) in cases {
            let shown = std::format!("{error}");
            assert_eq!(shown, words);
            assert!(!shown.ends_with('.'), "{shown:?} ends in a period");
            let _: &dyn core::error::Error = &error;
        }
    }

    /// **`MAXIMUM_FILES` costs no stack, and this is what keeps it that way.** `Fs` is a stack
    /// local on a boot path; when it held a `[Entry; MAXIMUM_FILES]`, raising the limit overflowed
    /// a four-page stack. Reintroducing the array would make this test fail rather than make a
    /// boot fault on a guard page.
    #[test]
    fn fs_does_not_grow_with_maximum_files() {
        assert_eq!(
            core::mem::size_of::<Fs>(),
            core::mem::size_of::<&[u8]>() + core::mem::size_of::<usize>(),
            "Fs is a borrowed image and a count, nothing per-entry"
        );
        assert_eq!(core::mem::size_of::<Entry>(), ENTRY_BYTES);
    }

    /// Exactly [`MAXIMUM_FILES`] files write and parse back, so the directory's last entry (offset
    /// `12 + (MAXIMUM_FILES - 1) * 40`) is honored, not silently past the header's reach.
    #[test]
    fn a_full_directory_round_trips() {
        let data: &[u8] = b"z";
        let names: vec::Vec<std::string::String> =
            (0..MAXIMUM_FILES).map(|i| std::format!("f{i}")).collect();
        let files: vec::Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), data)).collect();
        let mut img = vec![0u8; image_size(&files)];
        write_image(&files, &mut img).unwrap();
        let fs = Fs::parse(&img).unwrap();
        assert_eq!(fs.len(), MAXIMUM_FILES);
        assert_eq!(fs.read(&names[MAXIMUM_FILES - 1]), Some(data));
    }

    /// **A directory that spills past one block round-trips, every file with distinct contents.**
    /// `a_full_directory_round_trips` above proves the capacity boundary but writes identical bytes
    /// to every file, so a directory that mixed up `start_block`s would still read the same byte
    /// back and pass. This one gives every file its own contents and name and checks each reads
    /// back byte-for-byte, the integrity guard for the multi-block directory. Twenty files, each
    /// longer than a name, so a shifted or truncated directory could not accidentally match.
    #[test]
    fn a_directory_spanning_two_blocks_round_trips() {
        let bodies: vec::Vec<vec::Vec<u8>> = (0..20u8)
            .map(|i| vec![i; (BLOCK + i as usize) % (2 * BLOCK) + 1])
            .collect();
        let names: vec::Vec<vec::Vec<u8>> = (0..20u8)
            .map(|i| std::format!("file{i}").into_bytes())
            .collect();
        let files: vec::Vec<(&str, &[u8])> = (0..20)
            .map(|i| {
                (
                    core::str::from_utf8(&names[i]).unwrap(),
                    bodies[i].as_slice(),
                )
            })
            .collect();
        assert!(
            files.len() > ENTRIES_IN_FIRST_BLOCK,
            "test must exceed one block"
        );

        let mut img = vec![0u8; image_size(&files)];
        let n = write_image(&files, &mut img).expect("write");
        assert_eq!(n, img.len());

        let fs = Fs::parse(&img).expect("parse");
        assert_eq!(fs.len(), 20);
        for (i, body) in bodies.iter().enumerate() {
            let name = core::str::from_utf8(&names[i]).unwrap();
            assert_eq!(
                fs.read(name),
                Some(body.as_slice()),
                "file {name} mismatched"
            );
        }
    }

    /// A name that is not valid UTF-8 is a name the directory holds and `read(&str)` cannot
    /// address: the reader hands back `None` rather than a lossy guess.
    #[test]
    fn a_name_that_is_not_utf8_reads_back_as_none() {
        let mut img = vec![0u8; (DIRECTORY_BLOCKS + 1) * BLOCK];
        img[0..8].copy_from_slice(&MAGIC);
        img[8..12].copy_from_slice(&1u32.to_le_bytes());
        let off = HEADER_BYTES;
        img[off] = 0xff; // not valid UTF-8, terminated by the padding
        img[off + MAXIMUM_NAME_BYTES..off + MAXIMUM_NAME_BYTES + 4]
            .copy_from_slice(&(DIRECTORY_BLOCKS as u32).to_le_bytes());
        img[off + MAXIMUM_NAME_BYTES + 4..off + MAXIMUM_NAME_BYTES + 8]
            .copy_from_slice(&1u32.to_le_bytes());

        let fs = Fs::parse(&img).unwrap();
        let entry = fs.entries().next().unwrap();
        assert_eq!(entry.name_str(), None);
        assert!(!entry.is_named("anything"));
        assert_eq!(fs.read("anything"), None);
    }
}

/// Machine-checked proofs.
///
/// A kernel parses this crate's images as an initial ramdisk, so the parser sits in the trusted
/// computing base (TCB) on bytes an attacker can supply. A whole-parse proof did not converge, so
/// two harnesses carry the weight: the validation-implies-safe-read arithmetic for every entry
/// value and image length, and the truncation guard for an image one byte shorter than the span.
/// Whole-parse totality and `name_str` are deliberately not proved; the crate's own
/// `docs/format.md` says why.
#[cfg(kani)]
mod verification {
    use super::*;

    /// Falsification: replayable `falsifications/verification.the_validation_implies_reads_slice_is_in_bounds.patch`
    /// **Parse's validation is sufficient for `read`: proved on the function both of them call.**
    /// For any `start_block`, `len` and image length, an accepted entry yields
    /// `start <= end <= image_len`, so `read`'s indexing cannot panic. It calls
    /// [`Fs::entry_bounds`] rather than restating it: a harness that re-implements the code instead
    /// of calling it proves nothing about the code. The two equalities are the format: an entry
    /// names an absolute block of [`BLOCK`] bytes.
    #[kani::proof]
    fn the_validation_implies_reads_slice_is_in_bounds() {
        let start_block: u32 = kani::any();
        let len: u32 = kani::any();
        let image_len: usize = kani::any();

        let Ok((start, end)) = Fs::entry_bounds(image_len, start_block, len) else {
            return; // refused, and `parse` refuses exactly here
        };
        assert!(start <= end);
        assert!(end <= image_len, "read could index past the image");
        assert_eq!(
            start,
            start_block as usize * BLOCK,
            "an entry begins at its own block"
        );
        assert_eq!(
            end - start,
            len as usize,
            "an entry spans exactly its own length"
        );
    }

    /// Falsification: replayable `falsifications/verification.a_short_image_is_refused_not_indexed.patch`
    /// **An image one byte shorter than the directory span is `Truncated`, never indexed**: the
    /// harness uses an array of `DIRECTORY_BLOCKS * BLOCK - 1` bytes with symbolic contents, so
    /// parse refuses that one length at the length check, which keeps the entry reads (up to
    /// [`HEADER_BYTES`] + [`MAXIMUM_FILES`] * [`ENTRY_BYTES`], inside [`DIRECTORY_BLOCKS`]) in
    /// bounds.
    ///
    /// `#[kani::unwind(9)]` lets a weakened guard reach a verdict and removes no path on the
    /// correct tree; 9 lets the 8-byte magic compare finish.
    ///
    /// One record per harness, and the weakened guard is the record: a magic-before-length
    /// reordering still goes red under this bound (1.1 s) and is the cheaper replay if one is
    /// needed.
    #[kani::proof]
    #[kani::unwind(9)]
    fn a_short_image_is_refused_not_indexed() {
        const SHORT: usize = DIRECTORY_BLOCKS * BLOCK - 1;
        let image: [u8; SHORT] = kani::any();
        assert_eq!(Fs::parse(&image).err(), Some(Error::Truncated));
    }
}
