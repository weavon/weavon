//! Classic ZIP with stored entries. The DOS date is 1980-01-01 at midnight.

use std::sync::LazyLock;

use super::EmitError;

fn crc32(bytes: &[u8]) -> u32 {
    static TABLE: LazyLock<[u32; 256]> = LazyLock::new(|| {
        std::array::from_fn(|index| {
            let mut word = index as u32;
            for _ in 0..8 {
                word = (word >> 1) ^ if word & 1 != 0 { 0xedb8_8320 } else { 0 };
            }
            word
        })
    });
    let mut crc = u32::MAX;
    for &byte in bytes {
        let index = usize::from(crc as u8 ^ byte);
        if let Some(word) = TABLE.get(index) {
            crc = (crc >> 8) ^ word;
        }
    }
    !crc
}

fn size(value: usize) -> Result<u32, EmitError> {
    u32::try_from(value)
        .ok()
        .filter(|n| *n != u32::MAX)
        .ok_or(EmitError::ArchiveTooLarge)
}

pub(super) fn archive<'a>(
    files: impl Iterator<Item = (&'a str, std::borrow::Cow<'a, [u8]>)>,
) -> Result<Vec<u8>, EmitError> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut count = 0_u16;
    for (name, data) in files {
        let bytes = data.as_ref();
        count = count
            .checked_add(1)
            .filter(|n| *n != u16::MAX)
            .ok_or(EmitError::ArchiveTooLarge)?;
        let offset = size(out.len())?;
        let length = size(bytes.len())?;
        let name_len = u16::try_from(name.len()).map_err(|_| EmitError::ArchiveTooLarge)?;
        let total = out
            .len()
            .saturating_add(directory.len())
            .saturating_add(bytes.len())
            .saturating_add(30 + 46 + 2 * name.len() + 22);
        size(total)?;
        out.try_reserve(30 + name.len() + bytes.len())
            .map_err(|_| EmitError::ArchiveTooLarge)?;
        directory
            .try_reserve(46 + name.len())
            .map_err(|_| EmitError::ArchiveTooLarge)?;

        let crc = crc32(bytes);
        out.extend_from_slice(b"PK\x03\x04");
        directory.extend_from_slice(b"PK\x01\x02");
        directory.extend_from_slice(&20_u16.to_le_bytes());
        for record in [&mut out, &mut directory] {
            // Version, UTF-8 flag, storage method, time, date.
            for field in [20_u16, 0x0800, 0, 0, 0x21] {
                record.extend_from_slice(&field.to_le_bytes());
            }
            for field in [crc, length, length] {
                record.extend_from_slice(&field.to_le_bytes());
            }
            record.extend_from_slice(&name_len.to_le_bytes());
            record.extend_from_slice(&0_u16.to_le_bytes());
        }
        directory.extend_from_slice(&[0; 10]);
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
    }
    let offset = size(out.len())?;
    let length = size(directory.len())?;
    out.try_reserve(directory.len() + 22)
        .map_err(|_| EmitError::ArchiveTooLarge)?;
    out.extend_from_slice(&directory);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    #[test]
    fn classic_zip_rejects_zip64_markers_and_long_names() {
        assert_eq!(size(u32::MAX as usize), Err(EmitError::ArchiveTooLarge));
        assert_eq!(size(u32::MAX as usize - 1), Ok(u32::MAX - 1));
        let name = "x".repeat(usize::from(u16::MAX) + 1);
        let bytes = Cow::Borrowed(&b""[..]);
        let files = std::iter::once((name.as_str(), bytes.clone()));
        assert_eq!(archive(files), Err(EmitError::ArchiveTooLarge));
        let files = std::iter::repeat_n(("x", bytes), usize::from(u16::MAX));
        assert_eq!(archive(files), Err(EmitError::ArchiveTooLarge));
    }
}
