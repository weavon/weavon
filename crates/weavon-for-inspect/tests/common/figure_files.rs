//! Writes the headers of figure files.

pub(crate) const SHORT: u16 = 3;
pub(crate) const LONG: u16 = 4;
pub(crate) const RATIONAL: u16 = 5;
pub(crate) const UNDEFINED: u16 = 7;

/// The fields of a TIFF directory: the tag, the type and the numbers. A ratio is two numbers.
pub(crate) type Page = Vec<(u16, u16, Vec<u32>)>;

#[derive(Clone, Copy)]
pub(crate) struct TiffWriter {
    pub(crate) is_little_endian: bool,
}

impl TiffWriter {
    fn number(self, value: u32, len: usize) -> Vec<u8> {
        if self.is_little_endian {
            value.to_le_bytes()[..len].to_vec()
        } else {
            value.to_be_bytes()[4 - len..].to_vec()
        }
    }

    pub(crate) fn file(self, pages: &[Page]) -> Vec<u8> {
        let mut file: Vec<u8> = if self.is_little_endian { "II" } else { "MM" }.into();
        file.extend(self.number(42, 2));
        file.extend(self.number(8, 4));
        for (page, fields) in (1..).zip(pages) {
            let values_at = file.len() + 2 + fields.len() * 12 + 4;
            let mut values = Vec::new();
            file.extend(self.number(fields.len() as u32, 2));
            for (tag, kind, numbers) in fields {
                let len = match *kind {
                    SHORT => 2,
                    UNDEFINED => 1,
                    _ => 4,
                };
                let count = numbers.len() / if *kind == RATIONAL { 2 } else { 1 };
                let data = numbers.iter().flat_map(|number| self.number(*number, len));
                let mut data: Vec<u8> = data.collect();
                file.extend(self.number(u32::from(*tag), 2));
                file.extend(self.number(u32::from(*kind), 2));
                file.extend(self.number(count as u32, 4));
                if data.len() <= 4 {
                    data.resize(4, 0);
                    file.extend(data);
                } else {
                    file.extend(self.number((values_at + values.len()) as u32, 4));
                    values.extend(data);
                }
            }
            let next = if page == pages.len() {
                0
            } else {
                values_at + values.len()
            };
            file.extend(self.number(next as u32, 4));
            file.extend(values);
        }
        file
    }
}

pub(crate) const BOTH: [TiffWriter; 2] = [
    TiffWriter {
        is_little_endian: true,
    },
    TiffWriter {
        is_little_endian: false,
    },
];

/// A page that PLOS ONE takes: 6 in wide, 300 dpi, 8-bit RGB with LZW compression.
pub(crate) fn accepted_page() -> Page {
    vec![
        (256, LONG, vec![1800]),
        (257, LONG, vec![1200]),
        (258, SHORT, vec![8, 8, 8]),
        (259, SHORT, vec![5]),
        (262, SHORT, vec![2]),
        (277, SHORT, vec![3]),
        (282, RATIONAL, vec![300, 1]),
        (283, RATIONAL, vec![300, 1]),
        (296, SHORT, vec![2]),
    ]
}

pub(crate) fn changed(changes: &[(u16, u16, Vec<u32>)]) -> Page {
    let mut page = accepted_page();
    page.retain(|(tag, ..)| changes.iter().all(|(changed, ..)| changed != tag));
    page.extend(changes.iter().cloned());
    page.sort_by_key(|(tag, ..)| *tag);
    page
}

pub(crate) fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let body = [kind.as_slice(), data].concat();
    let checksum = !body.iter().fold(u32::MAX, |sum, byte| {
        (0..8).fold(sum ^ u32::from(*byte), |sum, _| {
            (sum >> 1) ^ if sum & 1 == 1 { 0xedb8_8320 } else { 0 }
        })
    });
    [
        &(data.len() as u32).to_be_bytes(),
        body.as_slice(),
        &checksum.to_be_bytes(),
    ]
    .concat()
}

pub(crate) fn png(bits: u8, color: u8, more: &[Vec<u8>]) -> Vec<u8> {
    let mut header = [1200_u32.to_be_bytes(), 600_u32.to_be_bytes()].concat();
    header.extend([bits, color, 0, 0, 0]);
    [
        b"\x89PNG\r\n\x1a\n".to_vec(),
        chunk(b"IHDR", &header),
        more.concat(),
        chunk(b"IDAT", b"pixels"),
        chunk(b"IEND", b""),
    ]
    .concat()
}

pub(crate) fn segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let len = (data.len() as u16 + 2).to_be_bytes();
    [&[0xff, marker], len.as_slice(), data].concat()
}

pub(crate) fn jpeg(frame: u8, channels: u8, before: &[Vec<u8>]) -> Vec<u8> {
    let mut header = vec![8];
    header.extend(600_u16.to_be_bytes());
    header.extend(1200_u16.to_be_bytes());
    header.push(channels);
    header.extend((1..=channels).flat_map(|id| [id, 0x11, 0]));
    let mut scan = vec![channels];
    scan.extend((1..=channels).flat_map(|id| [id, 0]));
    scan.extend([0, 63, 0]);
    [
        vec![0xff, 0xd8],
        before.concat(),
        segment(frame, &header),
        segment(0xda, &scan),
        b"pixels\xff\xd9".to_vec(),
    ]
    .concat()
}

pub(crate) fn eps(comments: &str, program: &str) -> Vec<u8> {
    format!(
        "%!PS-Adobe-3.0 EPSF-3.0\n%%BoundingBox: 0 0 432 216\n{comments}%%EndComments\n{program}\n%%EOF\n"
    )
    .into_bytes()
}
