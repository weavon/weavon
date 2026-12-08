//! Input format detection from content (ADR 34 item 6).
//!
//! In native mode, standard input with no `-f` gets its format from
//! [`sniff_format`]. The function reads only the bytes that it gets. It
//! looks at the start of the input and at the entry names of a ZIP archive,
//! within fixed limits.

use crate::{Error, Text};

/// Returns `true` when raw non-UTF-8 input bytes start with a binary document
/// magic header that a text reader must reject with [`Error::InputNotText`].
///
/// The checked headers match Pandoc 3.14:
/// - ZIP local file header (`PK\x03\x04`, covering DOCX, ODT, EPUB, PPTX, XLSX)
/// - PDF header (`%PDF-`)
/// - OLE2 Compound File Binary Format (`\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1`, covering DOC, XLS, PPT)
/// - DjVu (`AT&TFORM` + 4 bytes + `DJV`)
pub fn is_binary_input(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
        || bytes.starts_with(b"%PDF-")
        || bytes.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1")
        || (bytes.len() >= 15 && bytes.starts_with(b"AT&TFORM") && &bytes[12..15] == b"DJV")
}

/// Builds the [`Error::InputNotText`] error for a text reader that received
/// binary data from `name` (or standard input when `name` is empty).
pub fn input_not_text_error(name: &str) -> Error {
    let source: Text = if name.is_empty() {
        Text::from("stdin")
    } else {
        format!("file '{name}'").into()
    };
    Error::InputNotText(source)
}

/// Builds an [`Error::InputNotText`] error (exit 95) for native mode that names
/// both the input source and the binary format the bytes resemble.
pub fn input_not_text_with_format(name: &str, format: &str) -> Error {
    let source: Text = if name.is_empty() {
        format!("stdin (looks like {format})").into()
    } else {
        format!("file '{name}' (looks like {format})").into()
    };
    Error::InputNotText(source)
}

/// Decodes UTF-32 or UTF-16 input that begins with a byte order mark into a
/// UTF-8 [`String`], rejecting malformed sequences or embedded NUL characters.
///
/// Checked in order: UTF-32 LE (`FF FE 00 00`), UTF-32 BE (`00 00 FE FF`),
/// UTF-16 LE (`FF FE`), UTF-16 BE (`FE FF`). Returns `None` if no Unicode BOM
/// is present or if the payload is not valid UTF-32/UTF-16 text.
pub fn decode_unicode_bom(bytes: &[u8]) -> Option<String> {
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE\x00\x00") {
        return decode_utf32(rest, u32::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\x00\x00\xFE\xFF") {
        return decode_utf32(rest, u32::from_be_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFF\xFE") {
        return decode_utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(b"\xFE\xFF") {
        return decode_utf16(rest, u16::from_be_bytes);
    }
    None
}

fn decode_utf32(rest: &[u8], decode_word: fn([u8; 4]) -> u32) -> Option<String> {
    if !rest.len().is_multiple_of(4) {
        return None;
    }
    let mut out = String::with_capacity(rest.len() / 4);
    for chunk in rest.chunks_exact(4) {
        let code = decode_word([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let ch = char::from_u32(code)?;
        if ch == '\0' {
            return None;
        }
        out.push(ch);
    }
    Some(out)
}

fn decode_utf16(rest: &[u8], decode_unit: fn([u8; 2]) -> u16) -> Option<String> {
    if !rest.len().is_multiple_of(2) {
        return None;
    }
    let units = rest
        .chunks_exact(2)
        .map(|pair| decode_unit([pair[0], pair[1]]));
    let mut out = String::with_capacity(rest.len() / 2);
    for decoded in char::decode_utf16(units) {
        let ch = decoded.ok()?;
        if ch == '\0' {
            return None;
        }
        out.push(ch);
    }
    Some(out)
}

/// Detects whether raw bytes passed to a native-mode text reader look like
/// non-text binary data, returning a short human-readable description of the
/// detected format.
///
/// Call [`decode_unicode_bom`] before this function so UTF-16 and UTF-32 files
/// with a byte order mark are decoded as text rather than rejected. Valid 8-bit
/// text encodings (Latin-1, Windows-1252, Shift JIS, GB18030, EUC-KR, KOI8-R,
/// Big5) return `None`.
pub fn detect_binary_format(bytes: &[u8]) -> Option<&'static str> {
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    if body.is_empty() {
        return None;
    }
    let is_valid_utf8 = std::str::from_utf8(body).is_ok();
    let has_nul = body.contains(&0);

    if let Some(format) = detect_binary_magic(body, is_valid_utf8, has_nul) {
        return Some(format);
    }

    if has_nul {
        if let Some(enc) = detect_nobom_utf32(body) {
            return Some(enc);
        }
        if let Some(enc) = detect_nobom_utf16(body) {
            return Some(enc);
        }
        return Some("binary data (contains NUL bytes)");
    }

    if !is_valid_utf8 {
        let sample = &body[..body.len().min(8192)];
        let c0_count = sample
            .iter()
            .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | 0x1B))
            .count();
        if c0_count > 0 && c0_count.saturating_mul(100) >= sample.len().max(1) {
            return Some("binary data");
        }
    }

    None
}

fn detect_binary_magic(body: &[u8], is_valid_utf8: bool, has_nul: bool) -> Option<&'static str> {
    let non_text_bytes = !is_valid_utf8 || has_nul;

    if body.starts_with(b"PK\x03\x04") {
        return Some(match sniff_zip(body).format {
            "docx" => "DOCX document",
            "odt" => "ODT document",
            "epub" => "EPUB document",
            "pptx" => "PPTX presentation",
            "xlsx" => "XLSX spreadsheet",
            _ => "ZIP archive",
        });
    }
    if body.starts_with(b"PK\x05\x06")
        || body.starts_with(b"PK\x07\x08")
        || body.starts_with(b"PK\x01\x02")
    {
        return Some("ZIP archive");
    }
    if body.starts_with(b"\x1F\x8B\x08") || (body.starts_with(b"\x1F\x8B") && non_text_bytes) {
        return Some("gzip archive");
    }
    if body.len() >= 10
        && body.starts_with(b"BZh")
        && (b'1'..=b'9').contains(&body[3])
        && (&body[4..10] == b"1AY&SY" || &body[4..10] == b"\x17rE8P\x90")
    {
        return Some("bzip2 archive");
    }
    if body.starts_with(b"\xFD7zXZ\x00") {
        return Some("XZ archive");
    }
    if body.starts_with(b"\x28\xB5\x2F\xFD") {
        return Some("Zstandard archive");
    }
    if body.starts_with(b"7z\xBC\xAF\x27\x1C") {
        return Some("7-Zip archive");
    }
    if body.starts_with(b"Rar!\x1A\x07\x00") || body.starts_with(b"Rar!\x1A\x07\x01\x00") {
        return Some("RAR archive");
    }
    if body.starts_with(b"\x89PNG\r\n\x1A\n") {
        return Some("PNG image");
    }
    if body.starts_with(b"\xFF\xD8\xFF") {
        return Some("JPEG image");
    }
    if (body.starts_with(b"GIF87a") || body.starts_with(b"GIF89a")) && non_text_bytes {
        return Some("GIF image");
    }
    if body.starts_with(b"II*\x00") || body.starts_with(b"MM\x00*") {
        return Some("TIFF image");
    }
    if body.len() >= 12 && body.starts_with(b"RIFF") {
        match &body[8..12] {
            b"WEBP" => return Some("WebP image"),
            b"WAVE" => return Some("WAV audio"),
            b"AVI " => return Some("AVI video"),
            _ => {}
        }
    }
    if body.len() >= 14 && body.starts_with(b"BM") && non_text_bytes {
        return Some("BMP image");
    }
    if body.len() >= 6 && body.starts_with(b"\x00\x00\x01\x00") && non_text_bytes {
        return Some("ICO image");
    }
    let trimmed = body.trim_ascii_start();
    if trimmed.starts_with(b"%PDF-")
        && (trimmed.get(5).is_some_and(u8::is_ascii_digit) || non_text_bytes)
    {
        return Some("PDF document");
    }
    if body.starts_with(b"%PDF") && !is_valid_utf8 {
        return Some("PDF document");
    }
    if non_text_bytes
        && body[..body.len().min(1024)]
            .windows(5)
            .any(|w| w == b"%PDF-")
    {
        return Some("PDF document");
    }
    if body.starts_with(b"%!PS-Adobe-") && non_text_bytes {
        return Some("PostScript");
    }
    if body.starts_with(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1") {
        return Some("Microsoft Office (OLE2) document");
    }
    if body.len() >= 15 && body.starts_with(b"AT&TFORM") && &body[12..15] == b"DJV" {
        return Some("DjVu document");
    }
    if body.starts_with(b"SQLite format 3\x00") {
        return Some("SQLite database");
    }
    if body.starts_with(b"\x7FELF") {
        return Some("ELF executable");
    }
    if body.starts_with(b"\xCF\xFA\xED\xFE")
        || body.starts_with(b"\xCE\xFA\xED\xFE")
        || body.starts_with(b"\xFE\xED\xFA\xCF")
        || body.starts_with(b"\xFE\xED\xFA\xCE")
    {
        return Some("Mach-O executable");
    }
    if body.len() >= 8 && body.starts_with(b"\xCA\xFE\xBA\xBE") {
        let count_or_version = u32::from_be_bytes([body[4], body[5], body[6], body[7]]);
        return Some(if count_or_version >= 45 {
            "Java class file"
        } else {
            "Mach-O universal binary"
        });
    }
    if body.len() >= 4 && body.starts_with(b"MZ") && non_text_bytes {
        return Some("Windows PE executable");
    }
    if body.starts_with(b"\x00asm") {
        return Some("WebAssembly binary");
    }
    if body.len() >= 5 && body.starts_with(b"ID3") && body[3] <= 4 && body[4] == 0 {
        return Some("MP3 audio");
    }
    if (body.starts_with(b"\xFF\xFB")
        || body.starts_with(b"\xFF\xF3")
        || body.starts_with(b"\xFF\xF2"))
        && non_text_bytes
    {
        return Some("MP3 audio");
    }
    if body.len() >= 12
        && &body[4..8] == b"ftyp"
        && u32::from_be_bytes([body[0], body[1], body[2], body[3]]) >= 8
    {
        return Some("MP4 media");
    }
    if body.starts_with(b"OggS\x00") {
        return Some("Ogg media");
    }
    if body.starts_with(b"fLaC") && non_text_bytes {
        return Some("FLAC audio");
    }
    if body.starts_with(b"wOFF") && non_text_bytes {
        return Some("WOFF font");
    }
    if body.starts_with(b"wOF2") && non_text_bytes {
        return Some("WOFF2 font");
    }
    if body.starts_with(b"\x00\x01\x00\x00") && non_text_bytes {
        return Some("TrueType font");
    }
    if body.starts_with(b"OTTO\x00") {
        return Some("OpenType font");
    }

    None
}

