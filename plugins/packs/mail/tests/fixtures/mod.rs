//! Input builders and an output outline, shared by the unit tests of the
//! crate and the tests of the WebAssembly module. Each builder writes its
//! format from the public specification, so each test makes its own input.

#![allow(dead_code, reason = "each test crate uses a part of the builders")]
#![allow(clippy::expect_used, reason = "a failed step stops the test")]

use weavon_ast::json::{from_json, write_json};
use weavon_ast::{Block, Inline, MetaValue};

/// The subject, the people, the body and the attachment of the fixtures.
pub(crate) const SUBJECT: &str = "Quarterly report – Q3";
pub(crate) const SENDER_NAME: &str = "Alice Example";
pub(crate) const SENDER: &str = "alice@example.com";
pub(crate) const RECIPIENT_NAME: &str = "Bob Example";
pub(crate) const RECIPIENT: &str = "bob@example.org";
pub(crate) const BODY: &str = "Hello Bob,\r\n\r\nThe report is attached.\r\n";
pub(crate) const ATTACHMENT_NAME: &str = "report.csv";
pub(crate) const ATTACHMENT: &[u8] = b"quarter,total\nQ3,1200\n";

/// The outline of the output for [`msg`].
pub(crate) const MSG_OUTLINE: &str = "\
meta author: Alice Example <alice@example.com>
meta date: 2024-03-05T14:30:00Z
meta title: Quarterly report – Q3
From: Alice Example <alice@example.com>
To: Bob Example <bob@example.org>
Date: 2024-03-05T14:30:00Z
para: Hello Bob,
para: The report is attached.
h1: Attachments
row: Name | Type | Size (bytes)
row: report.csv | text/csv | 22";

/// The outline of the output for [`tnef`]. A TNEF date has no time zone,
/// and `attAttachTitle` has no media type.
pub(crate) const TNEF_OUTLINE: &str = "\
meta author: Alice Example <alice@example.com>
meta date: 2024-03-05T14:30:00
meta title: Quarterly report Q3
From: Alice Example <alice@example.com>
To: Bob Example <bob@example.org>
Date: 2024-03-05T14:30:00
para: Hello Bob,
para: The report is attached.
h1: Attachments
row: Name | Type | Size (bytes)
row: report.csv |  | 22";

/// The outline of the output for [`eml`].
pub(crate) const EML_OUTLINE: &str = "\
meta author: Alice Example <alice@example.com>
meta date: 2024-03-05T14:30:00+00:00
meta message-id: <q3@example.com>
meta title: Quarterly report – Q3
From: Alice Example <alice@example.com>
To: Bob Example <bob@example.org>
Date: 2024-03-05T14:30:00+00:00
para: Hello Bob,
para: The report is attached – see the total.
h1: Attachments
row: Name | Type | Size (bytes)
row: report.csv | text/csv | 22";

// ---------------------------------------------------------------------------
// Compound files (MS-CFB version 3)

/// One entry of a compound file.
pub(crate) enum Node {
    Stream(String, Vec<u8>),
    Storage(String, Vec<Node>),
}

pub(crate) fn stream(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Node {
    Node::Stream(name.into(), data.into())
}

pub(crate) fn storage(name: impl Into<String>, children: Vec<Node>) -> Node {
    Node::Storage(name.into(), children)
}

const FREE: u32 = 0xFFFF_FFFF;
const END: u32 = 0xFFFF_FFFE;
const FAT_SECTOR: u32 = 0xFFFF_FFFD;
const SECTOR: usize = 512;
const MINI_SECTOR: usize = 64;
const MINI_CUTOFF: usize = 4096;

struct DirEntry {
    name: String,
    kind: u8,
    left: u32,
    right: u32,
    child: u32,
    start: u32,
    size: u64,
}

/// Where the bytes of one stream go.
enum Place {
    None,
    Mini(usize),
    Regular(usize),
}

#[derive(Default)]
struct Layout {
    entries: Vec<DirEntry>,
    places: Vec<Place>,
    mini: Vec<u8>,
    mini_fat: Vec<u32>,
    regular: Vec<Vec<u8>>,
}

/// Compares sibling names as MS-CFB orders them: the length first, then
/// the uppercase names.
fn cfb_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.encode_utf16()
        .count()
        .cmp(&b.encode_utf16().count())
        .then_with(|| a.to_uppercase().cmp(&b.to_uppercase()))
}

