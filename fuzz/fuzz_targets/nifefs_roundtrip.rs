//! Fuzz the nifefs archive **round trip**: build an image, parse it back, read every file.
//!
//! The two proofs cover the bound arithmetic and the short-image guard, while a whole-parse
//! totality proof did not converge, so the two proofs do not show `Fs::parse` is panic-free over
//! every image. Neither says anything about the writer and the reader agreeing. **The property:**
//! for any set of (name, contents) the writer accepts, the image parses, holds exactly that many
//! files, and every name reads back byte-identical. A failure here is quiet data loss: a name the
//! writer truncated, an entry the directory lost, or a read that returns another file's bytes. The
//! input is a structured file set (`arbitrary`), because byte mutation would spend the budget on
//! images the writer never writes.

#![no_main]

use libfuzzer_sys::fuzz_target;
use nifefs::{Fs, MAXIMUM_FILES, MAXIMUM_NAME_BYTES, image_size, write_image};

fuzz_target!(|files: Vec<(String, Vec<u8>)>| {
    // The writer's own limits, applied here so the target explores the accepted region rather than
    // re-testing the two rejections (`TooManyFiles`, `NameTooLong`) that the crate's unit tests
    // already pin by example. The interesting inputs are the ones that are *legal*, including the
    // awkward legal ones: an empty name, a zero-byte file, a name that is exactly
    // MAXIMUM_NAME_BYTES.
    if files.len() > MAXIMUM_FILES {
        return;
    }
    if files
        .iter()
        .any(|(name, _)| name.len() > MAXIMUM_NAME_BYTES)
    {
        return;
    }
    // The writer refuses these, and a name with a NUL (null) in it is unrepresentable, because the
    // padding is NUL and every reader stops at the first one. Filtered here rather than asserted
    // on, because the crate's own host tests pin the rejection by example and re-proving it here
    // would spend the budget on a settled question.
    if files.iter().any(|(name, _)| name.as_bytes().contains(&0)) {
        return;
    }
    // A cap on total bytes, so the fuzzer spends its time on structure rather than on memcpy. Four
    // megabytes is far past any image this crate packs.
    if files.iter().map(|(_, data)| data.len()).sum::<usize>() > 4 << 20 {
        return;
    }

    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, data)| (name.as_str(), data.as_slice()))
        .collect();

    let mut image = vec![0u8; image_size(&borrowed)];
    let written = write_image(&borrowed, &mut image).expect("the limits above are the writer's");

    // `image_size` is what a caller allocates from, so a writer that reports having written more
    // than that sized buffer would have overrun a real caller's allocation.
    assert!(
        written <= image.len(),
        "write_image wrote {written} into a buffer image_size said needed {}",
        image.len()
    );

    let fs = Fs::parse(&image).expect("an image this crate just wrote must parse");
    assert_eq!(fs.len(), files.len(), "the directory lost or gained a file");

    // Every name reads back its own bytes. Duplicate names are legal input and the writer does not
    // reject them, so the assertion is over the *first* entry with each name, which is what `read`
    // returns; comparing against the last would be asserting a policy nothing states.
    for (name, data) in &files {
        let first = files
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, d)| d.as_slice())
            .unwrap();
        match fs.read(name) {
            Some(got) => assert_eq!(got, first, "{name:?} did not read back what was written"),
            None => panic!("{name:?} was written and cannot be read back"),
        }
        let _ = data;
    }

    // The directory iterator must agree with the header count, and every entry's name must be one
    // that was asked for. An entry naming something nobody wrote is a directory that has invented a
    // file, which is how a truncation bug looks from the reader's side.
    assert_eq!(fs.entries().count(), files.len());
    for entry in fs.entries() {
        assert!(
            files.iter().any(|(name, _)| entry.is_named(name)),
            "the directory holds a name nothing wrote"
        );
    }
});
