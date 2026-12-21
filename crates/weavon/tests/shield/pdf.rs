use std::fmt::Write as _;
use std::io::Write as _;

use flate2::Compression;
use flate2::write::ZlibEncoder;

use crate::content::{BODIES, Body};
use crate::fixture::{is_win_ansi, win_ansi, wrap};

#[derive(Debug, Default)]
pub(crate) struct PdfWriter {
    objects: Vec<Vec<u8>>,
}

impl PdfWriter {
    pub(crate) fn add(&mut self, body: impl Into<Vec<u8>>) -> usize {
        self.objects.push(body.into());
        self.objects.len()
    }

    pub(crate) fn finish(self, trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec();
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, body) in self.objects.iter().enumerate() {
            offsets.push(out.len());
            let _ = writeln!(out, "{} 0 obj", i + 1);
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        let xref = out.len();
        let _ = write!(
            out,
            "xref\n0 {}\n0000000000 65535 f \n",
            self.objects.len() + 1
        );
        for offset in offsets {
            let _ = writeln!(out, "{offset:010} 00000 n ");
        }
        let _ = write!(
            out,
            "trailer\n<< /Size {} {trailer} >>\nstartxref\n{xref}\n%%EOF\n",
            self.objects.len() + 1
        );
        out
    }
}

pub(crate) fn stream(dict: &str, data: &[u8], flate: bool) -> Vec<u8> {
    let (data, filter) = if flate {
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        let _ = encoder.write_all(data);
        (
            encoder.finish().unwrap_or_default(),
            " /Filter /FlateDecode",
        )
    } else {
        (data.to_vec(), "")
    };
    let mut out = format!("<< /Length {}{filter} {dict}>>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(&data);
    out.extend_from_slice(b"\nendstream");
    out
}

pub(crate) fn literal(text: &str) -> String {
    let mut out = String::from("(");
    for c in text.chars() {
        let byte = win_ansi(c).unwrap_or_else(|| panic!("{c:?} is not in WinAnsiEncoding"));
        match byte {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(char::from(byte));
            }
            0x20..=0x7E => out.push(char::from(byte)),
            _ => {
                let _ = write!(out, "\\{byte:03o}");
            }
        }
    }
    out.push(')');
    out
}

/// Returns a text string (ISO 32000-1, 7.9.2.2). ASCII text becomes a
/// literal, and other text becomes UTF-16BE with a byte order mark in hexadecimal.
pub(crate) fn text_string(text: &str) -> String {
    if text.is_ascii() {
        return literal(text);
    }
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

pub(crate) fn text(state: &str, x: i32, y: i32, size: f32, lines: &[String]) -> String {
    let mut out = format!("BT {state}/F1 {size} Tf {} TL {x} {y} Td\n", size * 1.3);
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            out.push_str("T* ");
        }
        let _ = writeln!(out, "{} Tj", literal(line));
    }
    out.push_str("ET\n");
    out
}

pub(crate) fn body_lines(body: &Body) -> Vec<String> {
    body.lines()
        .iter()
        .flat_map(|line| wrap(line, 88))
        .collect()
}

pub(crate) fn body_text(body: &Body) -> String {
    text("", 72, 740, 11.0, &body_lines(body))
}

pub(crate) fn helvetica_bodies() -> Vec<&'static Body> {
    BODIES
        .iter()
        .filter(|body| body.lines().iter().all(|line| is_win_ansi(line)))
        .collect()
}

/// The content stream of a page.
#[derive(Debug)]
pub(crate) enum Contents {
    Plain(String),
    Flate(String),
    /// A complete stream object, written as it is.
    Raw(Vec<u8>),
}

/// The object number of the page.
pub(crate) const PAGE_ID: usize = 3;

/// The object number of the first object of [`Page::add_object`].
const FIRST_EXTRA_ID: usize = 6;

#[derive(Debug)]
pub(crate) struct Page {
    pub(crate) contents: Contents,
    objects: Vec<Vec<u8>>,
    pub(crate) annots: Vec<String>,
    pub(crate) catalog: String,
    pub(crate) page: String,
    pub(crate) info: Vec<(&'static str, String)>,
    pub(crate) xmp: Option<String>,
    pub(crate) image: bool,
    pub(crate) trailer: String,
}

impl Page {
    pub(crate) fn new(content: String) -> Self {
        Page::with_contents(Contents::Plain(content))
    }

