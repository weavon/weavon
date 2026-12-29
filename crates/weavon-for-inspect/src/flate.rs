//! DEFLATE and zlib, by RFC 1951 and RFC 1950.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlateError {
    Damaged,
    OverLimit,
}

pub(crate) fn inflate(input: &[u8], limit: usize) -> Result<Vec<u8>, FlateError> {
    let mut decoder = flate2::Decompress::new(false);
    let mut output = Vec::new();
    let mut buf = [0; 8192];
    loop {
        let consumed = decoder.total_in() as usize;
        let before = decoder.total_out() as usize;
        let status = decoder
            .decompress(&input[consumed..], &mut buf, flate2::FlushDecompress::None)
            .map_err(|_| FlateError::Damaged)?;
        let n = decoder.total_out() as usize - before;
        if n > limit.saturating_sub(output.len()) {
            return Err(FlateError::OverLimit);
        }
        output.extend_from_slice(&buf[..n]);
        if status == flate2::Status::StreamEnd {
            return Ok(output);
        }
        if n == 0 && consumed == decoder.total_in() as usize {
            return Err(FlateError::Damaged);
        }
    }
}

/// Expands a zlib stream to at most `limit` bytes. PDF readers accept a wrong checksum, so this
/// function does not compare it.
pub(crate) fn zlib(input: &[u8], limit: usize) -> Result<Vec<u8>, FlateError> {
    match input.split_first_chunk::<2>() {
        Some(([method, flags], body))
            if method & 0x0f == 8
                && u16::from_be_bytes([*method, *flags]) % 31 == 0
                && flags & 0x20 == 0 =>
        {
            inflate(body, limit)
        }
        _ => Err(FlateError::Damaged),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_of_the_reference_zlib_expands() {
        // zlib.compress(b"hello hello hello hello, planted\n" * 3, 9) of CPython.
        let reference = [
            0x78, 0xda, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x57, 0xc8, 0x40, 0x27, 0x75, 0x14, 0x0a,
            0x72, 0x12, 0xf3, 0x4a, 0x52, 0x53, 0xb8, 0x32, 0x28, 0x56, 0x00, 0x00, 0x0e, 0xd5,
            0x23, 0xcb,
        ];
        let text = "hello hello hello hello, planted\n".repeat(3);
        assert_eq!(zlib(&reference, 1 << 20), Ok(text.into_bytes()));
        assert_eq!(zlib(&reference, 98), Err(FlateError::OverLimit));
        for len in 0..reference.len() - 6 {
            assert!(zlib(&reference[..len], 1 << 20).is_err(), "{len}");
        }
    }

    #[test]
    fn a_stored_block_expands() {
        let stored = [1, 3, 0, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflate(&stored, 3), Ok(b"abc".to_vec()));
        assert_eq!(inflate(&stored[..7], 3), Err(FlateError::Damaged));
    }
}