fn is_text_ascii(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\r' | 0x20..=0x7E)
}

fn detect_nobom_utf32(body: &[u8]) -> Option<&'static str> {
    if body.len() < 8 || !body.len().is_multiple_of(4) {
        return None;
    }
    let sample_len = (body.len().min(512) / 4) * 4;
    let sample = &body[..sample_len];
    let chunks = sample.len() / 4;
    let le_ok = sample.chunks_exact(4).all(|c| c[2] == 0 && c[3] == 0)
        && sample
            .chunks_exact(4)
            .filter(|c| c[1] == 0 && is_text_ascii(c[0]))
            .count()
            * 4
            >= chunks * 3
        && decode_utf32(body, u32::from_le_bytes).is_some();
    if le_ok {
        return Some("UTF-32LE without BOM");
    }
    let be_ok = sample.chunks_exact(4).all(|c| c[0] == 0 && c[1] == 0)
        && sample
            .chunks_exact(4)
            .filter(|c| c[2] == 0 && is_text_ascii(c[3]))
            .count()
            * 4
            >= chunks * 3
        && decode_utf32(body, u32::from_be_bytes).is_some();
    if be_ok {
        return Some("UTF-32BE without BOM");
    }
    None
}

fn detect_nobom_utf16(body: &[u8]) -> Option<&'static str> {
    if body.len() < 4 || !body.len().is_multiple_of(2) {
        return None;
    }
    let sample_len = (body.len().min(512) / 2) * 2;
    let sample = &body[..sample_len];
    let pairs = sample.len() / 2;
    let le_ascii = sample
        .chunks_exact(2)
        .filter(|p| p[1] == 0 && is_text_ascii(p[0]))
        .count();
    if le_ascii * 4 >= pairs * 3 && decode_utf16(body, u16::from_le_bytes).is_some() {
        return Some("UTF-16LE without BOM");
    }
    let be_ascii = sample
        .chunks_exact(2)
        .filter(|p| p[0] == 0 && is_text_ascii(p[1]))
        .count();
    if be_ascii * 4 >= pairs * 3 && decode_utf16(body, u16::from_be_bytes).is_some() {
        return Some("UTF-16BE without BOM");
    }
    None
}