impl Layout {
    /// Adds the children of a storage and returns the ID of the root of
    /// their tree.
    fn add(&mut self, children: &[Node]) -> u32 {
        let mut sorted: Vec<&Node> = children.iter().collect();
        sorted.sort_by(|a, b| cfb_order(node_name(a), node_name(b)));
        let mut ids = Vec::new();
        for node in sorted {
            let id = self.entries.len() as u32;
            ids.push(id);
            match node {
                Node::Stream(name, data) => {
                    let place = if data.is_empty() {
                        Place::None
                    } else if data.len() < MINI_CUTOFF {
                        let first = self.mini.len() / MINI_SECTOR;
                        let count = data.len().div_ceil(MINI_SECTOR);
                        for index in 1..=count {
                            let next = if index == count {
                                END
                            } else {
                                (first + index) as u32
                            };
                            self.mini_fat.push(next);
                        }
                        self.mini.extend_from_slice(data);
                        self.mini
                            .resize(self.mini.len().next_multiple_of(MINI_SECTOR), 0);
                        Place::Mini(first)
                    } else {
                        self.regular.push(data.clone());
                        Place::Regular(self.regular.len() - 1)
                    };
                    self.entries.push(dir_entry(name, 2, data.len() as u64));
                    self.places.push(place);
                }
                Node::Storage(name, grandchildren) => {
                    self.entries.push(dir_entry(name, 1, 0));
                    self.places.push(Place::None);
                    let child = self.add(grandchildren);
                    self.entries[id as usize].child = child;
                }
            }
        }
        self.balance(&ids)
    }

    fn balance(&mut self, ids: &[u32]) -> u32 {
        if ids.is_empty() {
            return FREE;
        }
        let middle = ids.len() / 2;
        let left = self.balance(&ids[..middle]);
        let right = self.balance(&ids[middle + 1..]);
        let entry = &mut self.entries[ids[middle] as usize];
        entry.left = left;
        entry.right = right;
        ids[middle]
    }
}

fn node_name(node: &Node) -> &str {
    match node {
        Node::Stream(name, _) | Node::Storage(name, _) => name,
    }
}

fn dir_entry(name: &str, kind: u8, size: u64) -> DirEntry {
    DirEntry {
        name: name.to_owned(),
        kind,
        left: FREE,
        right: FREE,
        child: FREE,
        start: END,
        size,
    }
}

fn words(values: &[u32], sectors: usize) -> Vec<u8> {
    let mut bytes: Vec<u8> = values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    bytes.resize(sectors * SECTOR, 0xFF);
    bytes
}

