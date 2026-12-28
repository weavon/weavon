#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(
    clippy::cast_possible_truncation,
    reason = "a fixture is smaller than each field of its format"
)]

pub(crate) mod damage;
pub(crate) mod doc;
pub(crate) mod ppt;
pub(crate) mod xls;

const SECTOR: usize = 512;
const FREE: u32 = 0xFFFF_FFFF;
const END: u32 = 0xFFFF_FFFE;
const FAT_SECTOR: u32 = 0xFFFF_FFFD;
/// The size of the smallest stream that is not in the mini stream. The
/// structures of each main stream are after this offset, so a test can cut
/// them and [`cfb`] adds no zero bytes.
pub(crate) const MIN_STREAM: usize = 4096;

pub(crate) fn le16(values: &[u16]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub(crate) fn le32(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub(crate) fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

pub(crate) fn cfb(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut streams: Vec<(Vec<u8>, Vec<u8>)> = streams
        .iter()
        .map(|(name, data)| {
            let mut data = data.clone();
            data.resize(data.len().max(MIN_STREAM), 0);
            (utf16(name), data)
        })
        .collect();
    // The directory orders sibling names by their length first.
    streams.sort_by_key(|(name, _)| (name.len(), name.to_ascii_uppercase()));
    let directory_len = ((streams.len() + 1) * 128).div_ceil(SECTOR);
    let data_len: usize = streams
        .iter()
        .map(|(_, data)| data.len().div_ceil(SECTOR))
        .sum();
    let fat_len = (1..)
        .find(|len| len * SECTOR / 4 >= len + directory_len + data_len)
        .unwrap_or_default();
    assert!(fat_len <= 109, "the fixture writer has no DIFAT");

    let mut fat = vec![FAT_SECTOR; fat_len];
    let mut chain = |len: usize| {
        let first = fat.len() as u32;
        fat.extend((1..len as u32).map(|next| first + next));
        fat.push(END);
        first
    };
    let directory_start = chain(directory_len);
    let mut directory = entry(&utf16("Root Entry"), 5, FREE, 1, END, 0);
    let mut data = Vec::new();
    for (number, (name, stream)) in (2..).zip(&streams) {
        let next = if data.is_empty() && streams.len() == 1 || number > streams.len() as u32 {
            FREE
        } else {
            number
        };
        let start = chain(stream.len().div_ceil(SECTOR));
        directory.extend(entry(name, 2, next, FREE, start, stream.len() as u32));
        data.extend_from_slice(stream);
        data.resize(data.len().next_multiple_of(SECTOR), 0);
    }
    while directory.len() < directory_len * SECTOR {
        directory.extend(entry(&[], 0, FREE, FREE, 0, 0));
    }
    fat.resize(fat_len * SECTOR / 4, FREE);

    let mut file = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    file.extend_from_slice(&[0; 16]);
    file.extend(le16(&[0x003E, 3, 0xFFFE, 9, 6, 0, 0, 0]));
    file.extend(le32(&[0, fat_len as u32, directory_start, 0]));
    file.extend(le32(&[MIN_STREAM as u32, END, 0, END, 0]));
    let fat_sectors = (0..109).map(|sector| {
        if sector < fat_len as u32 {
            sector
        } else {
            FREE
        }
    });
    file.extend(fat_sectors.flat_map(u32::to_le_bytes));
    file.extend(le32(&fat));
    file.extend(directory);
    file.extend(data);
    file
}

pub(crate) fn close_longest_chain(file: &mut [u8]) {
    let entry = |file: &[u8], sector: usize| {
        let at = SECTOR + sector * 4;
        u32::from_le_bytes([file[at], file[at + 1], file[at + 2], file[at + 3]])
    };
    let mut longest = (0, 0, 0);
    let mut start = 0;
    for sector in 0..(file.len() / SECTOR - 1) {
        match entry(file, sector) {
            END => {
                longest = longest.max((sector - start, start, sector));
                start = sector + 1;
            }
            FAT_SECTOR => start = sector + 1,
            _ => {}
        }
    }
    let (_, first, last) = longest;
    let at = SECTOR + last * 4;
    file[at..at + 4].copy_from_slice(&(first as u32).to_le_bytes());
}

fn entry(name: &[u8], kind: u8, right: u32, child: u32, start: u32, size: u32) -> Vec<u8> {
    let mut entry = name.to_vec();
    entry.resize(64, 0);
    let name_len = if kind == 0 { 0 } else { name.len() + 2 };
    entry.extend(le16(&[name_len as u16]));
    entry.extend([kind, 1]);
    entry.extend(le32(&[FREE, right, child]));
    entry.resize(116, 0);
    entry.extend(le32(&[start, size, 0]));
    entry
}

pub(crate) enum Property<'a> {
    Bytes(&'a [u8]),
    Utf16(&'a str),
    Time(u64),
    Codepage(u16),
}

pub(crate) fn property_set(properties: &[(u32, Property<'_>)]) -> Vec<u8> {
    let mut values = Vec::new();
    let mut entries = Vec::new();
    let first = 8 + properties.len() * 8;
    for (id, property) in properties {
        entries.extend(le32(&[*id, (first + values.len()) as u32]));
        match property {
            Property::Bytes(text) => {
                values.extend(le32(&[0x1E, text.len() as u32 + 1]));
                values.extend(*text);
                values.push(0);
            }
            Property::Utf16(text) => {
                values.extend(le32(&[0x1F, text.encode_utf16().count() as u32 + 1]));
                values.extend(utf16(text));
                values.extend([0; 2]);
            }
            Property::Time(time) => {
                values.extend(le32(&[0x40]));
                values.extend(time.to_le_bytes());
            }
            Property::Codepage(codepage) => values.extend(le32(&[2, u32::from(*codepage)])),
        }
        values.resize(values.len().next_multiple_of(4), 0);
    }
    let mut stream = le16(&[0xFFFE, 0]);
    stream.resize(24, 0);
    stream.extend(le32(&[1]));
    stream.resize(44, 0);
    stream.extend(le32(&[48]));
    stream.extend(le32(&[
        (first + values.len()) as u32,
        properties.len() as u32,
    ]));
    stream.extend(entries);
    stream.extend(values);
    stream
}

pub(crate) const SUMMARY: &str = "\u{5}SummaryInformation";
pub(crate) const DOCUMENT_SUMMARY: &str = "\u{5}DocumentSummaryInformation";
pub(crate) const CREATED: u64 = 133_541_226_000_000_000;

pub(crate) fn summary() -> (&'static str, Vec<u8>) {
    let properties = [
        (1, Property::Codepage(65_001)),
        (2, Property::Bytes("Résumé".as_bytes())),
        (4, Property::Bytes("Ann Example".as_bytes())),
        (5, Property::Bytes("red; green, blue".as_bytes())),
        (12, Property::Time(CREATED)),
    ];
    (SUMMARY, property_set(&properties))
}
