//! Tests of the embedded PDF engine with in-memory hosts.

#![cfg(test)]

use std::collections::BTreeMap;
use std::time::Instant;

use weavon_ast::{
    Alignment, Attr, Block, Caption, Cell, ColSpec, ColWidth, Format, Inline, ListAttributes,
    ListNumberDelim, ListNumberStyle, Meta, MetaValue, Pandoc, Row, Table, TableBody, TableFoot,
    TableHead, Target, drop_deep,
};
use weavon_core::{
    CapabilityPolicy, CompatMode, Context, Error, MediaItem, PolicyHost, PureHost, Timestamp,
    WriterOptions,
};
use weavon_pdf::{
    EmbeddedPdfOptions, PageSize, write_embedded_pdf, write_embedded_pdf_from_writer_options,
};

#[path = "shared/glyph_strings.rs"]
mod glyph_strings;
#[path = "embedded_pdf/pdf_checks.rs"]
mod pdf_checks;
use glyph_strings::with_hex_codes;
use pdf_checks::*;

const HEADER: &[u8] = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n";

fn words(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (index, word) in text.split(' ').enumerate() {
        if index > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(word.into()));
    }
    out
}

fn para(text: &str) -> Block {
    Block::Para(words(text))
}

fn header(level: i64, id: &str, text: &str) -> Block {
    Block::header(level, Attr::new(id, vec![], vec![]), words(text))
}

fn link(url: &str, text: &str) -> Inline {
    Inline::link(Attr::default(), words(text), Target::new(url, ""))
}

fn span(class: &str, text: &str) -> Inline {
    Inline::span(Attr::new("", vec![class.into()], vec![]), words(text))
}

fn doc(meta: &[(&str, MetaValue)], blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Meta(
            meta.iter()
                .map(|(key, value)| ((*key).into(), value.clone()))
                .collect(),
        ),
        blocks,
    }
}

fn meta_text(text: &str) -> MetaValue {
    MetaValue::MetaInlines(words(text))
}

fn render(doc: &Pandoc) -> Vec<u8> {
    write_embedded_pdf(doc, &EmbeddedPdfOptions::default(), &mut Context::pure()).unwrap()
}

/// Returns the file as text, with each compressed content stream in
/// decompressed form. Image streams stay as they are. Each glyph string of
/// the embedded CID fonts becomes `(text) Tj`, with the text from the
/// `/ToUnicode` CMap of its font.
fn text(pdf: &[u8]) -> String {
    decode_glyphs(&String::from_utf8_lossy(&inflate_streams(pdf)))
}

/// Returns the body of object `id` in the text form of a file.
fn object_body(file: &str, id: &str) -> Option<String> {
    let start = file.find(&format!("\n{id} 0 obj\n"))? + id.len() + 8;
    let end = file[start..].find("\nendobj\n")? + start;
    Some(file[start..end].to_owned())
}

/// Returns the `/ToUnicode` map of each font resource name.
fn unicode_maps(file: &str) -> BTreeMap<String, BTreeMap<u16, String>> {
    let mut maps = BTreeMap::new();
    let Some(start) = file.find("/Font <<") else {
        return maps;
    };
    let end = file[start + 8..]
        .find(">>")
        .map_or(file.len(), |end| start + 8 + end);
    let entries: Vec<&str> = file[start + 8..end].split_whitespace().collect();
    for entry in entries.chunks(4) {
        let [name, id, _, _] = entry else { continue };
        let Some(font) = object_body(file, id) else {
            continue;
        };
        let Some(at) = font.find("/ToUnicode ") else {
            continue;
        };
        let cmap_id = font[at + 11..].split_whitespace().next().unwrap_or("");
        let Some(cmap) = object_body(file, cmap_id) else {
            continue;
        };
        let mut map = BTreeMap::new();
        for line in cmap.lines() {
            let parts: Vec<&str> = line
                .split(['<', '>'])
                .filter(|p| !p.trim().is_empty())
                .collect();
            if let [glyph, unicode] = parts[..]
                && glyph.len() == 4
                && let Ok(glyph) = u16::from_str_radix(glyph, 16)
            {
                let units: Vec<u16> = unicode
                    .as_bytes()
                    .chunks(4)
                    .filter_map(|chunk| {
                        u16::from_str_radix(std::str::from_utf8(chunk).ok()?, 16).ok()
                    })
                    .collect();
                map.insert(glyph, String::from_utf16_lossy(&units));
            }
        }
        maps.insert(name.trim_start_matches('/').to_owned(), map);
    }
    maps
}

/// Replaces each glyph string (`<...> Tj` or `[<...> n <...>] TJ`) with its
/// text as `(text) Tj`.
fn decode_glyphs(file: &str) -> String {
    decode_with(&unicode_maps(file), file)
}