/// Writes a compound file of version 3 with the entries `children` in the
/// root storage. Streams under 4096 bytes go to the mini stream.
pub(crate) fn cfb(children: Vec<Node>) -> Vec<u8> {
    let mut layout = Layout::default();
    layout.entries.push(dir_entry("Root Entry", 5, 0));
    layout.places.push(Place::None);
    let root_child = layout.add(&children);
    layout.entries[0].child = root_child;

    let sectors_for = |len: usize| len.div_ceil(SECTOR);
    let directory_count = sectors_for(layout.entries.len() * 128);
    let mini_fat_count = sectors_for(layout.mini_fat.len() * 4);
    let mini_count = sectors_for(layout.mini.len());
    let regular_counts: Vec<usize> = layout
        .regular
        .iter()
        .map(|data| sectors_for(data.len()))
        .collect();
    let data_count =
        directory_count + mini_fat_count + mini_count + regular_counts.iter().sum::<usize>();
    let mut fat_count = 1;
    while fat_count * (SECTOR / 4) < data_count + fat_count {
        fat_count += 1;
    }
    assert!(fat_count <= 109, "the fixture writer has no DIFAT");

    let mut next = 0u32;
    let mut run = |count: usize| {
        let chain: Vec<u32> = (next..next + count as u32).collect();
        next += count as u32;
        chain
    };
    let fat_sectors = run(fat_count);
    let directory = run(directory_count);
    let mini_fat = run(mini_fat_count);
    let mini = run(mini_count);
    let regular: Vec<Vec<u32>> = regular_counts.iter().map(|&count| run(count)).collect();

    let mut fat = vec![FREE; fat_count * SECTOR / 4];
    for &sector in &fat_sectors {
        fat[sector as usize] = FAT_SECTOR;
    }
    for chain in [&directory, &mini_fat, &mini].into_iter().chain(&regular) {
        for pair in chain.windows(2) {
            fat[pair[0] as usize] = pair[1];
        }
        if let Some(&last) = chain.last() {
            fat[last as usize] = END;
        }
    }
    if let Some(&first) = mini.first() {
        layout.entries[0].start = first;
        layout.entries[0].size = layout.mini.len() as u64;
    }
    for (entry, place) in layout.entries.iter_mut().zip(&layout.places) {
        match place {
            Place::Mini(first) => entry.start = *first as u32,
            Place::Regular(index) => entry.start = regular[*index][0],
            Place::None => {}
        }
    }

    let mut bytes = header(&fat_sectors, &directory, &mini_fat);
    bytes.extend(words(&fat, fat_count));
    let mut dir_bytes: Vec<u8> = layout.entries.iter().flat_map(entry_bytes).collect();
    while dir_bytes.len() < directory_count * SECTOR {
        dir_bytes.extend_from_slice(&entry_bytes(&dir_entry("", 0, 0)));
    }
    bytes.extend(dir_bytes);
    bytes.extend(words(&layout.mini_fat, mini_fat_count));
    let mut mini_bytes = layout.mini.clone();
    mini_bytes.resize(mini_count * SECTOR, 0);
    bytes.extend(mini_bytes);
    for data in &layout.regular {
        let mut data = data.clone();
        data.resize(sectors_for(data.len()) * SECTOR, 0);
        bytes.extend(data);
    }
    bytes
}

fn header(fat: &[u32], directory: &[u32], mini_fat: &[u32]) -> Vec<u8> {
    let mut header = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    header.extend_from_slice(&[0; 16]);
    for value in [0x003Eu16, 3, 0xFFFE, 9, 6] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    header.extend_from_slice(&[0; 6]);
    let first = |chain: &[u32]| chain.first().copied().unwrap_or(END);
    for value in [
        0,
        fat.len() as u32,
        first(directory),
        0,
        MINI_CUTOFF as u32,
        first(mini_fat),
        mini_fat.len() as u32,
        END,
        0,
    ] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    for slot in 0..109 {
        header.extend_from_slice(&fat.get(slot).copied().unwrap_or(FREE).to_le_bytes());
    }
    header
}

