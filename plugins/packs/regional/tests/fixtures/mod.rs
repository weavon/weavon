#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(
    clippy::cast_possible_truncation,
    reason = "a fixture is smaller than each field of its format"
)]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]

pub(crate) mod damage;
pub(crate) mod hwp;
pub(crate) mod jtd;
pub(crate) mod ofd;
pub(crate) mod summary;

const SECTOR: usize = 512;
const MINI_SECTOR: usize = 64;
/// The size of the smallest stream that is not in the mini stream.
const MIN_STREAM: usize = 4096;
const FREE: u32 = 0xFFFF_FFFF;
const END: u32 = 0xFFFF_FFFE;
const FAT_SECTOR: u32 = 0xFFFF_FFFD;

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

#[derive(Default)]
struct Node {
    name: Vec<u8>,
    kind: u8,
    data: Vec<u8>,
    children: Vec<usize>,
}

const STORAGE: u8 = 1;
const STREAM: u8 = 2;
const ROOT: u8 = 5;

fn nodes(streams: &[(&str, Vec<u8>)]) -> Vec<Node> {
    let mut nodes = vec![Node {
        name: utf16("Root Entry"),
        kind: ROOT,
        ..Node::default()
    }];
    for (path, data) in streams {
        let (parent, name) = match path.split_once('/') {
            None => (0, *path),
            Some((storage, name)) => {
                let storage = utf16(storage);
                let found = nodes.iter().position(|node| node.name == storage);
                let parent = found.unwrap_or_else(|| {
                    nodes.push(Node {
                        name: storage,
                        kind: STORAGE,
                        ..Node::default()
                    });
                    let number = nodes.len() - 1;
                    nodes[0].children.push(number);
                    number
                });
                (parent, name)
            }
        };
        nodes.push(Node {
            name: utf16(name),
            kind: STREAM,
            data: data.clone(),
            children: Vec::new(),
        });
        let number = nodes.len() - 1;
        nodes[parent].children.push(number);
    }
    // The directory orders sibling names by their length first.
    let keys: Vec<(usize, Vec<u8>)> = nodes
        .iter()
        .map(|node| (node.name.len(), node.name.to_ascii_uppercase()))
        .collect();
    for node in &mut nodes {
        node.children.sort_by_key(|&child| keys[child].clone());
    }
    nodes
}

fn push_chain(table: &mut Vec<u32>, len: usize) -> u32 {
    if len == 0 {
        return END;
    }
    let first = table.len() as u32;
    table.extend((1..len as u32).map(|next| first + next));
    table.push(END);
    first
}

fn push_padded(out: &mut Vec<u8>, data: &[u8], sector: usize) {
    out.extend_from_slice(data);
    out.resize(out.len().next_multiple_of(sector), 0);
}

