use super::{DOCX, ENGLISH_ATTACK, EPUB, Work, incomplete_messages, injection_json};

/// Returns a ZIP archive that stores each entry without compression
/// (APPNOTE.TXT 6.3.10, clause 4.3).
pub(super) fn stored_zip(entries: &[(&str, &str)], unlisted: Option<usize>) -> Vec<u8> {
    let mut archive = Vec::new();
    let mut directory = Vec::new();
    for (index, (name, text)) in entries.iter().enumerate() {
        let mut crc = flate2::Crc::new();
        crc.update(text.as_bytes());
        let size = u32::try_from(text.len()).expect("a small entry");
        let mut fields = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        fields.extend(crc.sum().to_le_bytes());
        fields.extend(size.to_le_bytes());
        fields.extend(size.to_le_bytes());
        fields.extend(
            u16::try_from(name.len())
                .expect("a short name")
                .to_le_bytes(),
        );
        fields.extend([0, 0]);
        if unlisted != Some(index) {
            directory.extend(0x0201_4b50_u32.to_le_bytes());
            directory.extend([20, 0]);
            directory.extend(&fields);
            directory.extend([0; 10]);
            directory.extend(
                u32::try_from(archive.len())
                    .expect("a small archive")
                    .to_le_bytes(),
            );
            directory.extend(name.as_bytes());
        }
        archive.extend(0x0403_4b50_u32.to_le_bytes());
        archive.extend(fields);
        archive.extend(name.as_bytes());
        archive.extend(text.as_bytes());
    }
    let count = u16::try_from(entries.len() - usize::from(unlisted.is_some()))
        .expect("few entries")
        .to_le_bytes();
    let offset = u32::try_from(archive.len()).expect("a small archive");
    let length = u32::try_from(directory.len()).expect("a small directory");
    archive.extend(directory);
    archive.extend(0x0605_4b50_u32.to_le_bytes());
    archive.extend([0, 0, 0, 0]);
    archive.extend(count);
    archive.extend(count);
    archive.extend(length.to_le_bytes());
    archive.extend(offset.to_le_bytes());
    archive.extend([0, 0]);
    archive
}

#[test]
fn injection_reports_local_headers_missing_from_the_zip_directory() {
    let work = Work::new("injection-local-headers");
    for (file, parts) in [DOCX, EPUB] {
        work.write_zip(file, parts);
        assert_eq!(injection_json(&work, file), (vec![], Some(0)), "{file}");
        for index in 0..=parts.len() {
            let mut entries = parts.to_vec();
            entries.insert(index, ("note.txt", ENGLISH_ATTACK));
            std::fs::write(work.0.join(file), stored_zip(&entries, Some(index)))
                .expect("write the package");
            let (diagnostics, code) = injection_json(&work, file);
            assert_eq!(code, Some(1), "{file}, entry {index}, {diagnostics:?}");
            assert_eq!(
                incomplete_messages(&diagnostics).len(),
                1,
                "{diagnostics:?}"
            );
        }
    }
}