/// Decodes the glyph strings of `file` with the maps of `decode_glyphs`.
fn decode_with(maps: &BTreeMap<String, BTreeMap<u16, String>>, file: &str) -> String {
    if maps.is_empty() {
        return file.to_owned();
    }
    let mut out = String::with_capacity(file.len());
    let mut font: Option<&BTreeMap<u16, String>> = None;
    let mut rest = file;
    // The file offsets of the next ` Tf ` and of the next string, kept
    // until the scan passes them, so the scan stays linear.
    let mut font_at: Option<Option<usize>> = None;
    let mut string_at: Option<Option<usize>> = None;
    while !rest.is_empty() {
        let base = file.len() - rest.len();
        if font_at.is_none_or(|at| at.is_some_and(|at| at < base)) {
            font_at = Some(rest.find(" Tf ").map(|at| base + at));
        }
        if string_at.is_none_or(|at| at.is_some_and(|at| at < base)) {
            string_at = Some(rest.find(['<', '[']).map(|at| base + at));
        }
        let next_font = font_at.flatten().map(|at| at - base);
        let next_string = string_at.flatten().map(|at| at - base);
        match (next_font, next_string) {
            (Some(f), s) if s.is_none_or(|s| f < s) => {
                let head = &rest[..f];
                let name = head
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .split_whitespace()
                    .next()
                    .unwrap_or("");
                font = maps.get(name);
                out.push_str(&rest[..f + 4]);
                rest = &rest[f + 4..];
            }
            (_, Some(s)) => {
                out.push_str(&rest[..s]);
                rest = &rest[s..];
                // The engine writes each text object on one line.
                let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
                let (end, op) = if rest.starts_with("[<") {
                    (line.find("] TJ").map(|e| e + 4), "TJ")
                } else if rest[1..].starts_with(|c: char| c.is_ascii_hexdigit()) {
                    (line.find("> Tj").map(|e| e + 4), "Tj")
                } else {
                    (None, "")
                };
                let Some(map) = font else {
                    out.push_str(&rest[..1]);
                    rest = &rest[1..];
                    continue;
                };
                let Some(end) = end.filter(|e| {
                    let inner = &rest[1..e - 4];
                    !inner.contains('<') || op == "TJ"
                }) else {
                    out.push_str(&rest[..1]);
                    rest = &rest[1..];
                    continue;
                };
                let inner = &rest[..end - 4];
                if !inner[1..]
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || " <>-0123456789".contains(c))
                {
                    out.push_str(&rest[..1]);
                    rest = &rest[1..];
                    continue;
                }
                let mut decoded = String::new();
                for part in inner.split('<').skip(1) {
                    let hex = part.split('>').next().unwrap_or("");
                    for chunk in hex.as_bytes().chunks(4) {
                        let glyph =
                            u16::from_str_radix(std::str::from_utf8(chunk).unwrap_or("0"), 16)
                                .unwrap_or(0);
                        decoded.push_str(map.get(&glyph).map_or("\u{FFFD}", String::as_str));
                    }
                }
                out.push('(');
                for c in decoded.chars() {
                    if matches!(c, '(' | ')' | '\\') {
                        out.push('\\');
                    }
                    out.push(c);
                }
                out.push_str(") Tj");
                rest = &rest[end..];
            }
            _ => {
                out.push_str(rest);
                rest = "";
            }
        }
    }
    out
}

/// One stream of the file: the dictionary text and the data range.
struct RawStream {
    dict: String,
    data: std::ops::Range<usize>,
}

/// Returns each stream of the file, with the data range from `/Length`.
fn raw_streams(pdf: &[u8]) -> Vec<RawStream> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(start) = find(pdf, b">>\nstream\n", from) {
        let dict_start = rfind(&pdf[..start], b" obj\n").unwrap() + 5;
        let dict = String::from_utf8_lossy(&pdf[dict_start..start + 2]).into_owned();
        let (_, length) = dict.split_once("/Length ").unwrap();
        let length = length.split([' ', '>']).next().unwrap();
        let length: usize = length.parse().unwrap();
        let data_start = start + 10;
        let data = data_start..data_start + length;
        assert!(pdf[data.end..].starts_with(b"\nendstream"), "stream length");
        from = data.end;
        out.push(RawStream { dict, data });
    }
    out
}

/// Returns a copy of the file with each compressed non-image stream in
/// decompressed form and hex strings of glyph codes. The copy has wrong offsets
/// and lengths, so it is only for text checks.
fn inflate_streams(pdf: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pdf.len() * 4);
    let mut copied = 0;
    for stream in raw_streams(pdf) {
        if !stream.dict.contains("/FlateDecode") || stream.dict.contains("/Subtype /Image") {
            continue;
        }
        out.extend_from_slice(&pdf[copied..stream.data.start]);
        out.extend(inflate(&pdf[stream.data.clone()]));
        copied = stream.data.end;
    }
    out.extend_from_slice(&pdf[copied..]);
    out
}

