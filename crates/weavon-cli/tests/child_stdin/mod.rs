//! Writes the standard input of a child program.

use std::io::{ErrorKind, Read, Write, copy};

/// Copies `input` to `stdin`. A program can exit before it reads its input,
/// for example after an option error, so a closed pipe is not a failure.
/// Each other error stops the test.
pub(super) fn write(mut stdin: impl Write, mut input: impl Read) {
    if let Err(error) = copy(&mut input, &mut stdin) {
        assert_eq!(error.kind(), ErrorKind::BrokenPipe, "write stdin: {error}");
    }
}