/// How sure [`sniff_format`] is about its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SniffConfidence {
    /// A signature that identifies the format, for example a ZIP entry or a
    /// root element.
    High,
    /// A typical construct of the format that another format can also have.
    Medium,
    /// No signature matched. The result is `markdown`.
    Fallback,
}

/// The result of [`sniff_format`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SniffedFormat {
    /// The Pandoc reader name, for example `docx` or `latex`.
    pub format: &'static str,
    /// How sure the result is.
    pub confidence: SniffConfidence,
    /// The signature that matched, for messages.
    pub reason: &'static str,
}

impl SniffedFormat {
    fn new(format: &'static str, confidence: SniffConfidence, reason: &'static str) -> Self {
        SniffedFormat {
            format,
            confidence,
            reason,
        }
    }

    fn high(format: &'static str, reason: &'static str) -> Self {
        Self::new(format, SniffConfidence::High, reason)
    }

    fn medium(format: &'static str, reason: &'static str) -> Self {
        Self::new(format, SniffConfidence::Medium, reason)
    }

    fn fallback(reason: &'static str) -> Self {
        Self::new("markdown", SniffConfidence::Fallback, reason)
    }
}

/// The number of bytes at the start of a text input that the sniffer reads.
const TEXT_PREFIX: usize = 64 * 1024;
/// The number of lines at the start of a text input that the sniffer reads.
const MAX_LINES: usize = 400;
/// The largest number of ZIP entries that the sniffer reads.
const MAX_ZIP_ENTRIES: usize = 4096;

/// Returns the input format of `bytes`.
///
/// The checks run in this order:
///
/// 1. A ZIP archive (`PK\x03\x04` or the empty archive `PK\x05\x06`): its
///    entry names and its `mimetype` entry identify `docx`, `epub`, `odt`,
///    `pptx` and `xlsx`.
/// 2. `%PDF-` at byte 0: `pdf`. Text that only mentions `%PDF-` is not PDF.
/// 3. `{\rtf`: `rtf`.
/// 4. Text after a byte order mark and white space: JSON (`json`, `ipynb`,
///    `csljson`), then markup with `<` (`html`, `docbook`, `jats`, `tei`,
///    `opml`, `fb2`, `xml`), then line signatures of `latex`, `bibtex`,
///    `org`, `man`, `typst`, `rst` and `mediawiki`.
/// 5. Else `markdown` with [`SniffConfidence::Fallback`].
pub fn sniff_format(bytes: &[u8]) -> SniffedFormat {
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return sniff_zip(bytes);
    }
    if bytes.starts_with(b"%PDF-") {
        return SniffedFormat::high("pdf", "starts with %PDF-");
    }
    let prefix = &bytes[..bytes.len().min(TEXT_PREFIX)];
    let prefix = prefix.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(prefix);
    let text = String::from_utf8_lossy(prefix);
    let text = text.trim_start();
    if text.starts_with("{\\rtf") {
        return SniffedFormat::high("rtf", "starts with {\\rtf");
    }
    if let Some(found) = sniff_json(text) {
        return found;
    }
    if text.starts_with('<')
        && let Some(found) = sniff_markup(text)
    {
        return found;
    }
    sniff_lines(text).unwrap_or_else(|| SniffedFormat::fallback("no format signature"))
}

// ---------------------------------------------------------------------------
// ZIP archives

fn read_u16(bytes: &[u8], at: usize) -> Option<usize> {
    let pair = bytes.get(at..at.checked_add(2)?)?;
    Some(usize::from(u16::from_le_bytes([pair[0], pair[1]])))
}

fn read_u32(bytes: &[u8], at: usize) -> Option<usize> {
    let quad = bytes.get(at..at.checked_add(4)?)?;
    usize::try_from(u32::from_le_bytes([quad[0], quad[1], quad[2], quad[3]])).ok()
}

/// The entry names of an archive, and the text of a stored `mimetype` entry.
#[derive(Default)]
struct ZipEntries<'a> {
    names: Vec<&'a [u8]>,
    mimetype: Option<&'a [u8]>,
}

/// Reads the local file headers from the start of the archive. The walk
/// stops at an entry with a data descriptor, because its header has no size.
fn read_local_headers<'a>(bytes: &'a [u8], entries: &mut ZipEntries<'a>) {
    let mut rest = bytes;
    while entries.names.len() < MAX_ZIP_ENTRIES && rest.starts_with(b"PK\x03\x04") {
        let (Some(flags), Some(method), Some(size), Some(name_len), Some(extra_len)) = (
            read_u16(rest, 6),
            read_u16(rest, 8),
            read_u32(rest, 18),
            read_u16(rest, 26),
            read_u16(rest, 28),
        ) else {
            return;
        };
        let name_end = 30 + name_len;
        let Some(name) = rest.get(30..name_end) else {
            return;
        };
        entries.names.push(name);
        let data_start = name_end + extra_len;
        let data_end = data_start.saturating_add(size);
        if name == b"mimetype" && method == 0 {
            entries.mimetype = rest.get(data_start..data_end);
        }
        if flags & 0x0008 != 0 {
            return;
        }
        let Some(next) = rest.get(data_end..) else {
            return;
        };
        rest = next;
    }
}

/// Reads the entry names of the central directory at the end of the archive.
fn read_central_directory<'a>(bytes: &'a [u8], entries: &mut ZipEntries<'a>) {
    // The end record is 22 bytes plus a comment of at most 65535 bytes.
    let search_from = bytes.len().saturating_sub(22 + 0xFFFF);
    let Some(end) = bytes
        .get(search_from..)
        .unwrap_or_default()
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .map(|position| search_from + position)
    else {
        return;
    };
    let (Some(count), Some(start)) = (read_u16(bytes, end + 10), read_u32(bytes, end + 16)) else {
        return;
    };
    let Some(mut rest) = bytes.get(start..) else {
        return;
    };
    for _ in 0..count.min(MAX_ZIP_ENTRIES) {
        if !rest.starts_with(b"PK\x01\x02") {
            return;
        }
        let (Some(name_len), Some(extra_len), Some(comment_len)) =
            (read_u16(rest, 28), read_u16(rest, 30), read_u16(rest, 32))
        else {
            return;
        };
        let Some(name) = rest.get(46..46 + name_len) else {
            return;
        };
        if !entries.names.contains(&name) {
            entries.names.push(name);
        }
        let Some(next) = rest.get(46 + name_len + extra_len + comment_len..) else {
            return;
        };
        rest = next;
    }
}