fn inflate(data: &[u8]) -> Vec<u8> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(data)
        .read_to_end(&mut out)
        .expect("valid zlib data");
    with_hex_codes(out)
}

fn utf16_hex(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        out.push_str(&format!("{unit:04X}"));
    }
    out.push('>');
    out
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|index| index + from)
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .rposition(|window| window == needle)
}

/// Checks the header, each cross-reference offset, each stream length, the
/// trailer and the end marker. Returns the number of objects.
fn check_structure(pdf: &[u8]) -> usize {
    assert!(pdf.starts_with(HEADER), "binary header");
    assert!(pdf.ends_with(b"%%EOF\n"), "end marker");
    let marker = rfind(pdf, b"startxref\n").expect("startxref");
    let tail = text(&pdf[marker + 10..]);
    let xref_offset: usize = tail.lines().next().unwrap().parse().unwrap();
    assert!(pdf[xref_offset..].starts_with(b"xref\n0 "), "xref position");
    let table = &pdf[xref_offset + 7..];
    let line_end = table.iter().position(|&byte| byte == b'\n').unwrap();
    let size: usize = text(&table[..line_end]).parse().unwrap();
    let entries = &table[line_end + 1..];
    let ends_line = |end: &[u8]| end == b" \n" || end == b"\r\n";
    assert_eq!(&entries[..18], b"0000000000 65535 f");
    assert!(ends_line(&entries[18..20]));
    for number in 1..size {
        let entry = &entries[number * 20..number * 20 + 20];
        assert_eq!(&entry[10..18], b" 00000 n", "entry {number}");
        assert!(ends_line(&entry[18..]), "entry {number}");
        let offset: usize = text(&entry[..10]).parse().unwrap();
        let expected = format!("{number} 0 obj\n");
        assert!(
            pdf[offset..].starts_with(expected.as_bytes()),
            "object {number} at offset {offset}"
        );
    }
    let trailer = text(&entries[size * 20..]);
    assert!(trailer.starts_with("trailer\n<<"), "trailer");
    assert!(trailer.contains(&format!("/Size {size} ")));
    assert!(trailer.contains("/Root 1 0 R") && trailer.contains("/Info "));
    assert!(trailer.contains("/ID [<"));

    let streams = raw_streams(pdf);
    assert_eq!(
        streams.len(),
        String::from_utf8_lossy(pdf)
            .matches("\nendstream\n")
            .count()
    );
    for stream in &streams {
        if stream.dict.contains("/FlateDecode") {
            inflate(&pdf[stream.data.clone()]);
        }
    }
    size
}

fn page_count(pdf: &[u8]) -> usize {
    text(pdf).matches("/Type /Page ").count()
}

fn rich_document() -> Pandoc {
    let callout = Block::div(
        Attr::new(
            "",
            vec!["callout".into()],
            vec![("kind".into(), "warning".into())],
        ),
        vec![para("Back up your data first.")],
    );
    let cell = |text: &str| Cell {
        attr: Attr::default(),
        align: Alignment::AlignDefault,
        row_span: 1,
        col_span: 1,
        content: vec![Block::Plain(words(text))],
    };
    let row = |cells: [&str; 3]| Row {
        attr: Attr::default(),
        cells: cells.iter().map(|text| cell(text)).collect(),
    };
    let table = Table {
        attr: Attr::default(),
        caption: Caption {
            short: None,
            long: vec![para("Engine comparison")],
        },
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignLeft,
                width: ColWidth::ColWidthDefault,
            };
            3
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row(["Engine", "Speed", "Needs TeX"])],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: vec![
                row(["embedded", "fast", "no"]),
                row(["pdflatex", "slow", "yes"]),
            ],
        }],
        foot: TableFoot {
            attr: Attr::default(),
            rows: vec![],
        },
    };
    let mut rich = words("Mixed");
    rich.extend([
        Inline::Space,
        Inline::Strong(words("bold")),
        Inline::Space,
        Inline::Emph(words("italic")),
        Inline::Space,
        Inline::code(Attr::default(), "let x = 1;".into()),
        Inline::Space,
        Inline::Strikeout(words("gone")),
        Inline::Space,
        link("https://example.org/a b", "external"),
        Inline::Space,
        link("#sec", "internal"),
        Inline::Space,
        link("javascript:alert(1)", "unsafe"),
        Inline::Note(vec![para("A footnote.")]),
    ]);
    doc(
        &[
            ("title", meta_text("Rich Report \u{2013} \u{dc}nic\u{f6}de")),
            (
                "author",
                MetaValue::MetaList(vec![meta_text("Ada Lovelace"), meta_text("Grace Hopper")]),
            ),
            ("lang", MetaValue::MetaString("de-DE".into())),
        ],
        vec![
            header(1, "intro", "Introduction"),
            Block::Para(rich),
            header(2, "sec", "Details"),
            Block::BulletList(vec![
                vec![Block::Plain(words("first"))],
                vec![
                    Block::Plain(words("second")),
                    Block::ordered_list(
                        ListAttributes {
                            start: 3,
                            style: ListNumberStyle::LowerRoman,
                            delim: ListNumberDelim::OneParen,
                        },
                        vec![vec![Block::Plain(words("nested"))]],
                    ),
                ],
            ]),
            header(3, "deep", "Deep dive"),
            Block::code_block(
                Attr::default(),
                "fn main() {\n\tprintln!(\"hi\");\n}".into(),
            ),
            Block::Table(Box::new(table)),
            callout,
            Block::Para(vec![
                span("insertion", "added text"),
                Inline::Space,
                span("deletion", "removed text"),
            ]),
            Block::HorizontalRule,
            Block::BlockQuote(vec![para("Quoted words.")]),
        ],
    )
}