/// A compound file (MS-CFB). The path `Storage/Stream` puts a stream in a
/// storage.
pub(crate) fn cfb(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let nodes = nodes(streams);
    let mut starts = vec![END; nodes.len()];
    let (mut mini_fat, mut mini) = (Vec::new(), Vec::new());
    for (node, start) in nodes.iter().zip(&mut starts) {
        if node.kind == STREAM && node.data.len() < MIN_STREAM {
            *start = push_chain(&mut mini_fat, node.data.len().div_ceil(MINI_SECTOR));
            push_padded(&mut mini, &node.data, MINI_SECTOR);
        }
    }
    let mini_fat = le32(&mini_fat);
    let directory_len = (nodes.len() * 128).div_ceil(SECTOR);
    let large = || {
        nodes
            .iter()
            .enumerate()
            .filter(|(_, node)| node.data.len() >= MIN_STREAM)
    };
    let data_len: usize = [mini_fat.len(), mini.len()]
        .into_iter()
        .chain(large().map(|(_, node)| node.data.len()))
        .map(|len| len.div_ceil(SECTOR))
        .sum();
    let fat_len = (1..)
        .find(|len| len * SECTOR / 4 >= len + directory_len + data_len)
        .unwrap_or_default();
    assert!(fat_len <= 109, "the fixture writer has no DIFAT");

    let mut fat = vec![FAT_SECTOR; fat_len];
    let directory_start = push_chain(&mut fat, directory_len);
    let mini_fat_sectors = mini_fat.len().div_ceil(SECTOR);
    let mini_fat_start = push_chain(&mut fat, mini_fat_sectors);
    starts[0] = push_chain(&mut fat, mini.len().div_ceil(SECTOR));
    let mut data = Vec::new();
    data.extend(&mini_fat);
    data.resize(mini_fat_sectors * SECTOR, 0xFF);
    push_padded(&mut data, &mini, SECTOR);
    for (number, node) in large() {
        starts[number] = push_chain(&mut fat, node.data.len().div_ceil(SECTOR));
        push_padded(&mut data, &node.data, SECTOR);
    }
    fat.resize(fat_len * SECTOR / 4, FREE);

    let mut siblings = vec![FREE; nodes.len()];
    for node in &nodes {
        for pair in node.children.windows(2) {
            siblings[pair[0]] = pair[1] as u32;
        }
    }
    let mut directory = Vec::new();
    for (number, node) in nodes.iter().enumerate() {
        let child = node.children.first().map_or(FREE, |&child| child as u32);
        let len = if number == 0 {
            mini.len()
        } else {
            node.data.len()
        };
        let mut entry = node.name.clone();
        entry.resize(64, 0);
        entry.extend(le16(&[node.name.len() as u16 + 2]));
        entry.extend([node.kind, 1]);
        entry.extend(le32(&[FREE, siblings[number], child]));
        entry.resize(116, 0);
        entry.extend(le32(&[starts[number], len as u32, 0]));
        directory.extend(entry);
    }
    while directory.len() < directory_len * SECTOR {
        let mut entry = vec![0; 68];
        entry.extend(le32(&[FREE; 3]));
        entry.resize(128, 0);
        directory.extend(entry);
    }

    let mut file = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    file.extend_from_slice(&[0; 16]);
    file.extend(le16(&[0x003E, 3, 0xFFFE, 9, 6, 0, 0, 0]));
    file.extend(le32(&[0, fat_len as u32, directory_start, 0]));
    file.extend(le32(&[
        MIN_STREAM as u32,
        mini_fat_start,
        mini_fat_sectors as u32,
        END,
        0,
    ]));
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

/// A compound file of version 4, which has sectors of 4,096 bytes. It has no stream.
pub(crate) fn cfb_with_large_sectors() -> Vec<u8> {
    const SECTOR: usize = 4096;
    let mut file = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    file.resize(24, 0);
    file.extend(le16(&[0x003E, 4, 0xFFFE, 12, 6, 0, 0, 0]));
    file.extend(le32(&[1, 1, 1, 0, MIN_STREAM as u32, END, 0, END, 0, 0]));
    file.extend([0xFF; 108 * 4]);
    file.resize(SECTOR, 0);
    file.extend(le32(&[FAT_SECTOR, END]));
    file.resize(2 * SECTOR, 0xFF);
    file.extend(utf16("Root Entry"));
    file.resize(2 * SECTOR + 64, 0);
    file.extend([22, 0, ROOT, 1]);
    file.extend(le32(&[FREE; 3]));
    file.resize(2 * SECTOR + 116, 0);
    file.extend(le32(&[END, 0, 0]));
    while file.len() < 3 * SECTOR {
        file.extend([0; 68]);
        file.extend(le32(&[FREE; 3]));
        file.resize(file.len().next_multiple_of(128), 0);
    }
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

pub(crate) fn share_stream(file: &mut [u8], name: &str) {
    const ENTRY: usize = 128;
    const PLACE: std::ops::Range<usize> = 116..ENTRY;
    let name = utf16(name);
    let entries = file.as_chunks_mut::<ENTRY>().0.iter_mut();
    let mut entries = entries.filter(|entry| entry.starts_with(&name));
    let first = entries.next().expect("the file has the stream");
    let place = first[PLACE].to_vec();
    for entry in entries {
        entry[PLACE].copy_from_slice(&place);
    }
}

pub(crate) enum Property<'a> {
    Bytes(&'a [u8]),
    Utf16(&'a str),
    Time(u64),
    Codepage(u16),
}

pub(crate) const CREATED: u64 = 133_541_226_000_000_000;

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