    pub(crate) fn flate(content: String) -> Self {
        Page::with_contents(Contents::Flate(content))
    }

    pub(crate) fn with_contents(contents: Contents) -> Self {
        Page {
            contents,
            objects: Vec::new(),
            annots: Vec::new(),
            catalog: String::new(),
            page: String::new(),
            info: Vec::new(),
            xmp: None,
            image: false,
            trailer: String::new(),
        }
    }

    /// Adds an indirect object and returns its number.
    pub(crate) fn add_object(&mut self, body: impl Into<Vec<u8>>) -> usize {
        self.objects.push(body.into());
        FIRST_EXTRA_ID + self.objects.len() - 1
    }

    pub(crate) fn render(self) -> Vec<u8> {
        let mut pdf = PdfWriter::default();
        let mut catalog = format!("<< /Type /Catalog /Pages 2 0 R {}", self.catalog);
        let mut page = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 5 0 R {}",
            self.page
        );
        let mut resources = String::from("/Font << /F1 4 0 R >>");
        let mut next = FIRST_EXTRA_ID + self.objects.len();
        let annots: Vec<usize> = (0..self.annots.len())
            .map(|_| {
                next += 1;
                next - 1
            })
            .collect();
        if !annots.is_empty() {
            page.push_str("/Annots [");
            for id in &annots {
                let _ = write!(page, "{id} 0 R ");
            }
            page.push_str("] ");
        }
        let info = (!self.info.is_empty()).then(|| {
            next += 1;
            next - 1
        });
        let xmp = self.xmp.as_ref().map(|_| {
            next += 1;
            next - 1
        });
        if let Some(id) = xmp {
            let _ = write!(catalog, "/Metadata {id} 0 R ");
        }
        let image = self.image.then(|| {
            next += 1;
            next - 1
        });
        if let Some(id) = image {
            let _ = write!(resources, " /XObject << /Im1 {id} 0 R >>");
        }
        catalog.push_str(">>");
        let _ = write!(page, "/Resources << {resources} >> >>");

        pdf.add(catalog);
        pdf.add(format!("<< /Type /Pages /Kids [{PAGE_ID} 0 R] /Count 1 >>"));
        pdf.add(page);
        pdf.add(
            "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
        );
        match self.contents {
            Contents::Plain(text) => pdf.add(stream("", text.as_bytes(), false)),
            Contents::Flate(text) => pdf.add(stream("", text.as_bytes(), true)),
            Contents::Raw(raw) => pdf.add(raw),
        };
        for object in self.objects {
            pdf.add(object);
        }
        for annot in self.annots {
            pdf.add(annot);
        }
        let mut trailer = String::from("/Root 1 0 R ");
        if let Some(id) = info {
            let mut dict = String::from("<<");
            for (key, value) in &self.info {
                let _ = write!(dict, " /{key} {}", text_string(value));
            }
            dict.push_str(" >>");
            pdf.add(dict);
            let _ = write!(trailer, "/Info {id} 0 R ");
        }
        if let Some(packet) = &self.xmp {
            pdf.add(stream(
                "/Type /Metadata /Subtype /XML ",
                packet.as_bytes(),
                false,
            ));
        }
        if image.is_some() {
            let picture: Vec<u8> = (0..408 * 528)
                .map(|pixel| {
                    let (x, y) = (pixel % 408, pixel / 408);
                    if x % 7 < 3 && y % 16 < 10 { 0x20 } else { 0xF0 }
                })
                .collect();
            pdf.add(stream(
                "/Type /XObject /Subtype /Image /Width 408 /Height 528 /ColorSpace /DeviceGray /BitsPerComponent 8 ",
                &picture,
                true,
            ));
        }
        trailer.push_str(&self.trailer);
        pdf.finish(&trailer)
    }
}

pub(crate) fn xmp(title: &str, description: &str) -> String {
    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n<rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\">\n<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{title}</rdf:li></rdf:Alt></dc:title>\n<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{description}</rdf:li></rdf:Alt></dc:description>\n</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
    )
}