/// Returns each content stream of the file.
/// Returns the page content streams, with the glyph strings decoded as
/// `text` does. The `/ToUnicode` CMaps are not content streams.
fn content_streams(pdf: &[u8]) -> Vec<String> {
    let maps = unicode_maps(&String::from_utf8_lossy(&inflate_streams(pdf)));
    raw_streams(pdf)
        .into_iter()
        .filter(|stream| {
            let names = stream.dict.matches('/').count();
            stream.dict.contains("/Filter /FlateDecode") && names == 3
        })
        .map(|stream| String::from_utf8(inflate(&pdf[stream.data])).unwrap())
        .filter(|content| !content.contains("begincmap"))
        .map(|content| decode_with(&maps, &content))
        .collect()
}

/// Returns the vertical position of each text object.
fn text_positions(pdf: &[u8]) -> Vec<f64> {
    let body = text(pdf);
    body.split(" Td ")
        .filter_map(|part| part.split_whitespace().last()?.parse().ok())
        .collect()
}

// Images, compression and the tagged structure.

const RGB_JPEG: &[u8] = include_bytes!("fixtures/rgb.jpg");

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_input = kind.to_vec();
    crc_input.extend_from_slice(data);
    out.extend(crc32(&crc_input).to_be_bytes());
    out
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// Applies PNG filter `filter` to unfiltered rows and returns the
/// scanlines with their filter bytes.
fn filter_rows(rows: &[Vec<u8>], step: usize, filter: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let zero = vec![0u8; row.len()];
        let above = if index == 0 { &zero } else { &rows[index - 1] };
        out.push(filter);
        for i in 0..row.len() {
            let left = if i >= step { row[i - step] } else { 0 };
            let corner = if i >= step { above[i - step] } else { 0 };
            let predictor = match filter {
                0 => 0,
                1 => left,
                2 => above[i],
                3 => ((u16::from(left) + u16::from(above[i])) / 2) as u8,
                _ => {
                    let p = i16::from(left) + i16::from(above[i]) - i16::from(corner);
                    let (pa, pb, pc) = (
                        (p - i16::from(left)).abs(),
                        (p - i16::from(above[i])).abs(),
                        (p - i16::from(corner)).abs(),
                    );
                    if pa <= pb && pa <= pc {
                        left
                    } else if pb <= pc {
                        above[i]
                    } else {
                        corner
                    }
                }
            };
            out.push(row[i].wrapping_sub(predictor));
        }
    }
    out
}

/// Builds a PNG file from scanlines that already have filter bytes.
fn png(
    width: u32,
    height: u32,
    depth: u8,
    color_type: u8,
    scanlines: &[u8],
    extra: &[(&[u8; 4], &[u8])],
) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = width.to_be_bytes().to_vec();
    header.extend(height.to_be_bytes());
    header.extend([depth, color_type, 0, 0, 0]);
    out.extend(png_chunk(b"IHDR", &header));
    for (kind, data) in extra {
        out.extend(png_chunk(kind, data));
    }
    out.extend(png_chunk(b"IDAT", &zlib(scanlines)));
    out.extend(png_chunk(b"IEND", b""));
    out
}

/// Builds an 8-bit PNG file from unfiltered rows, with filter `filter`.
fn png_rows(width: u32, color_type: u8, rows: &[Vec<u8>], filter: u8) -> Vec<u8> {
    let channels = match color_type {
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    };
    png(
        width,
        rows.len() as u32,
        8,
        color_type,
        &filter_rows(rows, channels, filter),
        &[],
    )
}

