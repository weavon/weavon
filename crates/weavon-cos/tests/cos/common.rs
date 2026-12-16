use std::collections::BTreeMap;
use std::io::{self, Write};
use std::sync::atomic::{AtomicU64, Ordering};

use flate2::Compression;
use flate2::write::ZlibEncoder;
use weavon_core::byte_source::ByteSource;
use weavon_cos::CosLimits;

pub(crate) const CATALOG: &str = "<</Type /Catalog /Pages 2 0 R>>";
pub(crate) const PAGES: &str = "<</Type /Pages /Kids [] /Count 0>>";

pub(crate) fn zlib(data: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

pub(crate) fn no_repair() -> CosLimits {
    CosLimits {
        max_repair_len: 0,
        ..CosLimits::default()
    }
}

#[derive(Debug, Clone, Copy)]
enum Entry {
    Direct { offset: u64, generation: u16 },
    Compressed { stream: u32, index: u16 },
    Free { generation: u16 },
}

/// Writes PDF files for the tests. A section lists the objects written
/// since the section before it, and the trailer of each section after the
/// first gets a `/Prev` entry.
pub(crate) struct Pdf {
    pub(crate) bytes: Vec<u8>,
    section: BTreeMap<u32, Entry>,
    size: u32,
    last_xref: Option<u64>,
}

impl Pdf {
    pub(crate) fn new() -> Self {
        Pdf {
            bytes: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            section: BTreeMap::new(),
            size: 1,
            last_xref: None,
        }
    }

    pub(crate) fn with_catalog() -> Self {
        let mut pdf = Pdf::new();
        pdf.object(1, CATALOG).object(2, PAGES);
        pdf
    }

    pub(crate) fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn record(&mut self, num: u32, entry: Entry) {
        self.size = self.size.max(num + 1);
        self.section.insert(num, entry);
    }

    pub(crate) fn object(&mut self, num: u32, body: &str) -> &mut Self {
        self.object_bytes(num, 0, body.as_bytes())
    }

    pub(crate) fn object_bytes(&mut self, num: u32, generation: u16, body: &[u8]) -> &mut Self {
        self.record(
            num,
            Entry::Direct {
                offset: self.len(),
                generation,
            },
        );
        self.bytes
            .extend_from_slice(format!("{num} {generation} obj\n").as_bytes());
        self.bytes.extend_from_slice(body);
        self.bytes.extend_from_slice(b"\nendobj\n");
        self
    }

    /// Writes a stream whose `/Length` is the length of `data`.
    pub(crate) fn stream(&mut self, num: u32, dict: &str, data: &[u8]) -> &mut Self {
        self.stream_with_length(num, dict, &data.len().to_string(), data)
    }

    pub(crate) fn stream_with_length(
        &mut self,
        num: u32,
        dict: &str,
        length: &str,
        data: &[u8],
    ) -> &mut Self {
        let mut body = format!("<<{dict} /Length {length}>>\nstream\n").into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.object_bytes(num, 0, &body)
    }

    /// Writes a Flate object stream that holds `objects`.
    pub(crate) fn object_stream(&mut self, num: u32, objects: &[(u32, &str)]) -> &mut Self {
        let mut header = String::new();
        let mut body = String::new();
        for (index, (inner, text)) in objects.iter().enumerate() {
            header.push_str(&format!("{inner} {} ", body.len()));
            body.push_str(text);
            body.push(' ');
            self.record(
                *inner,
                Entry::Compressed {
                    stream: num,
                    index: index as u16,
                },
            );
        }
        let first = header.len();
        let data = zlib(format!("{header}{body}").as_bytes());
        let dict = format!(
            "/Type /ObjStm /N {} /First {first} /Filter /FlateDecode",
            objects.len()
        );
        self.stream(num, &dict, &data)
    }

    pub(crate) fn free(&mut self, num: u32, generation: u16) -> &mut Self {
        self.record(num, Entry::Free { generation });
        self
    }

    fn take_section(&mut self) -> Vec<(u32, Entry)> {
        let mut section = std::mem::take(&mut self.section);
        if self.last_xref.is_none() {
            section
                .entry(0)
                .or_insert(Entry::Free { generation: 65535 });
        }
        section.into_iter().collect()
    }

    fn trailer(&self, extra: &str) -> String {
        let prev = self
            .last_xref
            .map(|prev| format!(" /Prev {prev}"))
            .unwrap_or_default();
        format!("/Size {}{prev} {extra}", self.size)
    }

    fn finish_section(&mut self, offset: u64) -> u64 {
        self.bytes
            .extend_from_slice(format!("startxref\n{offset}\n%%EOF\n").as_bytes());
        self.last_xref = Some(offset);
        offset
    }

    /// Writes a cross-reference table for the section and returns its offset.
    pub(crate) fn xref_table(&mut self, extra: &str) -> u64 {
        let offset = self.len();
        let entries = self.take_section();
        self.bytes.extend_from_slice(b"xref\n");
        for run in entries.chunk_by(|a, b| b.0 == a.0 + 1) {
            self.bytes
                .extend_from_slice(format!("{} {}\n", run[0].0, run.len()).as_bytes());
            for (_, entry) in run {
                let line = match *entry {
                    Entry::Direct { offset, generation } => {
                        format!("{offset:010} {generation:05} n\r\n")
                    }
                    Entry::Free { generation } => format!("{:010} {generation:05} f\r\n", 0),
                    Entry::Compressed { .. } => format!("{:010} {:05} f\r\n", 0, 0),
                };
                self.bytes.extend_from_slice(line.as_bytes());
            }
        }
        let trailer = self.trailer(extra);
        self.bytes
            .extend_from_slice(format!("trailer\n<<{trailer}>>\n").as_bytes());
        self.finish_section(offset)
    }

    /// Writes a cross-reference stream object `num` for the section, with
    /// `/W [1 4 2]` and Flate data. `predictor` adds the PNG Up predictor.
    pub(crate) fn xref_stream(&mut self, num: u32, extra: &str, predictor: bool) -> u64 {
        let offset = self.write_xref_stream(num, extra, predictor);
        self.finish_section(offset)
    }

    fn write_xref_stream(&mut self, num: u32, extra: &str, predictor: bool) -> u64 {
        let offset = self.len();
        self.record(
            num,
            Entry::Direct {
                offset,
                generation: 0,
            },
        );
        let entries = self.take_section();
        let mut rows = Vec::new();
        let mut index = String::new();
        for run in entries.chunk_by(|a, b| b.0 == a.0 + 1) {
            index.push_str(&format!("{} {} ", run[0].0, run.len()));
            for (_, entry) in run {
                let (kind, second, third) = match *entry {
                    Entry::Direct { offset, generation } => (1u8, offset as u32, generation),
                    Entry::Compressed { stream, index } => (2, stream, index),
                    Entry::Free { generation } => (0, 0, generation),
                };
                let mut row = vec![kind];
                row.extend_from_slice(&second.to_be_bytes());
                row.extend_from_slice(&third.to_be_bytes());
                rows.push(row);
            }
        }
        let (data, parms) = if predictor {
            (png_up(&rows), " /DecodeParms <</Predictor 12 /Columns 7>>")
        } else {
            (rows.concat(), "")
        };
        let trailer = self.trailer(extra);
        let dict = format!(
            "/Type /XRef {trailer} /W [1 4 2] /Index [{index}] /Filter /FlateDecode{parms}"
        );
        self.stream(num, &dict, &zlib(&data));
        offset
    }

    /// Writes a hybrid section. A cross-reference stream `stream_num` holds
    /// the compressed objects, and a table holds the direct objects. The
    /// trailer of the table names the stream in `/XRefStm`.
    pub(crate) fn hybrid(&mut self, stream_num: u32, extra: &str) -> u64 {
        let section = std::mem::take(&mut self.section);
        let (compressed, direct): (BTreeMap<_, _>, BTreeMap<_, _>) = section
            .into_iter()
            .partition(|(_, entry)| matches!(entry, Entry::Compressed { .. }));
        let hidden: Vec<u32> = compressed.keys().copied().collect();
        self.section = compressed;
        let first = self.last_xref.take();
        let stream_offset = self.write_xref_stream(stream_num, "", false);
        self.last_xref = first;
        self.section.extend(direct);
        self.section.extend(
            hidden
                .into_iter()
                .map(|num| (num, Entry::Free { generation: 0 })),
        );
        self.section.insert(
            stream_num,
            Entry::Direct {
                offset: stream_offset,
                generation: 0,
            },
        );
        self.xref_table(&format!("/XRefStm {stream_offset} {extra}"))
    }
}

fn png_up(rows: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut prior = vec![0u8; rows.first().map_or(0, Vec::len)];
    for row in rows {
        out.push(2);
        out.extend(
            row.iter()
                .zip(&prior)
                .map(|(byte, up)| byte.wrapping_sub(*up)),
        );
        prior.clone_from(row);
    }
    out
}

/// A source that counts the bytes that each read gives.
pub(crate) struct Counting<S> {
    inner: S,
    read: AtomicU64,
}

impl<S: ByteSource> Counting<S> {
    pub(crate) fn new(inner: S) -> Self {
        Counting {
            inner,
            read: AtomicU64::new(0),
        }
    }

    pub(crate) fn bytes_read(&self) -> u64 {
        self.read.load(Ordering::Relaxed)
    }
}

impl<S: ByteSource> ByteSource for Counting<S> {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read_at(offset, buf)?;
        self.read.fetch_add(count as u64, Ordering::Relaxed);
        Ok(count)
    }
}
