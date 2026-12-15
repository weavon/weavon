use std::collections::BTreeMap;
use std::io::Write;

use flate2::Compression;
use flate2::write::ZlibEncoder;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDocument, CosLimits, ObjId};

#[derive(Clone, Copy, Debug)]
pub(crate) enum Row {
    Free(u32, u16),
    InFile(u64, u16),
    Packed(u32, u32),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Rows {
    Plain,
    Flate,
    Png(u8),
}

pub(crate) struct Pdf {
    pub(crate) bytes: Vec<u8>,
    pub(crate) header_offset: u64,
    pub(crate) offsets: BTreeMap<u32, u64>,
}

pub(crate) fn id(number: u32) -> ObjId {
    ObjId::new(number, 0).unwrap()
}

pub(crate) fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

pub(crate) fn limits(change: impl FnOnce(&mut CosLimits)) -> CosLimits {
    let mut limits = CosLimits::default();
    change(&mut limits);
    limits
}

pub(crate) fn open(bytes: &[u8]) -> CosDocument<SliceSource<&[u8]>> {
    CosDocument::open_bytes(bytes, CosLimits::default()).unwrap()
}

impl Pdf {
    pub(crate) fn new() -> Self {
        Pdf::with_prefix(b"")
    }

    pub(crate) fn with_prefix(prefix: &[u8]) -> Self {
        let mut bytes = prefix.to_vec();
        bytes.extend_from_slice(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n");
        Pdf {
            bytes,
            header_offset: prefix.len() as u64,
            offsets: BTreeMap::new(),
        }
    }

    pub(crate) fn here(&self) -> u64 {
        self.bytes.len() as u64 - self.header_offset
    }

    pub(crate) fn object(&mut self, number: u32, body: impl AsRef<[u8]>) -> &mut Self {
        self.offsets.insert(number, self.here());
        self.bytes
            .extend_from_slice(format!("{number} 0 obj\n").as_bytes());
        self.bytes.extend_from_slice(body.as_ref());
        self.bytes.extend_from_slice(b"\nendobj\n");
        self
    }

    pub(crate) fn stream(&mut self, number: u32, dict: &str, data: &[u8]) -> &mut Self {
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.object(number, body)
    }

    pub(crate) fn object_stream(&mut self, number: u32, objects: &[(u32, &str)]) -> &mut Self {
        let mut header = String::new();
        let mut data = String::new();
        for (object, body) in objects {
            header.push_str(&format!("{object} {} ", data.len()));
            data.push_str(body);
            data.push(' ');
        }
        let dict = format!(
            "/Type /ObjStm /N {} /First {} /Filter /FlateDecode",
            objects.len(),
            header.len()
        );
        self.stream(number, &dict, &zlib(format!("{header}{data}").as_bytes()))
    }

    pub(crate) fn rows(&self) -> Vec<(u32, Row)> {
        let mut rows = vec![(0, Row::Free(0, 65535))];
        rows.extend(
            self.offsets
                .iter()
                .map(|(&number, &offset)| (number, Row::InFile(offset, 0))),
        );
        rows
    }

    pub(crate) fn table(&mut self, rows: &[(u32, Row)], trailer: &str) -> u64 {
        let start = self.here();
        self.bytes.extend_from_slice(b"xref\n");
        for (first, run) in runs(rows) {
            self.bytes
                .extend_from_slice(format!("{first} {}\n", run.len()).as_bytes());
            for row in run {
                let line = match row {
                    Row::Free(next, generation) => format!("{next:010} {generation:05} f\r\n"),
                    Row::InFile(offset, generation) => {
                        format!("{offset:010} {generation:05} n\r\n")
                    }
                    Row::Packed(..) => panic!("a table has no packed row"),
                };
                self.bytes.extend_from_slice(line.as_bytes());
            }
        }
        self.bytes
            .extend_from_slice(format!("trailer\n<< {trailer} >>\n").as_bytes());
        self.tail(start)
    }

    pub(crate) fn xref_stream(
        &mut self,
        number: u32,
        rows: &[(u32, Row)],
        trailer: &str,
        encoding: Rows,
    ) -> u64 {
        let start = self.here();
        let mut rows = rows.to_vec();
        rows.push((number, Row::InFile(start, 0)));
        rows.sort_by_key(|&(number, _)| number);
        let mut table = Vec::new();
        let mut index = String::new();
        for (first, run) in runs(&rows) {
            index.push_str(&format!("{first} {} ", run.len()));
            for row in run {
                let (kind, field, extra) = match row {
                    Row::Free(next, generation) => (0u8, u64::from(next), generation),
                    Row::InFile(offset, generation) => (1, offset, generation),
                    Row::Packed(stream, index) => (2, u64::from(stream), index as u16),
                };
                table.push(kind);
                table.extend_from_slice(&field.to_be_bytes()[5..]);
                table.extend_from_slice(&extra.to_be_bytes());
            }
        }
        let (filter, data) = match encoding {
            Rows::Plain => (String::new(), table),
            Rows::Flate => ("/Filter /FlateDecode".to_owned(), zlib(&table)),
            Rows::Png(kind) => (
                "/Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>".to_owned(),
                zlib(&png_encode(&table, 6, kind)),
            ),
        };
        let size = rows.last().map_or(1, |&(number, _)| number + 1);
        let dict =
            format!("/Type /XRef /Size {size} /W [1 3 2] /Index [{index}] {filter} {trailer}");
        self.stream(number, &dict, &data);
        self.tail(start)
    }

    fn tail(&mut self, start: u64) -> u64 {
        self.bytes
            .extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
        start
    }
}

fn runs(rows: &[(u32, Row)]) -> Vec<(u32, Vec<Row>)> {
    let mut runs: Vec<(u32, Vec<Row>)> = Vec::new();
    for &(number, row) in rows {
        match runs.last_mut() {
            Some((first, run)) if *first + run.len() as u32 == number => run.push(row),
            _ => runs.push((number, vec![row])),
        }
    }
    runs
}

pub(crate) fn paeth(left: u8, up: u8, corner: u8) -> u8 {
    let estimate = i16::from(left) + i16::from(up) - i16::from(corner);
    let (a, b, c) = (
        (estimate - i16::from(left)).abs(),
        (estimate - i16::from(up)).abs(),
        (estimate - i16::from(corner)).abs(),
    );
    if a <= b && a <= c {
        left
    } else if b <= c {
        up
    } else {
        corner
    }
}

pub(crate) fn png_encode(data: &[u8], columns: usize, kind: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut previous = vec![0u8; columns];
    for row in data.chunks(columns) {
        out.push(kind);
        for (index, &byte) in row.iter().enumerate() {
            let left = if index > 0 { row[index - 1] } else { 0 };
            let corner = if index > 0 { previous[index - 1] } else { 0 };
            let predicted = match kind {
                1 => left,
                2 => previous[index],
                4 => paeth(left, previous[index], corner),
                _ => 0,
            };
            out.push(byte.wrapping_sub(predicted));
        }
        previous[..row.len()].copy_from_slice(row);
    }
    out
}

pub(crate) fn one_page() -> Pdf {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(
            2,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 612 792] >>",
        )
        .object(
            3,
            "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << >> >> >>",
        )
        .stream(4, "", b"BT /F1 12 Tf (Hello) Tj ET");
    pdf
}

pub(crate) fn classic() -> Vec<u8> {
    let mut pdf = one_page();
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 5 /Root 1 0 R");
    pdf.bytes
}