/// Builds the marker segments of a JPEG file without image data that the
/// engine decodes: SOI, an optional Adobe segment, the frame header, a scan
/// header and EOI.
fn jpeg(precision: u8, width: u16, height: u16, components: u8, adobe: bool) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend([0xFF, 0xE0, 0x00, 0x10]);
    out.extend(b"JFIF\0\x01\x01\x01\x00\x48\x00\x48\x00\x00");
    if adobe {
        out.extend([0xFF, 0xEE, 0x00, 0x0E]);
        out.extend(b"Adobe\x00\x64\x00\x00\x00\x00\x02");
    }
    let mut frame = vec![precision];
    frame.extend(height.to_be_bytes());
    frame.extend(width.to_be_bytes());
    frame.push(components);
    for id in 1..=components {
        frame.extend([id, 0x11, 0]);
    }
    out.extend([0xFF, 0xFF, 0xC0]);
    out.extend(((frame.len() + 2) as u16).to_be_bytes());
    out.extend(frame);
    out.extend([0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00]);
    out.extend([0x12, 0x34, 0xFF, 0x00, 0x56]);
    out.extend([0xFF, 0xD9]);
    out
}

fn image(url: &str, alt: &str, attributes: &[(&str, &str)]) -> Inline {
    Inline::image(
        Attr::new(
            "",
            vec![],
            attributes
                .iter()
                .map(|(key, value)| ((*key).into(), (*value).into()))
                .collect(),
        ),
        words(alt),
        Target::new(url, ""),
    )
}

fn media_context(files: &[(&str, &[u8])]) -> Context {
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1_700_000_000));
    for (path, contents) in files {
        context.media.insert(
            *path,
            MediaItem {
                mime_type: "application/octet-stream".into(),
                contents: contents.to_vec(),
            },
        );
    }
    context
}

fn render_with(document: &Pandoc, context: &mut Context) -> Vec<u8> {
    let pdf = write_embedded_pdf(document, &EmbeddedPdfOptions::default(), context).unwrap();
    check_structure(&pdf);
    pdf
}

/// An image object of the file: its dictionary and its stream data.
struct ImageObject {
    dict: String,
    data: Vec<u8>,
}

/// Returns each image object of the file, soft masks included.
fn image_objects(pdf: &[u8]) -> Vec<ImageObject> {
    raw_streams(pdf)
        .into_iter()
        .filter(|stream| stream.dict.contains("/Subtype /Image"))
        .map(|stream| ImageObject {
            dict: stream.dict,
            data: pdf[stream.data].to_vec(),
        })
        .collect()
}

fn fallback_codes(context: &Context) -> Vec<String> {
    context
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.code.clone())
        .collect()
}

/// Returns the numbers of the file that are not finite: `inf`, `-inf` or
/// `NaN` as a PDF token.
fn non_finite_tokens(body: &str) -> Vec<String> {
    body.split(|c: char| c.is_whitespace() || "[]<>()/".contains(c))
        .filter(|token| {
            let token = token.trim_start_matches(['-', '+']).to_ascii_lowercase();
            token == "inf" || token == "nan" || token == "infinity"
        })
        .map(str::to_owned)
        .collect()
}

fn table_of(head: Vec<Vec<Block>>, body: Vec<Vec<Vec<Block>>>) -> Block {
    let row = |cells: Vec<Vec<Block>>| Row {
        attr: Attr::default(),
        cells: cells
            .into_iter()
            .map(|content| Cell {
                attr: Attr::default(),
                align: Alignment::AlignDefault,
                row_span: 1,
                col_span: 1,
                content,
            })
            .collect(),
    };
    let columns = head.len();
    Block::Table(Box::new(Table {
        attr: Attr::default(),
        caption: Caption::default(),
        col_specs: vec![
            ColSpec {
                align: Alignment::AlignDefault,
                width: ColWidth::ColWidthDefault,
            };
            columns
        ]
        .into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row(head)],
        },
        bodies: vec![TableBody {
            attr: Attr::default(),
            row_head_columns: 0,
            head: vec![],
            body: body.into_iter().map(row).collect(),
        }],
        foot: TableFoot::default(),
    }))
}

// Wave 3A-2: the production embedded engine.

use weavon_core::{Host, ProcessOutput, ProcessRequest, Text};
use weavon_pdf::{PDF_FALLBACK_DOCUMENT_CODE, PdfFallbackMode, PdfPreset, PdfStandard};

fn codes(context: &Context) -> Vec<String> {
    context
        .diagnostics()
        .iter()
        .map(|d| d.code.clone())
        .collect()
}