fn entry_bytes(entry: &DirEntry) -> [u8; 128] {
    let mut bytes = [0u8; 128];
    let name: Vec<u16> = entry.name.encode_utf16().collect();
    for (index, unit) in name.iter().enumerate() {
        bytes[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
    }
    let name_len = if entry.kind == 0 {
        0
    } else {
        (name.len() as u16 + 1) * 2
    };
    bytes[0x40..0x42].copy_from_slice(&name_len.to_le_bytes());
    bytes[0x42] = entry.kind;
    bytes[0x43] = 1;
    bytes[0x44..0x48].copy_from_slice(&entry.left.to_le_bytes());
    bytes[0x48..0x4C].copy_from_slice(&entry.right.to_le_bytes());
    bytes[0x4C..0x50].copy_from_slice(&entry.child.to_le_bytes());
    let start = if entry.kind == 0 { 0 } else { entry.start };
    bytes[0x74..0x78].copy_from_slice(&start.to_le_bytes());
    bytes[0x78..0x80].copy_from_slice(&entry.size.to_le_bytes());
    bytes
}

// ---------------------------------------------------------------------------
// Outlook .msg files (MS-OXMSG)

pub(crate) fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

/// The stream of a `PtypString` property.
pub(crate) fn unicode(id: u16, text: &str) -> Node {
    stream(format!("__substg1.0_{id:04X}001F"), utf16(text))
}

/// A property stream: a header of `header` zero bytes and one 16-byte entry
/// for each tag and value.
pub(crate) fn properties(header: usize, fixed: &[(u32, u64)]) -> Node {
    let mut bytes = vec![0; header];
    for &(tag, value) in fixed {
        bytes.extend_from_slice(&tag.to_le_bytes());
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    stream("__properties_version1.0", bytes)
}

/// 2024-03-05T14:30:00Z as a FILETIME.
pub(crate) const SENT_FILETIME: u64 = 133_541_226_000_000_000;

pub(crate) fn attachment_storage(index: u32, name: &str, data: &[u8]) -> Node {
    storage(
        format!("__attach_version1.0_#{index:08X}"),
        vec![
            properties(8, &[(0x3705_0003, 1)]),
            unicode(0x3707, name),
            unicode(0x370E, "text/csv"),
            stream("__substg1.0_37010102", data),
        ],
    )
}

/// The `.msg` file of the fixture message, with `attachments` copies of the
/// attachment.
pub(crate) fn msg_with(attachments: u32) -> Vec<u8> {
    let mut root = vec![
        properties(32, &[(0x0039_0040, SENT_FILETIME), (0x3FDE_0003, 65_001)]),
        unicode(0x0037, SUBJECT),
        unicode(0x0C1A, SENDER_NAME),
        unicode(0x5D01, SENDER),
        unicode(0x1000, BODY),
        unicode(0x0E04, RECIPIENT_NAME),
        storage(
            "__recip_version1.0_#00000000",
            vec![
                properties(8, &[(0x0C15_0003, 1)]),
                unicode(0x3001, RECIPIENT_NAME),
                unicode(0x39FE, RECIPIENT),
            ],
        ),
        storage(
            "__nameid_version1.0",
            vec![stream("__substg1.0_00020102", [0; 16])],
        ),
    ];
    for index in 0..attachments {
        root.push(attachment_storage(index, ATTACHMENT_NAME, ATTACHMENT));
    }
    cfb(root)
}

pub(crate) fn msg() -> Vec<u8> {
    msg_with(1)
}

// ---------------------------------------------------------------------------
// TNEF files (MS-OXTNEF)

/// One TNEF attribute record with its checksum.
pub(crate) fn tnef_record(level: u8, id: u32, data: &[u8]) -> Vec<u8> {
    let checksum = data
        .iter()
        .fold(0u16, |sum, &byte| sum.wrapping_add(u16::from(byte)));
    let mut record = vec![level];
    record.extend_from_slice(&id.to_le_bytes());
    record.extend_from_slice(&(data.len() as u32).to_le_bytes());
    record.extend_from_slice(data);
    record.extend_from_slice(&checksum.to_le_bytes());
    record
}

fn nul(text: &str) -> Vec<u8> {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    bytes
}

/// The TRP structure of `attFrom`.
fn trp(name: &str, address: &str) -> Vec<u8> {
    let name = nul(name);
    let address = nul(&format!("SMTP:{address}"));
    let mut bytes = Vec::new();
    for value in [
        4u16,
        (name.len() + address.len()) as u16,
        name.len() as u16,
        address.len() as u16,
    ] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(name);
    bytes.extend(address);
    bytes.extend_from_slice(&[0; 8]);
    bytes
}

/// A property list with `PtypString` and `PtypInteger32` properties.
fn tnef_properties(strings: &[(u16, &str)], longs: &[(u16, u32)]) -> Vec<u8> {
    let mut bytes = ((strings.len() + longs.len()) as u32)
        .to_le_bytes()
        .to_vec();
    for &(id, text) in strings {
        let mut value = utf16(text);
        value.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&0x001Fu16.to_le_bytes());
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&(value.len() as u32).to_le_bytes());
        bytes.extend(value);
        bytes.resize(bytes.len().next_multiple_of(4), 0);
    }
    for &(id, value) in longs {
        bytes.extend_from_slice(&0x0003u16.to_le_bytes());
        bytes.extend_from_slice(&id.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// The `winmail.dat` file of the fixture message. The 8-bit attributes are
/// in Windows-1252, so the subject is ASCII here.
pub(crate) fn tnef() -> Vec<u8> {
    let mut file = vec![0x78, 0x9F, 0x3E, 0x22, 0x01, 0x00];
    let mut dtr = Vec::new();
    for value in [2024u16, 3, 5, 14, 30, 0, 2] {
        dtr.extend_from_slice(&value.to_le_bytes());
    }
    let mut recip_table = 1u32.to_le_bytes().to_vec();
    recip_table.extend(tnef_properties(
        &[(0x3001, RECIPIENT_NAME), (0x39FE, RECIPIENT)],
        &[(0x0C15, 1)],
    ));
    for record in [
        tnef_record(1, 0x0008_9006, &0x0001_0000u32.to_le_bytes()),
        tnef_record(1, 0x0006_9007, &[0xE4, 0x04, 0, 0, 0, 0, 0, 0]),
        tnef_record(1, 0x0000_8000, &trp(SENDER_NAME, SENDER)),
        tnef_record(1, 0x0001_8004, &nul("Quarterly report Q3")),
        tnef_record(1, 0x0003_8005, &dtr),
        tnef_record(1, 0x0002_800C, BODY.as_bytes()),
        tnef_record(1, 0x0006_9004, &recip_table),
        tnef_record(
            2,
            0x0006_9002,
            &[1, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0],
        ),
        tnef_record(2, 0x0001_8010, &nul(ATTACHMENT_NAME)),
        tnef_record(2, 0x0006_800F, ATTACHMENT),
    ] {
        file.extend(record);
    }
    file
}

// ---------------------------------------------------------------------------
// RFC 5322 messages, mbox files and tar archives

/// A multipart message with a quoted-printable body and a base64
/// attachment.
pub(crate) fn eml() -> Vec<u8> {
    format!(
        "From: {SENDER_NAME} <{SENDER}>\r\n\
         To: {RECIPIENT_NAME} <{RECIPIENT}>\r\n\
         Subject: =?UTF-8?Q?Quarterly_report_=E2=80=93_Q3?=\r\n\
         Date: Tue, 5 Mar 2024 14:30:00 +0000\r\n\
         Message-ID: <q3@example.com>\r\n\
         MIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b1\"\r\n\
         \r\n\
         --b1\r\n\
         Content-Type: text/plain; charset=utf-8\r\n\
         Content-Transfer-Encoding: quoted-printable\r\n\
         \r\n\
         Hello Bob,\r\n\
         \r\n\
         The report is attached =E2=80=93 see the total.\r\n\
         --b1\r\n\
         Content-Type: text/csv\r\n\
         Content-Disposition: attachment; filename=\"{ATTACHMENT_NAME}\"\r\n\
         Content-Transfer-Encoding: base64\r\n\
         \r\n\
         cXVhcnRlcix0b3RhbApRMywxMjAwCg==\r\n\
         --b1--\r\n"
    )
    .into_bytes()
}

/// A short message with the subject and the body.
pub(crate) fn short_message(subject: &str, body: &str) -> String {
    format!("From: {SENDER}\nSubject: {subject}\n\n{body}\n")
}

/// An mbox file of the messages, in the mboxrd form.
pub(crate) fn mbox(messages: &[String]) -> Vec<u8> {
    let mut file = String::new();
    for message in messages {
        file.push_str("From alice@example.com Tue Mar  5 14:30:00 2024\n");
        for line in message.lines() {
            let marks = line.bytes().take_while(|&byte| byte == b'>').count();
            if line[marks..].starts_with("From ") {
                file.push('>');
            }
            file.push_str(line);
            file.push('\n');
        }
        file.push('\n');
    }
    file.into_bytes()
}

/// A ustar archive with the files.
pub(crate) fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = Vec::new();
    for &(path, data) in files {
        let mut header = [0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        header[100..107].copy_from_slice(b"0000644");
        header[108..115].copy_from_slice(b"0000000");
        header[116..123].copy_from_slice(b"0000000");
        header[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        header[136..147].copy_from_slice(b"14571600000");
        header[156] = if path.ends_with('/') { b'5' } else { b'0' };
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[148..156].fill(b' ');
        let sum: u32 = header.iter().map(|&byte| u32::from(byte)).sum();
        header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
        archive.extend_from_slice(&header);
        archive.extend_from_slice(data);
        archive.resize(archive.len().next_multiple_of(512), 0);
    }
    archive.resize(archive.len() + 1024, 0);
    archive
}

// ---------------------------------------------------------------------------
// The outline of an output

fn inline_text(inlines: &[Inline]) -> String {
    inlines
        .iter()
        .map(|inline| match inline {
            Inline::Str(text) => text.to_string(),
            Inline::Space => " ".to_owned(),
            Inline::SoftBreak | Inline::LineBreak => "\\n".to_owned(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn block_lines(blocks: &[Block], prefix: &str, lines: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Para(inlines) => lines.push(format!("{prefix}para: {}", inline_text(inlines))),
            Block::Plain(inlines) => lines.push(format!("{prefix}plain: {}", inline_text(inlines))),
            Block::Header(header) => {
                lines.push(format!("{prefix}h{}: {}", header.0, inline_text(&header.2)));
            }
            Block::BlockQuote(inner) => block_lines(inner, &format!("{prefix}> "), lines),
            Block::DefinitionList(items) => {
                for (term, definitions) in items {
                    let mut text = Vec::new();
                    for definition in definitions {
                        block_lines(definition, "", &mut text);
                    }
                    let text = text.join(" ").replace("plain: ", "");
                    lines.push(format!("{prefix}{}: {text}", inline_text(term)));
                }
            }
            Block::Table(table) => {
                let rows = table
                    .head
                    .rows
                    .iter()
                    .chain(table.bodies.iter().flat_map(|body| &body.body));
                for row in rows {
                    let cells: Vec<String> = row
                        .cells
                        .iter()
                        .map(|cell| {
                            let mut text = Vec::new();
                            block_lines(&cell.content, "", &mut text);
                            text.join(" ").replace("plain: ", "")
                        })
                        .collect();
                    lines.push(format!("{prefix}row: {}", cells.join(" | ")));
                }
            }
            other => lines.push(format!("{prefix}{other:?}")),
        }
    }
}

/// Returns one line for each metadata field and each block of the Pandoc
/// JSON `output`. It also checks that the output is the canonical JSON of
/// its document, byte for byte.
pub(crate) fn outline(output: &[u8]) -> String {
    let text = std::str::from_utf8(output).expect("the output is UTF-8");
    let doc = from_json(text).expect("the output is Pandoc JSON");
    let mut canonical = Vec::new();
    write_json(&doc, &mut canonical).expect("the document writes");
    assert_eq!(
        String::from_utf8_lossy(&canonical),
        text,
        "the output is the canonical JSON of its document"
    );
    let mut lines: Vec<String> = doc
        .meta
        .0
        .iter()
        .map(|(key, value)| match value {
            MetaValue::MetaInlines(inlines) => format!("meta {key}: {}", inline_text(inlines)),
            other => format!("meta {key}: {other:?}"),
        })
        .collect();
    block_lines(&doc.blocks, "", &mut lines);
    lines.join("\n")
}