fn sniff_zip(bytes: &[u8]) -> SniffedFormat {
    let mut entries = ZipEntries::default();
    read_local_headers(bytes, &mut entries);
    read_central_directory(bytes, &mut entries);
    let has = |name: &[u8]| entries.names.contains(&name);
    let mimetype = entries.mimetype.map(<[u8]>::trim_ascii);
    if mimetype == Some(b"application/epub+zip".as_slice()) {
        return SniffedFormat::high("epub", "ZIP mimetype application/epub+zip");
    }
    if mimetype == Some(b"application/vnd.oasis.opendocument.text".as_slice()) {
        return SniffedFormat::high(
            "odt",
            "ZIP mimetype application/vnd.oasis.opendocument.text",
        );
    }
    if has(b"word/document.xml") {
        return SniffedFormat::high("docx", "ZIP entry word/document.xml");
    }
    if has(b"ppt/presentation.xml") {
        return SniffedFormat::high("pptx", "ZIP entry ppt/presentation.xml");
    }
    if has(b"xl/workbook.xml") {
        return SniffedFormat::high("xlsx", "ZIP entry xl/workbook.xml");
    }
    if has(b"META-INF/container.xml") {
        return SniffedFormat::high("epub", "ZIP entry META-INF/container.xml");
    }
    if entries.names.is_empty() {
        return SniffedFormat::fallback("empty ZIP archive");
    }
    SniffedFormat::fallback("ZIP archive of an unknown kind")
}

// ---------------------------------------------------------------------------
// JSON

fn sniff_json(text: &str) -> Option<SniffedFormat> {
    if text.starts_with('{') {
        if text.contains("\"pandoc-api-version\"") {
            return Some(SniffedFormat::high("json", "JSON with pandoc-api-version"));
        }
        if text.contains("\"nbformat\"") && text.contains("\"cells\"") {
            return Some(SniffedFormat::high("ipynb", "JSON with nbformat and cells"));
        }
        if text.contains("\"blocks\"") && text.contains("\"meta\"") {
            return Some(SniffedFormat::medium("json", "JSON with blocks and meta"));
        }
        return None;
    }
    let rest = text.strip_prefix('[')?.trim_start();
    if rest.starts_with('{') && text.contains("\"id\"") && text.contains("\"type\"") {
        return Some(SniffedFormat::high(
            "csljson",
            "JSON array with id and type",
        ));
    }
    None
}

// ---------------------------------------------------------------------------
// Markup

fn is_html_element(name: &str) -> bool {
    matches!(
        name,
        "html"
            | "head"
            | "body"
            | "div"
            | "p"
            | "article"
            | "main"
            | "table"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "section"
            | "header"
            | "nav"
            | "span"
            | "ul"
            | "ol"
            | "meta"
            | "link"
            | "title"
            | "style"
            | "script"
            | "a"
            | "img"
            | "pre"
            | "blockquote"
    )
}

/// Returns the text after a construct that ends with `end`.
fn skip_past<'a>(text: &'a str, end: &str) -> &'a str {
    text.split_once(end).map_or("", |(_, after)| after)
}

/// Returns the name of the first element, after the XML declaration,
/// processing instructions, comments and the document type declaration.
/// Also returns the document type declaration.
fn root_element(mut text: &str) -> (Option<&str>, Option<&str>) {
    let mut doctype = None;
    loop {
        text = text.trim_start();
        if text.starts_with("<?") {
            text = skip_past(text, "?>");
        } else if text.starts_with("<!--") {
            text = skip_past(text, "-->");
        } else if text
            .get(..9)
            .is_some_and(|start| start.eq_ignore_ascii_case("<!doctype"))
        {
            let mut scanner = crate::shared::xml_scan::Scanner::new(text.as_bytes());
            if scanner.read().is_err() {
                return (None, Some(text));
            }
            let end = scanner.position();
            doctype = text.get(..end);
            text = text.get(end..).unwrap_or("");
        } else {
            break;
        }
    }
    let name = text.strip_prefix('<').map(|rest| {
        let end = rest
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(rest.len());
        rest.get(..end).unwrap_or(rest)
    });
    (name.filter(|name| !name.is_empty()), doctype)
}

/// Returns the declaration header of a `<!DOCTYPE ...>` before any unquoted
/// `[` that begins an internal DTD subset.
fn doctype_header(doctype: &str) -> &str {
    let mut quote: Option<u8> = None;
    for (i, &b) in doctype.as_bytes().iter().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if matches!(b, b'"' | b'\'') => quote = Some(b),
            None if b == b'[' => return doctype.get(..i).unwrap_or(doctype),
            None => {}
        }
    }
    doctype
}