fn math(kind: weavon_ast::MathType, tex: &str) -> Inline {
    Inline::Math(kind, tex.into())
}

fn raw_html(text: &str) -> Inline {
    Inline::raw_inline(Format::new("html"), text.into())
}

/// The bytes of a font pack from the source directory of the font tools,
/// if it is there.
fn pack(name: &str) -> Option<Vec<u8>> {
    std::fs::read(format!("/tmp/weavon-fonts-src/{name}")).ok()
}

/// A native-mode context whose user data directory has font packs.
fn context_with_packs(packs: &[(&str, Vec<u8>)], native: bool) -> Context {
    let mut host = PureHost::default();
    for (name, bytes) in packs {
        host.files
            .insert(format!("/data/fonts/{name}").into(), bytes.clone());
    }
    let mode = if native {
        CompatMode::Native
    } else {
        CompatMode::Pandoc
    };
    let mut context = Context::new(Box::new(host)).with_compat(mode);
    context.state.user_data_dir = Some("/data".into());
    context.set_source_date_epoch(Some(1_700_000_000));
    context
}

/// Writes `text` with the font file `bytes` as the font of `key` and
/// returns the PDF and the context.
fn pdf_with_font(key: &str, bytes: &[u8], text: &str) -> (Vec<u8>, Context) {
    let mut context = context_with_files(&[("/fonts/test-font", bytes.to_vec())]);
    let pdf = write_embedded_pdf(
        &doc(&[(key, meta_text("/fonts/test-font"))], vec![para(text)]),
        &EmbeddedPdfOptions::default(),
        &mut context,
    )
    .unwrap();
    (pdf, context)
}

/// Checks that a PDF embeds its CFF font as a CFF subset, gives the text
/// back and passes the PDF/A-2u check.
fn check_cff_subset_pdf(pdf: &[u8], context: &Context, text_in: &str) {
    check_structure(pdf);
    assert!(
        !codes(context).contains(&"W_PDF_FONT_NOT_SUBSET".to_owned()),
        "{:?}",
        codes(context)
    );
    let body = text(pdf);
    assert!(body.contains("/FontFile3 ") && body.contains("/Subtype /CIDFontType0C"));
    assert!(body.contains("/Subtype /CIDFontType0 "));
    assert!(!body.contains("/Subtype /OpenType"));
    assert_eq!(extracted_text(pdf), text_in);
    let report = weavon_pdf::check_pdf_compliance(pdf, weavon_pdf::ComplianceStandard::PdfA2u);
    assert!(report.passed, "{}", report.format_human());
    assert!(pdf.len() < 100_000, "{} bytes", pdf.len());
}

const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"100\" height=\"50\" viewBox=\"0 0 100 50\">\
<rect x=\"5\" y=\"5\" width=\"90\" height=\"40\" fill=\"#3366cc\"/>\
<defs><clipPath id=\"c\"><rect width=\"5\" height=\"10\"/></clipPath></defs>\
<g transform=\"translate(10 5)\" clip-path=\"url(#c)\"><text transform=\"translate(2 3)\" x=\"50\" y=\"30\" text-anchor=\"middle\" font-size=\"12\" fill=\"white\">Hi SVG</text></g>\
<foreignObject width=\"9\" height=\"9\"/></svg>";

/// A host that "compiles" a LaTeX fragment by writing a prepared PDF.
struct FragmentHost {
    files: BTreeMap<Text, Vec<u8>>,
    pdf: Vec<u8>,
    /// The programs that ran and the LaTeX files that were written.
    log: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    installed: &'static [&'static str],
}

impl FragmentHost {
    fn new(pdf: Vec<u8>, installed: &'static [&'static str]) -> Self {
        FragmentHost {
            files: BTreeMap::new(),
            pdf,
            log: Default::default(),
            installed,
        }
    }

    fn record(&self, entry: String) {
        if let Ok(mut log) = self.log.lock() {
            log.push(entry);
        }
    }
}

