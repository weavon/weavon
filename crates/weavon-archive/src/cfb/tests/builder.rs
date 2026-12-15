use std::collections::BTreeMap;

use crate::cfb::CfbVersion;

pub(super) const FREE: u32 = 0xFFFF_FFFF;
pub(super) const END: u32 = 0xFFFF_FFFE;
pub(super) const FAT_MARK: u32 = 0xFFFF_FFFD;
const DIFAT_MARK: u32 = 0xFFFF_FFFC;
pub(super) const CREATED: u64 = 0x01D9_0000_0000_0001;
pub(super) const MODIFIED: u64 = 0x01D9_0000_0000_0002;

pub(super) enum Node {
    Stream(&'static str, Vec<u8>),
    Storage(&'static str, [u8; 16], Vec<Node>),
}

pub(super) fn stream(name: &'static str, data: impl Into<Vec<u8>>) -> Node {
    Node::Stream(name, data.into())
}

pub(super) fn storage(name: &'static str, children: Vec<Node>) -> Node {
    Node::Storage(name, [0; 16], children)
}

pub(super) struct Spec {
    pub(super) version: CfbVersion,
    pub(super) root_clsid: [u8; 16],
    pub(super) children: Vec<Node>,
    pub(super) extra_fat_sectors: usize,
}

impl Spec {
    pub(super) fn new(version: CfbVersion, children: Vec<Node>) -> Self {
        Spec {
            version,
            root_clsid: [0; 16],
            children,
            extra_fat_sectors: 0,
        }
    }
}

#[derive(Clone, Copy)]
enum Start {
    Sector(u32),
    Regular(usize),
}

struct Entry {
    name: String,
    kind: u8,
    clsid: [u8; 16],
    left: u32,
    right: u32,
    child: u32,
    start: Start,
    size: u64,
    times: (u64, u64),
}

pub(super) struct Built {
    pub(super) bytes: Vec<u8>,
    pub(super) sector_len: usize,
    pub(super) ids: BTreeMap<String, u32>,
    pub(super) fat_sectors: Vec<u32>,
    pub(super) difat_sectors: Vec<u32>,
    pub(super) directory_sectors: Vec<u32>,
    pub(super) mini_fat_sectors: Vec<u32>,
}

impl Built {
    pub(super) fn sector_offset(&self, sector: u32) -> usize {
        (sector as usize + 1) * self.sector_len
    }

    pub(super) fn put_u32(&mut self, at: usize, value: u32) {
        self.bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    pub(super) fn get_u32(&self, at: usize) -> u32 {
        u32::from_le_bytes(self.bytes[at..at + 4].try_into().unwrap())
    }

    pub(super) fn set_fat(&mut self, sector: u32, value: u32) {
        let per = self.sector_len / 4;
        let at =
            self.sector_offset(self.fat_sectors[sector as usize / per]) + sector as usize % per * 4;
        self.put_u32(at, value);
    }

    pub(super) fn fat(&self, sector: u32) -> u32 {
        let per = self.sector_len / 4;
        self.get_u32(
            self.sector_offset(self.fat_sectors[sector as usize / per]) + sector as usize % per * 4,
        )
    }

    pub(super) fn set_mini_fat(&mut self, mini: u32, value: u32) {
        let per = self.sector_len / 4;
        let at = self.sector_offset(self.mini_fat_sectors[mini as usize / per])
            + mini as usize % per * 4;
        self.put_u32(at, value);
    }

    pub(super) fn entry_offset(&self, path: &str) -> usize {
        let id = self.ids[path] as usize;
        let per = self.sector_len / 128;
        self.sector_offset(self.directory_sectors[id / per]) + id % per * 128
    }

    pub(super) fn set_entry_u32(&mut self, path: &str, field: usize, value: u32) {
        let at = self.entry_offset(path) + field;
        self.put_u32(at, value);
    }

    pub(super) fn entry_u32(&self, path: &str, field: usize) -> u32 {
        self.get_u32(self.entry_offset(path) + field)
    }
}

pub(super) const LEFT: usize = 0x44;
pub(super) const RIGHT: usize = 0x48;
pub(super) const CHILD: usize = 0x4C;
pub(super) const START: usize = 0x74;
pub(super) const SIZE: usize = 0x78;

fn utf16(name: &str) -> Vec<u16> {
    name.encode_utf16().collect()
}

/// MS-CFB orders each sibling tree by name length first, and then by the
/// uppercase names in code unit order.
fn cfb_order(a: &str, b: &str) -> std::cmp::Ordering {
    let upper = |name: &str| utf16(&name.to_uppercase());
    utf16(a)
        .len()
        .cmp(&utf16(b).len())
        .then_with(|| upper(a).cmp(&upper(b)))
}

struct Streams {
    mini: Vec<u8>,
    mini_fat: Vec<u32>,
    regular: Vec<Vec<u8>>,
}

fn add_children(
    children: &[Node],
    path: &str,
    entries: &mut Vec<Entry>,
    ids: &mut BTreeMap<String, u32>,
    streams: &mut Streams,
) -> u32 {
    let mut order: Vec<&Node> = children.iter().collect();
    order.sort_by(|a, b| cfb_order(node_name(a), node_name(b)));
    let mut sorted_ids = Vec::new();
    for node in &order {
        let id = entries.len() as u32;
        let name = node_name(node);
        let full = if path.is_empty() {
            name.to_owned()
        } else {
            format!("{path}/{name}")
        };
        ids.insert(full.clone(), id);
        sorted_ids.push(id);
        match node {
            Node::Stream(_, data) => {
                let (start, size) = place(data, streams);
                entries.push(Entry {
                    name: name.to_owned(),
                    kind: 2,
                    clsid: [0; 16],
                    left: FREE,
                    right: FREE,
                    child: FREE,
                    start,
                    size,
                    times: (0, 0),
                });
            }
            Node::Storage(_, clsid, grand) => {
                entries.push(Entry {
                    name: name.to_owned(),
                    kind: 1,
                    clsid: *clsid,
                    left: FREE,
                    right: FREE,
                    child: FREE,
                    start: Start::Sector(0),
                    size: 0,
                    times: (CREATED, MODIFIED),
                });
                let child = add_children(grand, &full, entries, ids, streams);
                entries[id as usize].child = child;
            }
        }
    }
    balance(&sorted_ids, entries)
}

fn balance(ids: &[u32], entries: &mut [Entry]) -> u32 {
    if ids.is_empty() {
        return FREE;
    }
    let middle = ids.len() / 2;
    let left = balance(&ids[..middle], entries);
    let right = balance(&ids[middle + 1..], entries);
    let entry = &mut entries[ids[middle] as usize];
    entry.left = left;
    entry.right = right;
    ids[middle]
}

fn node_name(node: &Node) -> &'static str {
    match node {
        Node::Stream(name, _) | Node::Storage(name, _, _) => name,
    }
}

fn place(data: &[u8], streams: &mut Streams) -> (Start, u64) {
    if data.is_empty() {
        return (Start::Sector(END), 0);
    }
    if data.len() < 4096 {
        let start = (streams.mini.len() / 64) as u32;
        let count = data.len().div_ceil(64);
        for index in 0..count {
            let next = if index + 1 == count {
                END
            } else {
                start + index as u32 + 1
            };
            streams.mini_fat.push(next);
        }
        streams.mini.extend_from_slice(data);
        streams
            .mini
            .resize(streams.mini.len().next_multiple_of(64), 0);
        return (Start::Sector(start), data.len() as u64);
    }
    streams.regular.push(data.to_vec());
    (Start::Regular(streams.regular.len() - 1), data.len() as u64)
}

pub(super) fn build(spec: &Spec) -> Built {
    let sector_len = match spec.version {
        CfbVersion::V3 => 512,
        CfbVersion::V4 => 4096,
    };
    let per_fat = sector_len / 4;
    let mut entries = vec![Entry {
        name: "Root Entry".to_owned(),
        kind: 5,
        clsid: spec.root_clsid,
        left: FREE,
        right: FREE,
        child: FREE,
        start: Start::Sector(END),
        size: 0,
        times: (CREATED, MODIFIED),
    }];
    let mut ids = BTreeMap::from([(String::new(), 0)]);
    let mut streams = Streams {
        mini: Vec::new(),
        mini_fat: Vec::new(),
        regular: Vec::new(),
    };
    entries[0].child = add_children(&spec.children, "", &mut entries, &mut ids, &mut streams);

    let sectors_for = |bytes: usize| bytes.div_ceil(sector_len);
    let directory_count = sectors_for(entries.len() * 128);
    let mini_fat_count = sectors_for(streams.mini_fat.len() * 4);
    let mini_count = sectors_for(streams.mini.len());
    let regular_counts: Vec<usize> = streams
        .regular
        .iter()
        .map(|data| sectors_for(data.len()))
        .collect();
    let data_count =
        directory_count + mini_fat_count + mini_count + regular_counts.iter().sum::<usize>();
    let difat_for = |fat: usize| fat.saturating_sub(109).div_ceil(per_fat - 1);
    let mut fat_count = 1;
    while fat_count * per_fat < data_count + fat_count + difat_for(fat_count) {
        fat_count += 1;
    }
    fat_count += spec.extra_fat_sectors;
    let difat_count = difat_for(fat_count);

    let mut next = 0u32;
    let mut run = |count: usize| -> Vec<u32> {
        let sectors = (next..next + count as u32).collect();
        next += count as u32;
        sectors
    };
    let fat_sectors = run(fat_count);
    let difat_sectors = run(difat_count);
    let directory_sectors = run(directory_count);
    let mini_fat_sectors = run(mini_fat_count);
    let mini_sectors = run(mini_count);
    let regular_sectors: Vec<Vec<u32>> = regular_counts.iter().map(|&count| run(count)).collect();
    let total = next as usize;

    let mut fat = vec![FREE; fat_count * per_fat];
    for &sector in &fat_sectors {
        fat[sector as usize] = FAT_MARK;
    }
    for &sector in &difat_sectors {
        fat[sector as usize] = DIFAT_MARK;
    }
    for chain in [&directory_sectors, &mini_fat_sectors, &mini_sectors]
        .into_iter()
        .chain(&regular_sectors)
    {
        for pair in chain.windows(2) {
            fat[pair[0] as usize] = pair[1];
        }
        if let Some(&last) = chain.last() {
            fat[last as usize] = END;
        }
    }
    if let Some(&first) = mini_sectors.first() {
        entries[0].start = Start::Sector(first);
        entries[0].size = streams.mini.len() as u64;
    }

    let mut sectors = vec![vec![0u8; sector_len]; total];
    let words = |sector: &mut Vec<u8>, values: &[u32]| {
        for (slot, value) in sector
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(values.iter().chain(std::iter::repeat(&FREE)))
        {
            slot.copy_from_slice(&value.to_le_bytes());
        }
    };
    for (index, &sector) in fat_sectors.iter().enumerate() {
        words(
            &mut sectors[sector as usize],
            &fat[index * per_fat..(index + 1) * per_fat],
        );
    }
    let overflow: Vec<u32> = fat_sectors.iter().skip(109).copied().collect();
    for (index, &sector) in difat_sectors.iter().enumerate() {
        let mut values: Vec<u32> = overflow
            .iter()
            .skip(index * (per_fat - 1))
            .take(per_fat - 1)
            .copied()
            .collect();
        values.resize(per_fat - 1, FREE);
        values.push(difat_sectors.get(index + 1).copied().unwrap_or(END));
        words(&mut sectors[sector as usize], &values);
    }
    let mut directory = Vec::new();
    for entry in &entries {
        let start = match entry.start {
            Start::Sector(sector) => sector,
            Start::Regular(index) => regular_sectors[index][0],
        };
        directory.extend_from_slice(&entry_bytes(entry, start));
    }
    while directory.len() < directory_count * sector_len {
        directory.extend_from_slice(&unused_entry());
    }
    fill(&mut sectors, &directory_sectors, &directory);
    for (index, &sector) in mini_fat_sectors.iter().enumerate() {
        let values: Vec<u32> = streams
            .mini_fat
            .iter()
            .skip(index * per_fat)
            .take(per_fat)
            .copied()
            .collect();
        words(&mut sectors[sector as usize], &values);
    }
    fill(&mut sectors, &mini_sectors, &streams.mini);
    for (chain, data) in regular_sectors.iter().zip(&streams.regular) {
        fill(&mut sectors, chain, data);
    }

    let mut bytes = header(
        spec.version,
        &fat_sectors,
        &difat_sectors,
        &directory_sectors,
        &mini_fat_sectors,
    );
    bytes.resize(sector_len, 0);
    for sector in sectors {
        bytes.extend_from_slice(&sector);
    }
    Built {
        bytes,
        sector_len,
        ids,
        fat_sectors,
        difat_sectors,
        directory_sectors,
        mini_fat_sectors,
    }
}

fn fill(sectors: &mut [Vec<u8>], chain: &[u32], data: &[u8]) {
    for (&sector, chunk) in chain.iter().zip(data.chunks(sectors[0].len().max(1))) {
        sectors[sector as usize][..chunk.len()].copy_from_slice(chunk);
    }
}

fn header(
    version: CfbVersion,
    fat: &[u32],
    difat: &[u32],
    directory: &[u32],
    mini_fat: &[u32],
) -> Vec<u8> {
    let mut header = Vec::with_capacity(512);
    header.extend_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
    header.extend_from_slice(&[0; 16]);
    let (major, shift): (u16, u16) = match version {
        CfbVersion::V3 => (3, 9),
        CfbVersion::V4 => (4, 12),
    };
    for value in [0x003E, major, 0xFFFE, shift, 6] {
        header.extend_from_slice(&u16::to_le_bytes(value));
    }
    header.extend_from_slice(&[0; 6]);
    let directory_count = if version == CfbVersion::V3 {
        0
    } else {
        directory.len() as u32
    };
    let first = |chain: &[u32]| chain.first().copied().unwrap_or(END);
    for value in [
        directory_count,
        fat.len() as u32,
        first(directory),
        0,
        4096,
        first(mini_fat),
        mini_fat.len() as u32,
        first(difat),
        difat.len() as u32,
    ] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    for slot in 0..109 {
        header.extend_from_slice(&fat.get(slot).copied().unwrap_or(FREE).to_le_bytes());
    }
    assert_eq!(header.len(), 512);
    header
}

fn entry_bytes(entry: &Entry, start: u32) -> [u8; 128] {
    let mut bytes = [0u8; 128];
    let name = utf16(&entry.name);
    for (slot, unit) in bytes.as_chunks_mut::<2>().0.iter_mut().zip(&name) {
        slot.copy_from_slice(&unit.to_le_bytes());
    }
    bytes[0x40..0x42].copy_from_slice(&(((name.len() + 1) * 2) as u16).to_le_bytes());
    bytes[0x42] = entry.kind;
    bytes[0x43] = 1;
    bytes[0x44..0x48].copy_from_slice(&entry.left.to_le_bytes());
    bytes[0x48..0x4C].copy_from_slice(&entry.right.to_le_bytes());
    bytes[0x4C..0x50].copy_from_slice(&entry.child.to_le_bytes());
    bytes[0x50..0x60].copy_from_slice(&entry.clsid);
    bytes[0x64..0x6C].copy_from_slice(&entry.times.0.to_le_bytes());
    bytes[0x6C..0x74].copy_from_slice(&entry.times.1.to_le_bytes());
    bytes[0x74..0x78].copy_from_slice(&start.to_le_bytes());
    bytes[0x78..0x80].copy_from_slice(&entry.size.to_le_bytes());
    bytes
}

fn unused_entry() -> [u8; 128] {
    let mut bytes = [0u8; 128];
    for field in [0x44, 0x48, 0x4C] {
        bytes[field..field + 4].copy_from_slice(&FREE.to_le_bytes());
    }
    bytes
}