fn sniff_markup(text: &str) -> Option<SniffedFormat> {
    let (root, doctype) = root_element(text);
    let doctype_lower = doctype
        .map(doctype_header)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let has_declaration = text.starts_with("<?xml");
    if doctype_lower.starts_with("<!doctype html") {
        return Some(SniffedFormat::high("html", "HTML document type"));
    }
    let root = root?;
    // The local name, without a namespace prefix such as `db:`.
    let local = root.rsplit(':').next().unwrap_or(root);
    let jats = doctype_lower.contains("jats")
        || doctype_lower.contains("nlm")
        || text.contains("<article-meta")
        || text.contains("dtd-version=");
    let docbook =
        doctype_lower.contains("docbook") || text.contains("http://docbook.org/ns/docbook");
    match local {
        "TEI" | "teiCorpus" => Some(SniffedFormat::high("tei", "root element TEI")),
        "opml" => Some(SniffedFormat::high("opml", "root element opml")),
        "FictionBook" => Some(SniffedFormat::high("fb2", "root element FictionBook")),
        "Pandoc" => Some(SniffedFormat::high("xml", "root element Pandoc")),
        "article" if jats => Some(SniffedFormat::high("jats", "article with JATS markers")),
        "article" | "book" | "chapter" | "section" | "set" if docbook => Some(SniffedFormat::high(
            "docbook",
            "root element with the DocBook namespace",
        )),
        "book" | "chapter" | "refentry" if has_declaration => Some(SniffedFormat::medium(
            "docbook",
            "XML root element of DocBook",
        )),
        "article" if has_declaration => {
            Some(SniffedFormat::medium("docbook", "XML article element"))
        }
        "html" => Some(SniffedFormat::high("html", "root element html")),
        _ if is_html_element(&local.to_ascii_lowercase()) => {
            Some(SniffedFormat::medium("html", "leading HTML element"))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Line signatures

fn is_bibtex_type(name: &str) -> bool {
    matches!(
        name,
        "article"
            | "book"
            | "booklet"
            | "conference"
            | "inbook"
            | "incollection"
            | "inproceedings"
            | "manual"
            | "mastersthesis"
            | "misc"
            | "online"
            | "phdthesis"
            | "proceedings"
            | "report"
            | "techreport"
            | "thesis"
            | "unpublished"
            | "string"
            | "preamble"
            | "comment"
    )
}

/// Returns `true` for a BibTeX entry start such as `@article{key,`.
fn is_bibtex_entry(line: &str) -> bool {
    let Some(rest) = line.strip_prefix('@') else {
        return false;
    };
    let end = rest
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(rest.len());
    let (kind, after) = rest.split_at(end);
    is_bibtex_type(&kind.to_ascii_lowercase()) && after.trim_start().starts_with(['{', '('])
}

/// Returns `true` for an Org keyword line such as `#+TITLE: x`.
fn is_org_keyword(line: &str) -> bool {
    let Some(rest) = line.strip_prefix("#+") else {
        return false;
    };
    let upper = rest.to_ascii_uppercase();
    [
        "TITLE:",
        "AUTHOR:",
        "OPTIONS:",
        "DATE:",
        "BEGIN_SRC",
        "STARTUP:",
    ]
    .iter()
    .any(|keyword| upper.starts_with(keyword))
}

/// Returns `true` for a line of one repeated punctuation character, at least
/// three long, as under an RST or setext heading.
fn is_underline(line: &str, chars: &[char]) -> bool {
    let line = line.trim_end();
    let mut iter = line.chars();
    let Some(first) = iter.next() else {
        return false;
    };
    chars.contains(&first) && line.len() >= 3 && iter.all(|c| c == first)
}

/// Returns `true` for an RST explicit markup line such as `.. note::` or
/// `.. _label:`.
fn is_rst_directive(line: &str) -> bool {
    let Some(rest) = line.strip_prefix(".. ") else {
        return false;
    };
    rest.starts_with('_')
        || rest.starts_with('[')
        || rest.starts_with('|')
        || rest
            .split_once("::")
            .is_some_and(|(head, _)| head.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
}

/// Returns `true` for a MediaWiki heading such as `== Title ==`.
fn is_wiki_heading(line: &str) -> bool {
    let line = line.trim_end();
    let level = line.chars().take_while(|c| *c == '=').count();
    (2..=6).contains(&level)
        && line.len() > 2 * level
        && line.ends_with(&"=".repeat(level))
        && line.get(level..).is_some_and(|s| s.starts_with(' '))
}

fn sniff_lines(text: &str) -> Option<SniffedFormat> {
    let lines: Vec<&str> = text.lines().take(MAX_LINES).collect();
    let any = |test: &dyn Fn(&str) -> bool| lines.iter().any(|line| test(line));

    if any(&|line| line.starts_with("\\documentclass")) {
        return Some(SniffedFormat::high("latex", "\\documentclass"));
    }
    if any(&|line| {
        line.starts_with("\\begin{document}")
            || line.starts_with("\\usepackage")
            || line.starts_with("\\section{")
            || line.starts_with("\\chapter{")
    }) {
        return Some(SniffedFormat::medium(
            "latex",
            "LaTeX command at a line start",
        ));
    }
    let first_entry = lines
        .iter()
        .find(|line| !line.trim().is_empty() && !line.starts_with('%'));
    if first_entry.is_some_and(|line| is_bibtex_entry(line)) {
        return Some(SniffedFormat::high("bibtex", "BibTeX entry"));
    }
    if any(&is_org_keyword) {
        return Some(SniffedFormat::high("org", "Org keyword line"));
    }
    if any(&|line| line.trim() == ":PROPERTIES:") && any(&|line| line.starts_with("* ")) {
        return Some(SniffedFormat::medium(
            "org",
            "Org heading with a property drawer",
        ));
    }
    let roff = |line: &str| line.starts_with(".\\\"") || line.starts_with("'\\\"");
    let man_line = lines.iter().find(|line| !roff(line) && !line.is_empty());
    if man_line.is_some_and(|line| line.starts_with(".TH ")) {
        return Some(SniffedFormat::high("man", ".TH macro"));
    }
    if man_line.is_some_and(|line| line.starts_with(".SH ")) {
        return Some(SniffedFormat::medium("man", ".SH macro"));
    }
    if any(&|line| {
        ["#set ", "#show ", "#import ", "#let "]
            .iter()
            .any(|keyword| line.starts_with(keyword))
    }) {
        return Some(SniffedFormat::medium("typst", "Typst code line"));
    }
    if any(&is_rst_directive) {
        let underline = lines.windows(2).any(|pair| {
            !pair[0].trim().is_empty() && is_underline(pair[1], &['=', '-', '~', '^', '*'])
        });
        return Some(if underline {
            SniffedFormat::high("rst", "RST directive and heading underline")
        } else {
            SniffedFormat::medium("rst", "RST directive")
        });
    }
    if any(&is_wiki_heading) && (text.contains("[[") || text.contains("'''")) {
        return Some(SniffedFormat::medium(
            "mediawiki",
            "MediaWiki heading and markup",
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Makes a ZIP archive with stored entries. With `descriptor`, each local
    /// header has the data descriptor flag and no size, so only the central
    /// directory gives the names.
    fn zip(entries: &[(&str, &[u8])], descriptor: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let flags: u16 = if descriptor { 0x0008 } else { 0 };
            let size = if descriptor { 0 } else { data.len() as u32 };
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&flags.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // stored
            out.extend_from_slice(&[0; 8]); // time, date, crc
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&[20, 0, 20, 0]);
            central.extend_from_slice(&flags.to_le_bytes());
            central.extend_from_slice(&[0; 14]); // method, time, date, crc, sizes...
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]); // extra, comment, disk, attributes
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let central_offset = out.len() as u32;
        let central_size = central.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&central_size.to_le_bytes());
        out.extend_from_slice(&central_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    fn format_of(bytes: &[u8]) -> &'static str {
        sniff_format(bytes).format
    }

    fn check(text: &str, format: &str, confidence: SniffConfidence) {
        let found = sniff_format(text.as_bytes());
        assert_eq!(
            (found.format, found.confidence),
            (format, confidence),
            "{text:?}"
        );
        assert!(!found.reason.is_empty());
    }

    #[test]
    fn the_test_archive_has_the_central_directory_layout() {
        // A central directory header has 46 bytes before its name.
        let archive = zip(&[("a", b"x")], false);
        let central = archive
            .windows(4)
            .position(|window| window == b"PK\x01\x02")
            .unwrap();
        assert_eq!(&archive[central + 46..central + 47], b"a");
        assert_eq!(read_u16(&archive, central + 28), Some(1));
        assert_eq!(read_u32(&archive, central + 42), Some(0));
    }

    #[test]
    fn identifies_office_archives_by_entry_names() {
        let xml: &[u8] = b"<x/>";
        for (entry, format) in [
            ("word/document.xml", "docx"),
            ("ppt/presentation.xml", "pptx"),
            ("xl/workbook.xml", "xlsx"),
        ] {
            for descriptor in [false, true] {
                let archive = zip(
                    &[
                        ("[Content_Types].xml", xml),
                        ("_rels/.rels", xml),
                        (entry, xml),
                    ],
                    descriptor,
                );
                let found = sniff_format(&archive);
                assert_eq!(found.format, format, "{entry} {descriptor}");
                assert_eq!(found.confidence, SniffConfidence::High);
            }
        }
    }

    #[test]
    fn identifies_epub_and_odt_archives() {
        let epub = zip(
            &[
                ("mimetype", b"application/epub+zip"),
                ("META-INF/container.xml", b"<container/>"),
            ],
            false,
        );
        assert_eq!(
            sniff_format(&epub).reason,
            "ZIP mimetype application/epub+zip"
        );
        assert_eq!(format_of(&epub), "epub");
        let epub_without_mimetype = zip(&[("META-INF/container.xml", b"<container/>")], true);
        assert_eq!(format_of(&epub_without_mimetype), "epub");
        let odt = zip(
            &[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", b"<office:document-content/>"),
                ("META-INF/manifest.xml", b"<manifest/>"),
            ],
            false,
        );
        assert_eq!(format_of(&odt), "odt");
        let ods = zip(
            &[(
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            )],
            false,
        );
        assert_eq!(sniff_format(&ods).confidence, SniffConfidence::Fallback);
    }

    #[test]
    fn identifies_pdf_only_at_byte_zero() {
        let found = sniff_format(b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n1 0 obj\n");
        assert_eq!(found, SniffedFormat::high("pdf", "starts with %PDF-"));
        for text in [
            &b"Explain %PDF-1.7\n"[..],
            b"The header is `%PDF-1.7`.\n",
            b"  %PDF-1.7\n",
            b"\xEF\xBB\xBF%PDF-1.7\n",
            b"%PDF",
        ] {
            assert_ne!(sniff_format(text).format, "pdf", "{text:?}");
        }
    }

    #[test]
    fn an_empty_or_broken_archive_falls_back() {
        let empty = zip(&[], false);
        assert!(empty.starts_with(b"PK\x05\x06"));
        let found = sniff_format(&empty);
        assert_eq!(found, SniffedFormat::fallback("empty ZIP archive"));
        let truncated = &zip(&[("word/document.xml", b"<x/>")], false)[..20];
        assert_eq!(
            sniff_format(truncated).confidence,
            SniffConfidence::Fallback
        );
        assert_eq!(
            sniff_format(b"PK\x03\x04").confidence,
            SniffConfidence::Fallback
        );
    }

    #[test]
    fn identifies_rtf() {
        check("{\\rtf1\\ansi hello}", "rtf", SniffConfidence::High);
    }

    #[test]
    fn identifies_json_formats() {
        check(
            "\u{feff}  {\"pandoc-api-version\":[1,23,1],\"meta\":{},\"blocks\":[]}",
            "json",
            SniffConfidence::High,
        );
        check(
            "{\"blocks\":[],\"meta\":{}}",
            "json",
            SniffConfidence::Medium,
        );
        check(
            "{\n \"cells\": [],\n \"metadata\": {},\n \"nbformat\": 4\n}",
            "ipynb",
            SniffConfidence::High,
        );
        check(
            "[\n  {\"id\": \"doe2020\", \"type\": \"book\", \"title\": \"T\"}\n]",
            "csljson",
            SniffConfidence::High,
        );
        // A Markdown link at the start is not JSON.
        check(
            "[a link](http://x.org) with \"id\" and \"type\"",
            "markdown",
            SniffConfidence::Fallback,
        );
        check("{\"other\": 1}", "markdown", SniffConfidence::Fallback);
    }

    #[test]
    fn identifies_html() {
        check(
            "<!DOCTYPE html>\n<html><body>x</body></html>",
            "html",
            SniffConfidence::High,
        );
        check("<html lang=\"en\">", "html", SniffConfidence::High);
        for start in [
            "<head>",
            "<body>",
            "<div class=\"x\">",
            "<p>x</p>",
            "<article>",
            "<main>",
            "<table>",
            "<h1>T</h1>",
            "<H3>T</H3>",
            "<!-- c -->\n<section>",
        ] {
            check(start, "html", SniffConfidence::Medium);
        }
    }

    #[test]
    fn identifies_xml_formats() {
        check(
            r#"<!DOCTYPE opml [<!ELEMENT opml ANY>]><opml version="2.0"/>"#,
            "opml",
            SniffConfidence::High,
        );
        check(
            r#"<!DOCTYPE TEI SYSTEM "local>a.dtd"><TEI/>"#,
            "tei",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<book xmlns=\"http://docbook.org/ns/docbook\" version=\"5.0\">",
            "docbook",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE article PUBLIC \"-//OASIS//DTD DocBook XML V4.5//EN\" \"x\">\n<article>",
            "docbook",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<chapter>",
            "docbook",
            SniffConfidence::Medium,
        );
        check(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE article PUBLIC \"-//NLM//DTD JATS (Z39.96) Journal Archiving and Interchange DTD v1.2 20190208//EN\" \"JATS-archivearticle1.dtd\">\n<article>",
            "jats",
            SniffConfidence::High,
        );
        check(
            "<article dtd-version=\"1.2\" article-type=\"research-article\"><front><article-meta>",
            "jats",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<TEI xmlns=\"http://www.tei-c.org/ns/1.0\">",
            "tei",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<opml version=\"2.0\">",
            "opml",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<FictionBook xmlns=\"http://www.gribuser.ru/xml/fictionbook/2.0\">",
            "fb2",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<Pandoc api-version=\"1,23\">",
            "xml",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<unknown/>",
            "markdown",
            SniffConfidence::Fallback,
        );
    }

    #[test]
    fn ignores_internal_dtd_subset_when_checking_doctype_keywords() {
        check(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE article [\n  <!ENTITY journal \"JATS\">\n]>\n<article xmlns=\"http://docbook.org/ns/docbook\"><title>T</title></article>",
            "docbook",
            SniffConfidence::High,
        );
        check(
            "<?xml version=\"1.0\"?>\n<!DOCTYPE article PUBLIC \"-//NLM//DTD [JATS]//EN\" \"x.dtd\" [<!ENTITY note \"docbook\">]>\n<article/>",
            "jats",
            SniffConfidence::High,
        );
    }

    #[test]
    fn identifies_latex() {
        check(
            "% comment\n\\documentclass{article}\n",
            "latex",
            SniffConfidence::High,
        );
        check(
            "\\begin{document}\nx\n\\end{document}",
            "latex",
            SniffConfidence::Medium,
        );
        check("\\usepackage{amsmath}\n", "latex", SniffConfidence::Medium);
        check("\\section{Intro}\nText.", "latex", SniffConfidence::Medium);
    }

    #[test]
    fn identifies_org() {
        check(
            "#+TITLE: Notes\n\n* Heading\n",
            "org",
            SniffConfidence::High,
        );
        check("#+author: me\n", "org", SniffConfidence::High);
        check("#+OPTIONS: toc:nil\n", "org", SniffConfidence::High);
        check(
            "* Heading\n:PROPERTIES:\n:ID: x\n:END:\nText\n",
            "org",
            SniffConfidence::Medium,
        );
        // A Markdown list item is not an Org heading.
        check("* item\n* item\n", "markdown", SniffConfidence::Fallback);
    }

    #[test]
    fn identifies_bibtex() {
        for start in [
            "@article{doe2020,",
            "@Book{x,",
            "@inproceedings {y,",
            "@misc(z,",
        ] {
            check(
                &format!("{start}\n  title = {{T}}\n}}\n"),
                "bibtex",
                SniffConfidence::High,
            );
        }
        check("@someone said hi", "markdown", SniffConfidence::Fallback);
    }

    #[test]
    fn identifies_typst() {
        check(
            "#set page(width: 10cm)\n= Title\n",
            "typst",
            SniffConfidence::Medium,
        );
        check("#import \"x.typ\": *\n", "typst", SniffConfidence::Medium);
        check("#let x = 1\n", "typst", SniffConfidence::Medium);
        check(
            "#show heading: set text(red)\n",
            "typst",
            SniffConfidence::Medium,
        );
        check("# set things\n", "markdown", SniffConfidence::Fallback);
    }

    #[test]
    fn identifies_rst() {
        check(
            "Title\n=====\n\n.. note::\n\n   Text.\n",
            "rst",
            SniffConfidence::High,
        );
        check(".. _label:\n\nText\n", "rst", SniffConfidence::Medium);
        // A setext heading alone is Markdown.
        check(
            "Title\n=====\n\nText\n",
            "markdown",
            SniffConfidence::Fallback,
        );
    }

    #[test]
    fn identifies_man() {
        check(
            ".\\\" comment\n.TH LS 1\n.SH NAME\n",
            "man",
            SniffConfidence::High,
        );
        check(".SH NAME\nls\n", "man", SniffConfidence::Medium);
    }

    #[test]
    fn identifies_mediawiki() {
        check(
            "== Section ==\nSee [[Other page]] and '''bold'''.\n",
            "mediawiki",
            SniffConfidence::Medium,
        );
        check(
            "== Section ==\nplain\n",
            "markdown",
            SniffConfidence::Fallback,
        );
    }

    #[test]
    fn falls_back_to_markdown() {
        check(
            "# Title\n\nSome *text*.\n",
            "markdown",
            SniffConfidence::Fallback,
        );
        check("", "markdown", SniffConfidence::Fallback);
        assert_eq!(format_of(&[0xff, 0xfe, 0x00]), "markdown");
    }

    #[test]
    fn binary_input_detection_matches_pandoc_signatures() {
        for bytes in [
            b"PK\x03\x04".as_slice(),
            b"PK\x03\x04\x14\x00\x08\x08\xff".as_slice(),
            b"%PDF-".as_slice(),
            b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".as_slice(),
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1".as_slice(),
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\x00\x00".as_slice(),
            b"AT&TFORM\x00\x00\x00\x10DJVU".as_slice(),
            b"AT&TFORM1234DJVM".as_slice(),
            b"AT&TFORM1234DJV".as_slice(),
        ] {
            assert!(is_binary_input(bytes), "expected binary: {bytes:?}");
        }

        for bytes in [
            b"".as_slice(),
            b"PK\x03".as_slice(),
            b"PK\x05\x06\xff".as_slice(),
            b"PK\x07\x08\xff".as_slice(),
            b"%PDF".as_slice(),
            b" %PDF-1.4".as_slice(),
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A".as_slice(),
            b"AT&TFORM1234DJ".as_slice(),
            b"AT&TFORM1234PM44".as_slice(),
            b"\xEF\xBB\xBFPK\x03\x04\xff".as_slice(),
            b"\xEF\xBB\xBF%PDF-\xff".as_slice(),
            b"\x89PNG\r\n\x1A\n\xff".as_slice(),
            b"\x1F\x8B\x08\x00\xff".as_slice(),
            b"hello\x00world".as_slice(),
            b"caf\xE9\n".as_slice(),
            b"\xFF\xFEh\x00i\x00".as_slice(),
            b"\xFE\xFF\x00h\x00i".as_slice(),
        ] {
            assert!(!is_binary_input(bytes), "expected non-binary: {bytes:?}");
        }
    }

    #[test]
    fn input_not_text_error_formats_file_and_stdin() {
        let file_err = input_not_text_error("b.docx");
        assert_eq!(file_err, Error::InputNotText("file 'b.docx'".into()));
        assert_eq!(file_err.exit_code(), 95);

        let stdin_err = input_not_text_error("");
        assert_eq!(stdin_err, Error::InputNotText("stdin".into()));
        assert_eq!(stdin_err.exit_code(), 95);

        let native_err = input_not_text_with_format("p.png", "PNG image");
        assert_eq!(
            native_err,
            Error::InputNotText("file 'p.png' (looks like PNG image)".into())
        );
        assert_eq!(native_err.exit_code(), 95);
    }

    #[test]
    fn decode_unicode_bom_decodes_utf16_and_utf32_and_rejects_malformed() {
        assert_eq!(
            decode_unicode_bom(b"\xFF\xFE#\x00 \x00H\x00i\x00\n\x00").as_deref(),
            Some("# Hi\n")
        );
        assert_eq!(
            decode_unicode_bom(b"\xFE\xFF\x00#\x00 \x00H\x00i\x00\n").as_deref(),
            Some("# Hi\n")
        );
        assert_eq!(
            decode_unicode_bom(
                b"\xFF\xFE\x00\x00#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i\x00\x00\x00\n\x00\x00\x00"
            )
            .as_deref(),
            Some("# Hi\n")
        );
        assert_eq!(
            decode_unicode_bom(
                b"\x00\x00\xFE\xFF\x00\x00\x00#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i\x00\x00\x00\n"
            )
            .as_deref(),
            Some("# Hi\n")
        );
        // Odd length, embedded NUL, or unpaired surrogate returns None.
        assert!(decode_unicode_bom(b"\xFF\xFE#").is_none());
        assert!(decode_unicode_bom(b"\xFF\xFE\x00\xD8").is_none());
        assert!(decode_unicode_bom(b"\xFF\xFEa\x00\x00\x00").is_none());
        assert!(decode_unicode_bom(b"plain utf8\n").is_none());
    }

    #[test]
    fn detect_binary_format_identifies_binary_formats_and_allows_legacy_text() {
        let tail = b"\x00\xff\xfe\x80 binary tail\n";
        let with_tail = |head: &[u8]| [head, tail].concat();

        for (bytes, expected) in [
            (with_tail(b"PK\x03\x04\x14\x00"), "ZIP archive"),
            (with_tail(b"PK\x05\x06\x00\x00"), "ZIP archive"),
            (with_tail(b"PK\x07\x08"), "ZIP archive"),
            (with_tail(b"PK\x01\x02"), "ZIP archive"),
            (with_tail(b"\x1f\x8b\x08\x00"), "gzip archive"),
            (with_tail(b"BZh91AY&SY"), "bzip2 archive"),
            (with_tail(b"\xfd7zXZ\x00"), "XZ archive"),
            (with_tail(b"\x28\xb5\x2f\xfd"), "Zstandard archive"),
            (with_tail(b"7z\xbc\xaf\x27\x1c"), "7-Zip archive"),
            (with_tail(b"Rar!\x1a\x07\x00"), "RAR archive"),
            (with_tail(b"Rar!\x1a\x07\x01\x00"), "RAR archive"),
            (with_tail(b"\x89PNG\r\n\x1a\n"), "PNG image"),
            (with_tail(b"\xff\xd8\xff\xe0"), "JPEG image"),
            (with_tail(b"GIF89a\x01\x00"), "GIF image"),
            (with_tail(b"II*\x00\x08\x00"), "TIFF image"),
            (with_tail(b"MM\x00*\x00\x00"), "TIFF image"),
            (with_tail(b"RIFF\x24\x00\x00\x00WEBPVP8 "), "WebP image"),
            (with_tail(b"BM\x36\x00\x00\x00\x00\x00"), "BMP image"),
            (with_tail(b"\x00\x00\x01\x00\x01\x00"), "ICO image"),
            (b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec(), "PDF document"),
            (b"\x00\x00junk%PDF-1.4\n%\xe2\n".to_vec(), "PDF document"),
            (with_tail(b"%!PS-Adobe-3.0\n"), "PostScript"),
            (
                with_tail(b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1"),
                "Microsoft Office (OLE2) document",
            ),
            (with_tail(b"AT&TFORM\x00\x00\x00\x10DJVU"), "DjVu document"),
            (with_tail(b"SQLite format 3\x00"), "SQLite database"),
            (with_tail(b"\x7fELF\x02\x01"), "ELF executable"),
            (with_tail(b"\xcf\xfa\xed\xfe\x0c\x00"), "Mach-O executable"),
            (
                with_tail(b"\xca\xfe\xba\xbe\x00\x00\x00\x02"),
                "Mach-O universal binary",
            ),
            (
                with_tail(b"\xca\xfe\xba\xbe\x00\x00\x00\x34"),
                "Java class file",
            ),
            (with_tail(b"MZ\x90\x00\x03\x00"), "Windows PE executable"),
            (with_tail(b"\x00asm\x01\x00\x00\x00"), "WebAssembly binary"),
            (with_tail(b"ID3\x04\x00\x00\x00"), "MP3 audio"),
            (with_tail(b"\xff\xfb\x90\x64"), "MP3 audio"),
            (with_tail(b"\x00\x00\x00\x18ftypmp42"), "MP4 media"),
            (with_tail(b"OggS\x00\x02"), "Ogg media"),
            (with_tail(b"fLaC\x00\x00\x00\x22"), "FLAC audio"),
            (with_tail(b"wOFF\x00\x01\x00\x00"), "WOFF font"),
            (with_tail(b"wOF2\x00\x01\x00\x00"), "WOFF2 font"),
            (with_tail(b"\x00\x01\x00\x00\x00\x0f"), "TrueType font"),
            (with_tail(b"OTTO\x00\x0b\x00\x80"), "OpenType font"),
            (
                b"#\x00 \x00H\x00i\x00\n\x00".to_vec(),
                "UTF-16LE without BOM",
            ),
            (
                b"\x00#\x00 \x00H\x00i\x00\n".to_vec(),
                "UTF-16BE without BOM",
            ),
            (
                b"#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i\x00\x00\x00".to_vec(),
                "UTF-32LE without BOM",
            ),
            (
                b"\x00\x00\x00#\x00\x00\x00 \x00\x00\x00H\x00\x00\x00i".to_vec(),
                "UTF-32BE without BOM",
            ),
            (
                b"hello\x00world\n".to_vec(),
                "binary data (contains NUL bytes)",
            ),
        ] {
            assert_eq!(
                detect_binary_format(&bytes),
                Some(expected),
                "bytes={bytes:?}"
            );
        }

        // Valid UTF-8 and 8-bit legacy text encodings must NOT be rejected.
        for text in [
            b"".as_slice(),
            b"# Hello\n\nworld\n".as_slice(),
            b"Caf\xe9 na\xefve \xfcber\n".as_slice(), // Latin-1
            b"\x93Smart\x94 quotes \x97 \x80 5\n".as_slice(), // Windows-1252
            b"\x93\xfa\x96{\x8c\xea\n".as_slice(),    // Shift JIS
            b"\xd6\xd0\xce\xc4\n".as_slice(),         // GB18030
            b"\xc7\xd1\xb1\xb9\xbe\xee\n".as_slice(), // EUC-KR
            b"\xf2\xd5\xd3\xd3\xcb\xc9\xca\n".as_slice(), // KOI8-R
            b"\xc1c\xc5\xe9\xa4\xa4\xa4\xe5\n".as_slice(), // Big5
            b"AT&T is a company \xe9\n".as_slice(),
            b"PKWARE caf\xe9\n".as_slice(),
            b"{\\rtf1 caf\xe9}\n".as_slice(),
        ] {
            assert_eq!(detect_binary_format(text), None, "text={text:?}");
        }
    }
}
