use weavon_archive::zip::ArchiveWriter;

pub(crate) fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ArchiveWriter::new();
    for (name, bytes) in entries {
        archive.write_deflated(name, bytes).expect("the entry fits");
    }
    archive.finish().expect("the archive ends")
}

pub(crate) fn with_unix_mode(zip: Vec<u8>, name: &str, mode: u16) -> Vec<u8> {
    with_attributes(zip, name, u32::from(mode) << 16)
}

pub(crate) fn with_attributes(mut zip: Vec<u8>, name: &str, attributes: u32) -> Vec<u8> {
    const HEADER: usize = 46;
    const UNIX: u8 = 3;
    let len = [name.len() as u8, 0];
    let is_header = |at: &usize| {
        let header = &zip[*at..];
        header.starts_with(b"PK\x01\x02")
            && header[28..30] == len
            && header[HEADER..].starts_with(name.as_bytes())
    };
    let at = (0..zip.len() - HEADER).find(is_header);
    let at = at.expect("the archive has the entry");
    zip[at + 5] = UNIX;
    zip[at + 38..at + 42].copy_from_slice(&attributes.to_le_bytes());
    zip
}

pub(crate) fn without_last_name(zip: Vec<u8>) -> Vec<u8> {
    const END: usize = 22;
    const NAME: usize = 46;
    let end = zip.len() - END;
    let header = end - NAME - 1;
    let offset = |at: usize| u32::from_le_bytes(zip[at..at + 4].try_into().expect("4 bytes"));
    let local = offset(header + 42) as usize;
    let start = offset(end + 16) as usize;
    let mut out = zip[..local + 30].to_vec();
    out[local + 26] = 0;
    out.extend(&zip[local + 31..header + NAME]);
    let header = header - 1;
    out[header + 28] = 0;
    out.extend(&zip[end..]);
    let end = out.len() - END;
    let size = (end - (start - 1)) as u32;
    out[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
    out[end + 16..end + 20].copy_from_slice(&(start as u32 - 1).to_le_bytes());
    out
}

/// Moves each size and offset of the central directory and of its end record to
/// the ZIP64 fields (APPNOTE 4.3.14, 4.3.15, and 4.5.3). `zip` has no archive
/// comment.
pub(crate) fn zip64(zip: &[u8]) -> Vec<u8> {
    const END: usize = 22;
    const HEADER: usize = 46;
    const WIDE: [u8; 4] = [0xFF; 4];
    let u16_at = |at: usize| usize::from(u16::from_le_bytes([zip[at], zip[at + 1]]));
    let wide_at = |at: usize| [&zip[at..at + 4], &[0; 4]].concat();
    let end = zip.len() - END;
    let count = u16_at(end + 10);
    let start = u32::from_le_bytes(zip[end + 16..end + 20].try_into().expect("4 bytes")) as usize;
    let mut directory = Vec::new();
    let mut at = start;
    for _ in 0..count {
        let name_end = at + HEADER + u16_at(at + 28);
        let extra_end = name_end + u16_at(at + 30);
        let next = extra_end + u16_at(at + 32);
        let extra = [wide_at(at + 24), wide_at(at + 20), wide_at(at + 42)].concat();
        let mut header = zip[at..name_end].to_vec();
        header[20..24].copy_from_slice(&WIDE);
        header[24..28].copy_from_slice(&WIDE);
        header[42..46].copy_from_slice(&WIDE);
        let extra_len = (extra_end - name_end + 4 + extra.len()) as u16;
        header[30..32].copy_from_slice(&extra_len.to_le_bytes());
        directory.extend(header);
        directory.extend([1, 0, extra.len() as u8, 0]);
        directory.extend(extra);
        directory.extend(&zip[name_end..next]);
        at = next;
    }
    let count = (count as u64).to_le_bytes();
    let mut out = [&zip[..start], &directory].concat();
    let record = out.len() as u64;
    out.extend(b"PK\x06\x06");
    out.extend(44u64.to_le_bytes());
    out.extend([45, 0, 45, 0]);
    out.extend([0; 8]);
    out.extend([count, count].concat());
    out.extend((directory.len() as u64).to_le_bytes());
    out.extend((start as u64).to_le_bytes());
    out.extend(b"PK\x06\x07\0\0\0\0");
    out.extend(record.to_le_bytes());
    out.extend(1u32.to_le_bytes());
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend([0xFF; 12]);
    out.extend([0; 2]);
    out
}

pub(crate) const FILE: u8 = b'0';
pub(crate) const FOLDER: u8 = b'5';
pub(crate) const PAX: u8 = b'x';
pub(crate) const GLOBAL_PAX: u8 = b'g';
/// The next entry has the path in the data of this one.
pub(crate) const GNU_LONG_NAME: u8 = b'L';

pub(crate) fn tar_entry(kind: u8, path: &str, size: usize, bytes: &[u8]) -> Vec<u8> {
    let mut header = [0; 512];
    header[..path.len()].copy_from_slice(path.as_bytes());
    header[124..135].copy_from_slice(format!("{size:011o}").as_bytes());
    header[148..156].fill(b' ');
    header[156] = kind;
    header[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = header.iter().map(|&byte| u32::from(byte)).sum();
    header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    let mut entry = header.to_vec();
    entry.extend(bytes);
    entry.resize(entry.len().next_multiple_of(512), 0);
    entry
}

/// Changes the bytes at `at` in the header of a tar entry, and the checksum.
pub(crate) fn with_header(mut entry: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    entry[at..at + bytes.len()].copy_from_slice(bytes);
    entry[148..156].fill(b' ');
    let sum: u32 = entry[..512].iter().map(|&byte| u32::from(byte)).sum();
    entry[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    entry
}

/// A tar entry with one pax record, `LENGTH KEY=VALUE` and a line end.
/// `LENGTH` counts the whole record.
pub(crate) fn pax(kind: u8, record: &str) -> Vec<u8> {
    raw_pax(kind, record.as_bytes())
}

pub(crate) fn raw_pax(kind: u8, record: &[u8]) -> Vec<u8> {
    let mut len = record.len();
    while len != record.len() + len.to_string().len() + 2 {
        len = record.len() + len.to_string().len() + 2;
    }
    let record = [len.to_string().as_bytes(), b" ", record, b"\n"].concat();
    tar_entry(kind, "pax", record.len(), &record)
}

pub(crate) fn tar(files: &[(&str, &[u8])], more: &[Vec<u8>]) -> Vec<u8> {
    let files = files
        .iter()
        .map(|(path, bytes)| tar_entry(FILE, path, bytes.len(), bytes));
    let end = vec![0; 1_024];
    files
        .chain(more.iter().cloned())
        .chain([end])
        .flatten()
        .collect()
}

pub(crate) fn gzip(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write as _;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(bytes).expect("the data fits");
    encoder.finish().expect("the data ends")
}