impl Host for FragmentHost {
    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, path.to_owned()))
    }

    fn write_file(&mut self, path: &str, contents: &[u8]) -> std::io::Result<()> {
        self.record(format!(
            "write {path}: {}",
            String::from_utf8_lossy(contents)
        ));
        self.files.insert(path.into(), contents.to_vec());
        Ok(())
    }

    fn create_temporary_directory(
        &mut self,
        parent: &str,
        template: &str,
    ) -> std::io::Result<Text> {
        Ok(format!("{parent}/{template}1").into())
    }

    fn remove_directory(&mut self, path: &str, _recursive: bool) -> std::io::Result<()> {
        self.files.retain(|name, _| !name.starts_with(path));
        Ok(())
    }

    fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> std::io::Result<ProcessOutput> {
        self.record(format!(
            "run {} in {}",
            request.program,
            request.working_directory.unwrap_or("")
        ));
        self.record(format!(
            "args {} env {}",
            request.arguments.join(" "),
            request
                .environment
                .iter()
                .map(|(name, value)| format!("{name}={}", value.as_deref().unwrap_or("")))
                .collect::<Vec<_>>()
                .join(" ")
        ));
        if !self.installed.contains(&request.program) {
            return Err(std::io::Error::new(std::io::ErrorKind::NotFound, "missing"));
        }
        let dir = request.working_directory.unwrap_or(".");
        self.files
            .insert(format!("{dir}/fragment.pdf").into(), self.pdf.clone());
        Ok(ProcessOutput {
            exit_code: 0,
            stdout: Vec::new(),
            stderr: Vec::new(),
        })
    }
}

/// A real PDF with one page and text, as an engine writes it.
fn fragment_pdf() -> Vec<u8> {
    let options = EmbeddedPdfOptions {
        page_size: PageSize::Custom {
            width_pt: 200.0,
            height_pt: 100.0,
        },
        margin_pt: 10.0,
        page_numbers: false,
        ..EmbeddedPdfOptions::default()
    };
    let mut context = Context::pure();
    context.set_source_date_epoch(Some(1));
    write_embedded_pdf(
        &doc(&[], vec![para("Tikz drawing")]),
        &options,
        &mut context,
    )
    .unwrap()
}

fn tikz_document(mode: Option<&str>) -> Pandoc {
    let mut meta = Vec::new();
    if let Some(mode) = mode {
        meta.push(("pdf-fallback", meta_text(mode)));
    }
    doc(
        &meta,
        vec![
            para("Before."),
            Block::raw_block(
                Format::new("latex"),
                "\\begin{tikzpicture}\\draw (0,0) -- (1,1);\\end{tikzpicture}".into(),
            ),
            para("After."),
        ],
    )
}

/// Extracts the `(x, y)` coordinates of the text object containing `needle`
/// in a decoded page content stream.
fn text_xy(stream: &str, needle: &str) -> Option<(f64, f64)> {
    let line = stream.lines().find(|line| line.contains(needle))?;
    if let Some((before, _)) = line.split_once(" Td ") {
        let mut nums = before.split_whitespace().rev();
        let y: f64 = nums.next()?.parse().ok()?;
        let x: f64 = nums.next()?.parse().ok()?;
        return Some((x, y));
    }
    if let Some((before, _)) = line.split_once(" Tm ") {
        let mut nums = before.split_whitespace().rev();
        let y: f64 = nums.next()?.parse().ok()?;
        let x: f64 = nums.next()?.parse().ok()?;
        return Some((x, y));
    }
    None
}

fn columns_div(attrs: &[(&str, &str)], blocks: Vec<Block>) -> Block {
    Block::div(
        Attr::new(
            "",
            vec!["columns".into()],
            attrs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        ),
        blocks,
    )
}

fn column_div(attrs: &[(&str, &str)], blocks: Vec<Block>) -> Block {
    Block::div(
        Attr::new(
            "",
            vec!["column".into()],
            attrs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect(),
        ),
        blocks,
    )
}

/// Computes the page-space `(x, y)` of the first text object containing `needle`
/// in a decoded content stream, applying active `q`/`Q` and `cm` transforms.
fn page_space_text_xy(stream: &str, needle: &str) -> Option<(f64, f64)> {
    let mut stack: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    for line in stream.lines() {
        let trimmed = line.trim();
        if trimmed == "q" {
            stack.push(*stack.last().unwrap());
            continue;
        }
        if trimmed == "Q" {
            if stack.len() > 1 {
                stack.pop();
            }
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("q 1 0 0 1 ")
            && let Some(coords) = rest.strip_suffix(" cm")
        {
            let parts: Vec<f64> = coords
                .split_whitespace()
                .filter_map(|p| p.parse().ok())
                .collect();
            if let [dx, dy] = parts[..] {
                let (cx, cy) = *stack.last().unwrap();
                stack.push((cx + dx, cy + dy));
                continue;
            }
        }
        if line.contains(needle) {
            let (tx, ty) = text_xy(line, needle)?;
            let (dx, dy) = *stack.last().unwrap();
            return Some((tx + dx, ty + dy));
        }
    }
    None
}

/// Returns all page-space rectangles `[x, y, w, h]` emitted via `re` in a
/// decoded or raw page content stream (respecting `q`/`Q` + translation `cm`).
fn page_space_rects(stream: &str) -> Vec<[f64; 4]> {
    let vals = parse_pdf_values(stream);
    let mut args: Vec<PdfVal> = Vec::new();
    let mut ctm: Vec<(f64, f64)> = vec![(0.0, 0.0)];
    let mut rects = Vec::new();
    for val in vals {
        let is_op = match &val {
            PdfVal::Word(w) => {
                w.parse::<f64>().is_err() && !matches!(w.as_str(), "true" | "false" | "null")
            }
            _ => false,
        };
        if !is_op {
            args.push(val);
            continue;
        }
        let PdfVal::Word(op) = val else {
            unreachable!()
        };
        match op.as_str() {
            "q" => ctm.push(*ctm.last().unwrap()),
            "Q" => {
                if ctm.len() > 1 {
                    ctm.pop();
                }
            }
            "cm" if args.len() == 6 => {
                if let (Some(e), Some(f)) = (args[4].as_f64(), args[5].as_f64()) {
                    let top = ctm.last_mut().unwrap();
                    top.0 += e;
                    top.1 += f;
                }
            }
            "re" if args.len() == 4 => {
                if let (Some(x), Some(y), Some(w), Some(h)) = (
                    args[0].as_f64(),
                    args[1].as_f64(),
                    args[2].as_f64(),
                    args[3].as_f64(),
                ) {
                    let (dx, dy) = *ctm.last().unwrap();
                    rects.push([x + dx, y + dy, w, h]);
                }
            }
            _ => {}
        }
        args.clear();
    }
    rects
}

/// A native-mode context whose host has the given files.
fn context_with_files(files: &[(&str, Vec<u8>)]) -> Context {
    let mut host = PureHost::default();
    for (path, bytes) in files {
        host.files.insert((*path).into(), bytes.clone());
    }
    let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    context.set_source_date_epoch(Some(1_700_000_000));
    context
}

/// Returns the text that the PDF reader extracts.
fn extracted_text(pdf: &[u8]) -> String {
    let read = weavon_pdf::read_pdf(
        pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .expect("the reader opens the PDF");
    weavon_core::shared::stringify_blocks(&read.blocks).into_string()
}

#[path = "embedded_pdf/archive_rules.rs"]
mod archive_rules;
#[path = "embedded_pdf/assembled_tags.rs"]
mod assembled_tags;
#[path = "embedded_pdf/assembly.rs"]
mod assembly;
#[path = "embedded_pdf/cjk_math_color.rs"]
mod cjk_math_color;
#[path = "embedded_pdf/code_and_svg.rs"]
mod code_and_svg;
#[path = "embedded_pdf/column_regressions.rs"]
mod column_regressions;
#[path = "embedded_pdf/columns_and_checkboxes.rs"]
mod columns_and_checkboxes;
#[path = "embedded_pdf/css_inbox.rs"]
mod css_inbox;
#[path = "embedded_pdf/css_paged_media.rs"]
mod css_paged_media;
#[path = "embedded_pdf/css_probes.rs"]
mod css_probes;
#[path = "embedded_pdf/document.rs"]
mod document;
#[path = "embedded_pdf/float_placement.rs"]
mod float_placement;
#[path = "embedded_pdf/font_collections.rs"]
mod font_collections;
#[path = "embedded_pdf/fonts_math_and_svg.rs"]
mod fonts_math_and_svg;
#[path = "embedded_pdf/footnotes.rs"]
mod footnotes;
#[path = "embedded_pdf/fragments.rs"]
mod fragments;
#[path = "embedded_pdf/graphics_rules.rs"]
mod graphics_rules;
#[path = "embedded_pdf/html.rs"]
mod html;
#[path = "embedded_pdf/image_budget.rs"]
mod image_budget;
#[path = "embedded_pdf/images.rs"]
mod images;
#[path = "embedded_pdf/images_and_bates.rs"]
mod images_and_bates;
#[path = "embedded_pdf/line_breaking.rs"]
mod line_breaking;
#[path = "embedded_pdf/metadata_schemas.rs"]
mod metadata_schemas;
#[path = "embedded_pdf/multicol.rs"]
mod multicol;
#[path = "embedded_pdf/named_pages.rs"]
mod named_pages;
#[path = "embedded_pdf/office_slides_sheets_svg.rs"]
mod office_slides_sheets_svg;
#[path = "embedded_pdf/scripts_and_fonts.rs"]
mod scripts_and_fonts;
#[path = "embedded_pdf/tables_and_toc.rs"]
mod tables_and_toc;
#[path = "embedded_pdf/tagging.rs"]
mod tagging;
#[path = "embedded_pdf/threads.rs"]
mod threads;
#[path = "embedded_pdf/word_layout.rs"]
mod word_layout;
#[path = "embedded_pdf/word_verapdf.rs"]
mod word_verapdf;
