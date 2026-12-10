//! The PDF 1.7 file structure: objects, streams, the cross-reference table
//! and the trailer.
//!
//! The page content streams are compressed with zlib (`/FlateDecode`). The
//! compression depends on the input bytes only, so the output stays
//! reproducible. The XMP metadata stream stays uncompressed, as PDF/UA
//! and PDF/A expect.
//!
//! Each font is a `Type0` font with the `Identity-H` encoding, the `/W`
//! widths and a `/ToUnicode` CMap. A TrueType font embeds as a subset
//! (`/FontFile2`) of a `CIDFontType2` font with `/CIDToGIDMap /Identity`.
//! A CFF or CFF2 font embeds as a CID-keyed CFF subset (`/FontFile3` with
//! `/Subtype /CIDFontType0C`) of a `CIDFontType0` font, where the CID of
//! each glyph is its subset glyph ID. The layout writes the glyph IDs of
//! the full fonts; the writer maps them to the subset glyph IDs. A PDF/A
//! file has the sRGB output intent and the `pdfaid` XMP properties.

use std::fmt::{self, Write as _};
use std::sync::Arc;
use weavon_ast::SortCold as _;

use weavon_core::shared::{civil_date, sha256_parts};
use weavon_core::{Context, Diagnostic};

use crate::{PdfResult as Result, pdf_err};
use weavon_data::fonts::srgb_v2_icc;
use weavon_font::{
    CidSystemInfo, FaceData, FontError, GidMap, GlyphId, SubsetFormat, subset, to_unicode_cmap,
};

use super::DocInfo;
use super::font::{Face, Fonts};
use super::image::{Filter, Form, Image, deflate};
use super::layout::{Action, Outline, Rendered};
use super::page_import::{ImportedDocument, ImportedPage};
use super::tags::AnnotRef;
pub(crate) use weavon_data::push_u64;

/// External PDF documents to prepend before and append after the body pages.
#[derive(Default)]
pub(super) struct AssemblyDocs {
    pub(super) prepend: Vec<ImportedDocument>,
    pub(super) append: Vec<ImportedDocument>,
}

/// Per-page watermark and Bates stamp overlay content streams in global page
/// order (prepended pages, then body pages, then appended pages).
#[derive(Default)]
pub(super) struct PageStamps {
    /// One overlay content stream per global page (empty string if unstamped).
    pub(super) overlays: Vec<String>,
    /// Whether any overlay references the translucent watermark graphics state `/WvnWmGs`.
    pub(super) has_watermark: bool,
}

/// The ExtGState resource name used for translucent diagonal watermarks.
pub(super) const WATERMARK_GS_NAME: &str = "WvnWmGs";

/// The standards that the file claims.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Profile {
    /// The PDF/A-2 conformance level: `B` or `U`.
    pub(super) archive: Option<char>,
    /// PDF/UA-1.
    pub(super) ua: bool,
}

/// The time and the identity seed of one file.
pub(super) struct Stamp {
    /// The seconds since 1970-01-01 00:00:00 UTC.
    pub(super) seconds: i64,
    /// Extra bytes for the file identifier. With `SOURCE_DATE_EPOCH`, the
    /// salt is the epoch seconds, so the identifier is the same on each run.
    /// Without it, the salt is the current time with nanoseconds.
    pub(super) salt: Vec<u8>,
}

/// A number in a content stream or a dictionary: at most two decimals and
/// no trailing zeros. A value that is not finite writes as `0`, and a very
/// large value writes as [`Num::LIMIT`], so the PDF syntax stays valid.
pub(super) struct Num(pub(super) f64);

impl Num {
    /// The largest absolute value. It is far above any page coordinate and
    /// far below the integer limit of PDF readers.
    const LIMIT: f64 = 1e9;
}

impl fmt::Display for Num {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.0.is_finite() {
            self.0.clamp(-Self::LIMIT, Self::LIMIT)
        } else {
            0.0
        };
        let value = (value * 100.0).round() / 100.0;
        if value.fract() == 0.0 {
            return write!(f, "{}", value as i64);
        }
        let text = format!("{value:.2}");
        f.write_str(text.trim_end_matches('0'))
    }
}

/// Appends bytes as a PDF literal string. Bytes outside printable ASCII
/// become octal escapes, so the content stream stays ASCII.
pub(super) fn push_literal(out: &mut String, bytes: &[u8]) {
    out.push('(');
    for &byte in bytes {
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
}

/// Returns a PDF text string in UTF-16BE with a byte order mark.
pub(super) fn text_string(text: &str) -> String {
    let mut out = String::from("<FEFF");
    for unit in text.encode_utf16() {
        let _ = write!(out, "{unit:04X}");
    }
    out.push('>');
    out
}

/// Returns a URI as a literal string. Bytes outside visible ASCII become
/// percent escapes, as the URI action requires 7-bit ASCII.
fn uri_string(uri: &str) -> String {
    let mut ascii = Vec::with_capacity(uri.len());
    for &byte in uri.trim().as_bytes() {
        if (0x21..=0x7E).contains(&byte) {
            ascii.push(byte);
        } else {
            ascii.extend(format!("%{byte:02X}").bytes());
        }
    }
    let mut out = String::new();
    push_literal(&mut out, &ascii);
    out
}

/// Formats an `i64` in decimal into `out` without `core::fmt`.
#[inline(never)]
pub(crate) fn push_i64(out: &mut String, v: i64) {
    if v < 0 {
        out.push('-');
    }
    push_u64(out, v.unsigned_abs());
}

/// Appends 4 lowercase hex digits for `v` without `core::fmt`.
#[inline(never)]
pub(crate) fn push_hex_u16(out: &mut String, v: u16) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push(HEX[((v >> 12) & 0x0f) as usize] as char);
    out.push(HEX[((v >> 8) & 0x0f) as usize] as char);
    out.push(HEX[((v >> 4) & 0x0f) as usize] as char);
    out.push(HEX[(v & 0x0f) as usize] as char);
}

/// Formats a PDF number (`Num`) into `out` without `core::fmt`.
#[inline(never)]
pub(crate) fn push_num(out: &mut String, value: f64) {
    if !value.is_finite() {
        out.push('0');
        return;
    }
    let scaled = (value.clamp(-Num::LIMIT, Num::LIMIT) * 100.0).round();
    if scaled == 0.0 {
        out.push('0');
        return;
    }
    let neg = scaled < 0.0;
    let abs = scaled.abs() as u64;
    if neg {
        out.push('-');
    }
    let whole = abs / 100;
    let frac = abs % 100;
    push_u64(out, whole);
    if frac != 0 {
        out.push('.');
        if frac.is_multiple_of(10) {
            out.push((b'0' + (frac / 10) as u8) as char);
        } else {
            out.push((b'0' + (frac / 10) as u8) as char);
            out.push((b'0' + (frac % 10) as u8) as char);
        }
    }
}

/// Appends `nums` formatted with `push_num`, separated by spaces, followed by `op` and `term`.
#[inline(never)]
pub(crate) fn push_pdf_op_with(out: &mut String, nums: &[f64], op: &str, term: char) {
    for &n in nums {
        push_num(out, n);
        out.push(' ');
    }
    out.push_str(op);
    out.push(term);
}

/// Appends a PDF content-stream operator line: `n0 n1 ... op\n`.
#[inline(never)]
pub(crate) fn push_pdf_op(out: &mut String, nums: &[f64], op: &str) {
    push_pdf_op_with(out, nums, op, '\n');
}

/// Appends a PDF content-stream operator followed by a space: `n0 n1 ... op `.
#[inline(never)]
pub(crate) fn push_pdf_op_sp(out: &mut String, nums: &[f64], op: &str) {
    push_pdf_op_with(out, nums, op, ' ');
}

/// Appends `[x1 y1 x2 y2]` formatted with `push_num`.
#[inline(never)]
pub(crate) fn push_rect(out: &mut String, rect: [f64; 4]) {
    out.push('[');
    for (i, &v) in rect.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        push_num(out, v);
    }
    out.push(']');
}

/// Appends a slice of string parts without `core::fmt`.
#[inline(never)]
pub(crate) fn push_parts(out: &mut String, parts: &[&str]) {
    for part in parts {
        out.push_str(part);
    }
}

/// Concatenates string parts into a `String` without `core::fmt`.
#[inline(never)]
pub(crate) fn concat_parts(parts: &[&str]) -> String {
    let cap: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = String::with_capacity(cap);
    push_parts(&mut out, parts);
    out
}

/// Concatenates two slices into a `String`.
#[inline(never)]
pub(crate) fn cat2(a: &str, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len());
    out.push_str(a);
    out.push_str(b);
    out
}

/// Concatenates three slices into a `String`.
#[inline(never)]
pub(crate) fn cat3(a: &str, b: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len());
    out.push_str(a);
    out.push_str(b);
    out.push_str(c);
    out
}

/// Formats `{a}{n}{b}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_u(a: &str, n: u64, b: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out
}

/// Formats `{a}{n}{b}{m}{c}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_u2(a: &str, n: u64, b: &str, m: u64, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + c.len() + 40);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    push_u64(&mut out, m);
    out.push_str(c);
    out
}

/// Formats `{a}{n}{b}{s}{c}` without `core::fmt`.
#[inline(never)]
pub(crate) fn cat_us(a: &str, n: u64, b: &str, s: &str, c: &str) -> String {
    let mut out = String::with_capacity(a.len() + b.len() + s.len() + c.len() + 20);
    out.push_str(a);
    push_u64(&mut out, n);
    out.push_str(b);
    out.push_str(s);
    out.push_str(c);
    out
}

/// The seconds of 0000-01-01 00:00:00 UTC.
const FIRST_SECOND: i64 = -62_167_219_200;
/// The seconds of 9999-12-31 23:59:59 UTC.
const LAST_SECOND: i64 = 253_402_300_799;

/// Returns the year, the month, the day and the seconds in the day. The
/// year is from 0 to 9999, as PDF and XMP dates have four digits.
fn date_parts(seconds: i64) -> (i64, u8, u8, i64) {
    let seconds = seconds.clamp(FIRST_SECOND, LAST_SECOND);
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    (year, month, day, seconds.rem_euclid(86_400))
}

/// Returns a PDF date, `D:YYYYMMDDHHmmSSZ`, in UTC.
pub(super) fn pdf_date(seconds: i64) -> String {
    let (year, month, day, in_day) = date_parts(seconds);
    format!(
        "D:{year:04}{month:02}{day:02}{:02}{:02}{:02}Z",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60
    )
}

/// A PDF file in progress.
struct PdfFile {
    buf: Vec<u8>,
    offsets: Vec<Option<usize>>,
    limit: u64,
}

impl PdfFile {
    fn new(limit: u64) -> Self {
        PdfFile {
            buf: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
            limit,
        }
    }

    /// Reserves the next object number.
    fn alloc(&mut self) -> u32 {
        self.offsets.push(None);
        self.offsets.len() as u32
    }

    #[inline(never)]
    fn begin(&mut self, id: u32) {
        if let Some(slot) = self.offsets.get_mut((id as usize).saturating_sub(1)) {
            *slot = Some(self.buf.len());
        }
        let _ = std::io::Write::write_fmt(&mut self.buf, format_args!("{id} 0 obj\n"));
    }

    #[inline(never)]
    fn end(&mut self) -> Result<()> {
        self.buf.extend_from_slice(b"\nendobj\n");
        self.check()
    }

    #[inline(never)]
    fn check(&self) -> Result<()> {
        if self.buf.len() as u64 > self.limit {
            return Err(pdf_err(format!(
                "The PDF output exceeds {} bytes.",
                self.limit
            )));
        }
        Ok(())
    }

    #[inline(never)]
    fn object(&mut self, id: u32, body: &str) -> Result<()> {
        self.begin(id);
        self.buf.extend_from_slice(body.as_bytes());
        self.end()
    }

    #[inline(never)]
    fn object_fmt(&mut self, id: u32, args: fmt::Arguments<'_>) -> Result<()> {
        self.begin(id);
        let _ = std::io::Write::write_fmt(&mut self.buf, args);
        self.end()
    }

    /// Writes a stream object. `entries` are more dictionary entries, each
    /// with a leading space.
    #[inline(never)]
    fn stream(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<()> {
        self.stream_fmt(id, format_args!("{entries}"), data)
    }

    #[inline(never)]
    fn stream_fmt(&mut self, id: u32, entries: fmt::Arguments<'_>, data: &[u8]) -> Result<()> {
        self.begin(id);
        let _ = std::io::Write::write_fmt(
            &mut self.buf,
            format_args!("<< /Length {}{entries} >>\nstream\n", data.len()),
        );
        self.buf.extend_from_slice(data);
        self.buf.extend_from_slice(b"\nendstream");
        self.end()
    }

    /// Writes a stream object with the data compressed by zlib.
    #[inline(never)]
    fn flate_stream(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<()> {
        self.flate_stream_fmt(id, format_args!("{entries}"), data)
    }

    #[inline(never)]
    fn flate_stream_fmt(
        &mut self,
        id: u32,
        entries: fmt::Arguments<'_>,
        data: &[u8],
    ) -> Result<()> {
        let compressed = deflate(data)
            .map_err(|error| pdf_err(format!("The stream compression failed: {error}")))?;
        self.stream_fmt(
            id,
            format_args!(" /Filter /FlateDecode{entries}"),
            &compressed,
        )
    }

    fn finish(mut self, root: u32, info: u32, salt: &[u8]) -> Result<Vec<u8>> {
        let mut id = String::with_capacity(32);
        for &byte in &sha256_parts(&[&self.buf, salt])[..16] {
            let _ = write!(id, "{byte:02x}");
        }
        let start = self.buf.len();
        let size = self.offsets.len() + 1;
        let _ = std::io::Write::write_fmt(
            &mut self.buf,
            format_args!("xref\n0 {size}\n0000000000 65535 f \n"),
        );
        for offset in &self.offsets {
            let offset = offset
                .ok_or_else(|| pdf_err("The embedded PDF engine left an object unwritten."))?;
            let _ =
                std::io::Write::write_fmt(&mut self.buf, format_args!("{offset:010} 00000 n \n"));
        }
        let _ = std::io::Write::write_fmt(
            &mut self.buf,
            format_args!(
                "trailer\n<< /Size {size} /Root {root} 0 R /Info {info} 0 R /ID [<{id}> <{id}>] >>\nstartxref\n{start}\n%%EOF\n"
            ),
        );
        self.check()?;
        Ok(self.buf)
    }
}

/// Writes the pages, the links, the outline, the images, the structure
/// tree and the metadata as a PDF file.
pub(super) fn assemble(
    rendered: &Rendered,
    info: &DocInfo,
    stamp: &Stamp,
    profile: Profile,
    attachments: &AssemblyDocs,
    stamps: &PageStamps,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let has_attachments = !attachments.prepend.is_empty() || !attachments.append.is_empty();
    if profile.ua && has_attachments {
        return Err(pdf_err(
            "PDF/UA-1 cannot be combined with prepended or appended PDFs because imported pages cannot preserve full /StructTreeRoot and /ParentTree remapping.",
        ));
    }
    if profile.archive.is_some() {
        for (kind, list) in [
            ("prepended", &attachments.prepend),
            ("appended", &attachments.append),
        ] {
            for (idx, doc) in list.iter().enumerate() {
                if doc.uses_device_cmyk() {
                    let message = format!(
                        "Cannot assemble {kind} PDF #{} under PDF/A-2: it uses DeviceCMYK color space, which is incompatible with the emitted sRGB OutputIntent.",
                        idx + 1
                    );
                    context.emit_diagnostic(Diagnostic::error(
                        "E_PDF_PDFA_CMYK_ATTACHMENT",
                        message.clone(),
                    ));
                    return Err(pdf_err(message));
                }
            }
        }
    }

    let mut file = PdfFile::new(context.limits.max_output_size);
    let catalog = file.alloc();
    let pages = file.alloc();
    let info_id = file.alloc();
    let resources = file.alloc();
    let watermark_gs_id = stamps.has_watermark.then(|| file.alloc());
    let prepend_page_ids: Vec<Vec<(u32, u32)>> = attachments
        .prepend
        .iter()
        .map(|doc| {
            doc.pages
                .iter()
                .map(|_| (file.alloc(), file.alloc()))
                .collect()
        })
        .collect();
    let page_ids: Vec<(u32, u32)> = rendered
        .pages
        .iter()
        .map(|_| (file.alloc(), file.alloc()))
        .collect();
    let append_page_ids: Vec<Vec<(u32, u32)>> = attachments
        .append
        .iter()
        .map(|doc| {
            doc.pages
                .iter()
                .map(|_| (file.alloc(), file.alloc()))
                .collect()
        })
        .collect();
    let annot_ids: Vec<u32> = rendered.annots.iter().map(|_| file.alloc()).collect();
    let outline_root = (!rendered.outlines.is_empty()).then(|| file.alloc());
    let outline_ids: Vec<u32> = rendered.outlines.iter().map(|_| file.alloc()).collect();
    let image_ids: Vec<(u32, Option<u32>)> = rendered
        .images
        .iter()
        .map(|image| (file.alloc(), image.alpha.as_ref().map(|_| file.alloc())))
        .collect();
    let metadata = file.alloc();

    if let Some(gs_id) = watermark_gs_id {
        file.object(gs_id, "<< /Type /ExtGState /ca 0.16 /CA 0.16 >>")?;
    }

    let WrittenFonts {
        entries: font_entries,
        maps,
    } = write_fonts(&mut file, &rendered.fonts, context)?;
    let mut resource_dict = format!("<< /Font <<{font_entries} >>");
    if let Some(gs_id) = watermark_gs_id {
        let _ = write!(
            resource_dict,
            " /ExtGState << /{WATERMARK_GS_NAME} {gs_id} 0 R >>"
        );
    }
    if image_ids.is_empty() {
        resource_dict.push_str(" /ProcSet [/PDF /Text] >>");
    } else {
        resource_dict.push_str(" /XObject <<");
        for (index, (id, _)) in image_ids.iter().enumerate() {
            let _ = write!(resource_dict, " /Im{} {id} 0 R", index + 1);
        }
        resource_dict.push_str(" >> /ProcSet [/PDF /Text /ImageB /ImageC] >>");
    }
    file.object(resources, &resource_dict)?;

    for (image, &(id, alpha_id)) in rendered.images.iter().zip(&image_ids) {
        context.check_deadline()?;
        match &image.form {
            Some(form) => write_form(&mut file, form, id, resources, &font_entries, &maps)?,
            None => write_image(&mut file, image, id, alpha_id)?,
        }
    }

    let dest = |page: usize, x: f64, y: f64| {
        let page_id = page_ids.get(page).map_or(0, |p| p.0);
        format!("[{page_id} 0 R /XYZ {} {} null]", Num(x), Num(y))
    };

    // Each tagged annotation gets a parent tree key after the page keys.
    let page_count = rendered.pages.len();
    let mut annot_refs: Vec<Option<AnnotRef>> = Vec::with_capacity(rendered.annots.len());
    let mut next_key = page_count;
    for (annot, &id) in rendered.annots.iter().zip(&annot_ids) {
        let tagged = annot.elem.map(|_| {
            next_key += 1;
            AnnotRef {
                obj: id,
                page: annot.page,
                key: next_key - 1,
            }
        });
        let [x1, y1, x2, y2] = annot.rect;
        let target = match &annot.action {
            Action::Uri(uri) => format!("/A << /S /URI /URI {} >>", uri_string(uri)),
            Action::Dest { page, x, y } => format!("/Dest {}", dest(*page, *x, *y)),
        };
        let contents_text = if annot.contents.is_empty() {
            match &annot.action {
                Action::Uri(uri) if !uri.is_empty() => uri.as_str(),
                _ => "Link",
            }
        } else {
            annot.contents.as_str()
        };
        let contents = format!(" /Contents {}", text_string(contents_text));
        let parent = tagged.as_ref().map_or(String::new(), |tagged| {
            format!(" /StructParent {}", tagged.key)
        });
        file.object_fmt(
            id,
            format_args!(
                "<< /Type /Annot /Subtype /Link /Rect [{} {} {} {}] /Border [0 0 0] {target} /F 4{contents}{parent} >>",
                Num(x1),
                Num(y1),
                Num(x2),
                Num(y2)
            ),
        )?;
        annot_refs.push(tagged);
    }

    let mut global_page_idx = 0usize;
    let mut all_page_ids: Vec<u32> = Vec::new();

    for (doc, doc_page_ids) in attachments.prepend.iter().zip(&prepend_page_ids) {
        write_imported_document(
            &mut file,
            doc,
            doc_page_ids,
            pages,
            &font_entries,
            watermark_gs_id,
            &maps,
            &stamps.overlays,
            &mut global_page_idx,
            context,
        )?;
        all_page_ids.extend(doc_page_ids.iter().map(|(id, _)| *id));
    }

    let mut by_page: Vec<Vec<u32>> = vec![Vec::new(); page_count];
    for (annot, &id) in rendered.annots.iter().zip(&annot_ids) {
        if let Some(ids) = by_page.get_mut(annot.page) {
            ids.push(id);
        }
    }
    for (index, ((content, &(page_id, content_id)), page_annots)) in rendered
        .pages
        .iter()
        .zip(&page_ids)
        .zip(&by_page)
        .enumerate()
    {
        context.check_deadline()?;
        let mut combined = remap_glyphs(content, &maps);
        if let Some(overlay) = stamps.overlays.get(global_page_idx)
            && !overlay.is_empty()
        {
            combined.push('\n');
            combined.push_str(&remap_glyphs(overlay, &maps));
        }
        global_page_idx += 1;
        file.flate_stream(content_id, "", combined.as_bytes())?;
        let (pw, ph) = rendered
            .page_sizes
            .get(index)
            .copied()
            .unwrap_or((rendered.width, rendered.height));
        let media_box = format!("[0 0 {} {}]", Num(pw), Num(ph));
        let mut annots = String::new();
        for id in page_annots {
            let _ = write!(annots, " {id} 0 R");
        }
        let annots = if annots.is_empty() {
            String::new()
        } else {
            format!(" /Annots [{} ]", annots)
        };
        file.object_fmt(
            page_id,
            format_args!(
                "<< /Type /Page /Parent {pages} 0 R /MediaBox {media_box} /Resources {resources} 0 R /Contents {content_id} 0 R{annots} /StructParents {index} /Tabs /S >>"
            ),
        )?;
        all_page_ids.push(page_id);
    }

    for (doc, doc_page_ids) in attachments.append.iter().zip(&append_page_ids) {
        write_imported_document(
            &mut file,
            doc,
            doc_page_ids,
            pages,
            &font_entries,
            watermark_gs_id,
            &maps,
            &stamps.overlays,
            &mut global_page_idx,
            context,
        )?;
        all_page_ids.extend(doc_page_ids.iter().map(|(id, _)| *id));
    }

    let mut kids = String::new();
    for (idx, id) in all_page_ids.iter().enumerate() {
        if idx > 0 {
            kids.push(' ');
        }
        let _ = write!(kids, "{id} 0 R");
    }
    file.object_fmt(
        pages,
        format_args!(
            "<< /Type /Pages /Kids [{kids}] /Count {} >>",
            all_page_ids.len()
        ),
    )?;

    if let Some(root) = outline_root {
        write_outlines(
            &mut file,
            root,
            &outline_ids,
            &rendered.outlines,
            &dest,
            context,
        )?;
    }

    context.check_deadline()?;
    let page_objects: Vec<u32> = page_ids.iter().map(|(id, _)| *id).collect();
    let tree = rendered.tree.objects(
        &mut || file.alloc(),
        &page_objects,
        &annot_refs,
        &text_string,
    );
    for (id, body) in &tree.objects {
        file.object(*id, body)?;
    }

    let date = pdf_date(stamp.seconds);
    let mut info_dict = String::from("<<");
    if let Some(title) = &info.title {
        let _ = write!(info_dict, " /Title {}", text_string(title));
    }
    if !info.authors.is_empty() {
        let _ = write!(
            info_dict,
            " /Author {}",
            text_string(&info.authors.join(", "))
        );
    }
    let _ = write!(
        info_dict,
        " /Creator (Weavon) /Producer (Weavon Embedded PDF Engine) /CreationDate ({date}) /ModDate ({date}) >>"
    );
    file.object(info_id, &info_dict)?;

    let lang_code = language_tag(&info.lang);
    file.stream(
        metadata,
        " /Type /Metadata /Subtype /XML",
        xmp(info, &lang_code, stamp.seconds, profile).as_bytes(),
    )?;
    let intents = match profile.archive {
        Some(_) => {
            let icc = srgb_v2_icc();
            if icc.is_empty() {
                return Err(pdf_err("The sRGB color profile for PDF/A is missing."));
            }
            let id = file.alloc();
            file.flate_stream(id, " /N 3", icc)?;
            format!(
                " /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) /RegistryName (http://www.color.org) /Info (sRGB IEC61966-2.1) /DestOutputProfile {id} 0 R >>]"
            )
        }
        None => String::new(),
    };

    let names = if rendered.named_dests.is_empty() {
        String::new()
    } else {
        let dests_id = file.alloc();
        let mut body = String::from("<< /Names [");
        for (name, page, x, y) in &rendered.named_dests {
            if *page < page_ids.len() {
                body.push(' ');
                push_literal(&mut body, name.as_bytes());
                let _ = write!(body, " {}", dest(*page, *x, *y));
            }
        }
        body.push_str(" ] >>");
        file.object(dests_id, &body)?;
        format!(" /Names << /Dests {dests_id} 0 R >>")
    };
    let mut lang = String::new();
    push_literal(&mut lang, lang_code.as_bytes());
    let outlines = outline_root.map_or(String::new(), |root| {
        format!(" /Outlines {root} 0 R /PageMode /UseOutlines")
    });
    let mark_info = if has_attachments && !profile.ua {
        ""
    } else {
        " /MarkInfo << /Marked true >>"
    };
    file.object_fmt(
        catalog,
        format_args!(
            "<< /Type /Catalog /Pages {pages} 0 R{outlines}{names} /Lang {lang} /ViewerPreferences << /DisplayDocTitle true >>{mark_info} /StructTreeRoot {} 0 R /Metadata {metadata} 0 R{intents} >>",
            tree.root
        ),
    )?;
    file.finish(catalog, info_id, &stamp.salt)
}

/// Writes an image object and its soft mask.
fn write_image(file: &mut PdfFile, image: &Image, id: u32, alpha_id: Option<u32>) -> Result<()> {
    let size = format!(
        " /Type /XObject /Subtype /Image /Width {} /Height {}",
        image.width, image.height
    );
    let mut entries = format!(
        "{size} /ColorSpace /{} /BitsPerComponent 8",
        image.color.name()
    );
    entries.push_str(match image.filter {
        Filter::Dct => " /Filter /DCTDecode",
        Filter::Flate => " /Filter /FlateDecode",
    });
    if image.inverted {
        entries.push_str(" /Decode [1 0 1 0 1 0 1 0]");
    }
    if let Some(alpha_id) = alpha_id {
        let _ = write!(entries, " /SMask {alpha_id} 0 R");
    }
    file.stream(id, &entries, &image.data)?;
    if let (Some(alpha_id), Some(alpha)) = (alpha_id, &image.alpha) {
        file.stream_fmt(
            alpha_id,
            format_args!("{size} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /FlateDecode"),
            alpha,
        )?;
    }
    Ok(())
}

/// Returns a language tag with only letters, digits and hyphens, or `en`
/// for an empty tag.
fn language_tag(lang: &str) -> String {
    let tag: String = lang
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(35)
        .collect();
    let tag = tag.trim_matches('-');
    if tag.is_empty() {
        "en".to_owned()
    } else {
        tag.to_owned()
    }
}

/// Escapes text for XML. Characters that XML 1.0 does not allow are
/// left out: control characters other than tab and line feed, and the
/// noncharacters U+FFFE and U+FFFF.
fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            c if c.is_control() && !matches!(c, '\t' | '\n') => {}
            '\u{FFFE}' | '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// Returns the XMP metadata packet. The date is the date of the
/// information dictionary, so both agree.
fn xmp(info: &DocInfo, lang: &str, seconds: i64, profile: Profile) -> String {
    let (year, month, day, in_day) = date_parts(seconds);
    let date = format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        in_day / 3600,
        in_day % 3600 / 60,
        in_day % 60
    );
    let mut out = String::from(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
         <rdf:Description rdf:about=\"\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
         xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\" \
         xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\n\
         <dc:format>application/pdf</dc:format>\n",
    );
    if let Some(title) = &info.title {
        let _ = writeln!(
            out,
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>",
            xml_escape(title)
        );
    }
    if !info.authors.is_empty() {
        // One entry that equals the `/Author` entry, as PDF/A requires.
        let _ = writeln!(
            out,
            "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>",
            xml_escape(&info.authors.join(", "))
        );
    }
    let _ = write!(
        out,
        "<dc:language><rdf:Bag><rdf:li>{lang}</rdf:li></rdf:Bag></dc:language>\n\
         <xmp:CreateDate>{date}</xmp:CreateDate>\n\
         <xmp:ModifyDate>{date}</xmp:ModifyDate>\n\
         <xmp:MetadataDate>{date}</xmp:MetadataDate>\n\
         <xmp:CreatorTool>Weavon</xmp:CreatorTool>\n\
         <pdf:Producer>Weavon Embedded PDF Engine</pdf:Producer>\n"
    );
    if let Some(level) = profile.archive {
        let _ = writeln!(
            out,
            "<pdfaid:part>2</pdfaid:part>\n<pdfaid:conformance>{level}</pdfaid:conformance>"
        );
    }
    if profile.ua {
        out.push_str("<pdfuaid:part>1</pdfuaid:part>\n");
    }
    out.push_str("</rdf:Description>\n");
    if profile.archive.is_some() && profile.ua {
        // PDF/A-2 needs an extension schema for each property outside the
        // XMP specification, such as `pdfuaid:part`.
        out.push_str(crate::cold_tables::text(
            crate::cold_tables::PDFUA_EXTENSION,
        ));
    }
    out.push_str("</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"r\"?>");
    out
}

/// The subset glyph ID of each glyph, for each font resource name.
type GlyphMaps = Vec<(String, GidMap)>;

/// The PDF objects of one embedded font program.
/// The kind of an embedded font program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Program {
    /// A TrueType font (`/FontFile2`, `CIDFontType2`).
    TrueType,
    /// A bare CFF table (`/FontFile3 /CIDFontType0C`, `CIDFontType0`).
    Cff,
    /// A whole OpenType font with CFF outlines (`/FontFile3 /OpenType`,
    /// `CIDFontType0`).
    OpenType,
}

struct FaceObjects {
    program: u32,
    to_unicode: u32,
    widths: String,
    kind: Program,
    /// The subset prefix and the PostScript name, for example
    /// `ABCDEF+Arimo-Regular`.
    name: String,
    bbox: [i64; 4],
    ascent: i64,
    descent: i64,
    cap_height: i64,
    italic_angle: f64,
    /// The subset glyph ID of each glyph, or `None` when the IDs stay.
    map: Option<GidMap>,
    /// The `/CIDSystemInfo` dictionary: the character collection of a
    /// CID-keyed CFF face, else `Adobe-Identity-0`.
    system_info: String,
}

/// Returns the `/CIDSystemInfo` dictionary of a character collection.
fn cid_system_info(info: Option<CidSystemInfo>) -> String {
    let info = info.unwrap_or_else(|| CidSystemInfo {
        registry: "Adobe".to_owned(),
        ordering: "Identity".to_owned(),
        supplement: 0,
    });
    let mut out = String::from("<< /Registry ");
    push_literal(&mut out, info.registry.as_bytes());
    out.push_str(" /Ordering ");
    push_literal(&mut out, info.ordering.as_bytes());
    let _ = write!(out, " /Supplement {} >>", info.supplement);
    out
}

struct WrittenFonts {
    entries: String,
    maps: GlyphMaps,
}

/// Writes the fonts of each used resource. Returns the font resource
/// entries and the glyph map of each resource name.
fn write_fonts(file: &mut PdfFile, fonts: &Fonts, context: &mut Context) -> Result<WrittenFonts> {
    let mut entries = String::new();
    let mut maps: GlyphMaps = Vec::new();
    let mut embedded: Vec<Option<FaceObjects>> = fonts.faces.iter().map(|_| None).collect();
    for variant in &fonts.variants {
        context.check_deadline()?;
        let Some(face) = fonts.faces.get(variant.face) else {
            continue;
        };
        let Some(slot) = embedded.get_mut(variant.face) else {
            continue;
        };
        if slot.is_none() {
            *slot = Some(embed_face(file, face, context)?);
        }
        let Some(objects) = slot.as_ref() else {
            continue;
        };
        if let Some(map) = &objects.map {
            if let Some(slot) = maps.iter_mut().find(|(k, _)| k == &variant.name) {
                slot.1 = map.clone();
            } else {
                maps.push((variant.name.clone(), map.clone()));
            }
        }
        let mono = face.mono;
        let bold = variant.bold || face.bold;
        let suffix = match (variant.bold, variant.italic) {
            (true, true) => "-BoldOblique",
            (true, false) => "-Bold",
            (false, true) => "-Oblique",
            (false, false) => "",
        };
        let name = format!("{}{suffix}", objects.name);
        let flags = 4
            | u32::from(mono)
            | if variant.italic { 64 } else { 0 }
            | if bold { 0x40000 } else { 0 };
        let angle = if variant.italic {
            -12.0
        } else {
            objects.italic_angle
        };
        let [x1, y1, x2, y2] = objects.bbox;
        let (descriptor, cid, type0) = (file.alloc(), file.alloc(), file.alloc());
        file.object_fmt(
            descriptor,
            format_args!(
                "<< /Type /FontDescriptor /FontName /{name} /Flags {flags} /FontBBox [{x1} {y1} {x2} {y2}] /ItalicAngle {} /Ascent {} /Descent {} /CapHeight {} /StemV {} /FontWeight {} /{} {} 0 R >>",
                Num(angle),
                objects.ascent,
                objects.descent,
                objects.cap_height,
                if bold { 120 } else { 80 },
                if bold { 700 } else { 400 },
                if objects.kind == Program::TrueType { "FontFile2" } else { "FontFile3" },
                objects.program
            ),
        )?;
        let (subtype, map) = if objects.kind == Program::TrueType {
            ("CIDFontType2", " /CIDToGIDMap /Identity")
        } else {
            ("CIDFontType0", "")
        };
        file.object_fmt(
            cid,
            format_args!(
                "<< /Type /Font /Subtype /{subtype} /BaseFont /{name} /CIDSystemInfo {} /FontDescriptor {descriptor} 0 R /W {}{map} >>",
                objects.system_info, objects.widths
            ),
        )?;
        file.object_fmt(
            type0,
            format_args!(
                "<< /Type /Font /Subtype /Type0 /BaseFont /{name} /Encoding /Identity-H /DescendantFonts [{cid} 0 R] /ToUnicode {} 0 R >>",
                objects.to_unicode
            ),
        )?;
        let _ = write!(entries, " /{} {type0} 0 R", variant.name);
    }
    Ok(WrittenFonts { entries, maps })
}

/// Returns the first used CFF face that the PDF cannot embed, with the
/// cause: the subsetter refuses its glyphs, or the face is too large to
/// subset and is CID-keyed without one CID for each glyph. The writer then
/// lays out the document again without the face, so the text uses the next
/// face of its fallback chain. A CFF face that this function accepts embeds
/// as a subset, or whole with `W_PDF_FONT_NOT_SUBSET` when it is too
/// large.
pub(super) fn unusable_face(fonts: &Fonts) -> Option<(Arc<FaceData>, FontError)> {
    fonts
        .faces
        .iter()
        .filter(|face| face.data.is_cff() && !face.used.is_empty())
        .find_map(|face| {
            let data = face.data.face();
            match subset(&data, &face.used) {
                Err(FontError::Overflow(_)) if whole_cff_maps(&data) => None,
                Err(error) => Some((Arc::clone(&face.data), error)),
                Ok(_) => None,
            }
        })
}

/// Returns `true` when the content stream can select each glyph of a
/// whole CFF face: by glyph ID for a name-keyed face, by CID for a
/// CID-keyed face with one CID for each glyph.
fn whole_cff_maps(data: &weavon_font::Face<'_>) -> bool {
    !data.is_cid_keyed_cff() || data.cid_map().is_some()
}

/// Writes the font program and the `/ToUnicode` CMap of a face. A face
/// embeds as a subset. [`unusable_face`] accepted each CFF face, so its
/// subset fails only when it is too large for the CFF format: the face then
/// embeds whole with the warning `W_PDF_FONT_NOT_SUBSET`. A face of a
/// collection embeds as a standalone font. The glyphs of a whole CID-keyed
/// CFF face go into the PDF by CID, from the charset of the font. A
/// TrueType face that cannot be subset embeds whole.
fn embed_face(file: &mut PdfFile, face: &Face, context: &mut Context) -> Result<FaceObjects> {
    let data = face.data.face();
    let standalone = || -> Result<Vec<u8>> {
        data.standalone_sfnt()
            .map(std::borrow::Cow::into_owned)
            .map_err(|error| {
                pdf_err(format!(
                    "The embedded PDF engine cannot extract a font face: {error}."
                ))
            })
    };
    let upem = i64::from(data.units_per_em().max(1));
    let scale = |value: i64| value.wrapping_mul(1000).checked_div(upem).unwrap_or(0);
    // The widths and the `/ToUnicode` CMap of the used glyphs, by the code
    // that the content stream gives for each glyph.
    let coded = |code: &dyn Fn(GlyphId) -> u16| -> (Vec<(u16, u16)>, Vec<u8>) {
        let mut widths: Vec<(u16, u16)> = face
            .used
            .keys()
            .map(|glyph| (code(*glyph), data.advance(*glyph)))
            .collect();
        let mut text: Vec<(u16, String)> = face
            .used
            .iter()
            .map(|(glyph, chars)| (code(*glyph), chars.iter().collect()))
            .collect();
        widths.sort_cold();
        text.sort_cold();
        (widths, to_unicode_cmap(&text))
    };
    let cff = face.data.is_cff();
    let (kind, program, map, widths, cmap) = match subset(&data, &face.used) {
        Ok(subset) => (
            match subset.format {
                SubsetFormat::TrueType => Program::TrueType,
                SubsetFormat::Cff => Program::Cff,
            },
            subset.bytes,
            Some(subset.gid_map),
            subset.widths,
            subset.to_unicode_cmap,
        ),
        Err(error @ FontError::Overflow(_)) if cff && whole_cff_maps(&data) => {
            context.emit_diagnostic(
                Diagnostic::warning(
                    "W_PDF_FONT_NOT_SUBSET",
                    format!(
                        "The font {} cannot be subset ({error}), so the PDF embeds the whole font.",
                        face.data.postscript_name().unwrap_or("without a name")
                    ),
                )
                .with_help("Use a font with fewer or simpler glyphs to make the PDF smaller."),
            );
            match data.cid_map() {
                // The content stream selects the glyphs of a CID-keyed face by CID.
                Some(cids) => {
                    let cid = |glyph: GlyphId| cids.get(usize::from(glyph.0)).copied().unwrap_or(0);
                    let map = GidMap::from_sorted(
                        face.used
                            .keys()
                            .map(|glyph| (*glyph, cid(*glyph)))
                            .collect(),
                    );
                    let (widths, cmap) = coded(&cid);
                    (Program::OpenType, standalone()?, Some(map), widths, cmap)
                }
                None => {
                    let (widths, cmap) = coded(&|glyph| glyph.0);
                    (Program::OpenType, standalone()?, None, widths, cmap)
                }
            }
        }
        // `unusable_face` removed each such face before the writer started.
        Err(error) if cff => {
            return Err(pdf_err(format!(
                "the font {} cannot be subset ({error})",
                face.data.postscript_name().unwrap_or("without a name")
            )));
        }
        Err(_) => {
            let (widths, cmap) = coded(&|glyph| glyph.0);
            (Program::TrueType, standalone()?, None, widths, cmap)
        }
    };
    let digest = sha256_parts(&[&program]);
    let tag: String = digest[..6]
        .iter()
        .map(|byte| char::from(b'A' + byte % 26))
        .collect();
    let base: String = face
        .data
        .postscript_name()
        .unwrap_or("Font")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(48)
        .collect();
    let base = if base.is_empty() {
        "Font".to_owned()
    } else {
        base
    };
    let program_id = file.alloc();
    let to_unicode = file.alloc();
    match kind {
        Program::Cff => file.flate_stream(program_id, " /Subtype /CIDFontType0C", &program)?,
        Program::OpenType => file.flate_stream(program_id, " /Subtype /OpenType", &program)?,
        Program::TrueType => file.flate_stream(
            program_id,
            &format!(" /Length1 {}", program.len()),
            &program,
        )?,
    }
    file.flate_stream(to_unicode, "", &cmap)?;
    let metrics = data.metrics();
    let mut bbox = [
        0i64,
        scale(i64::from(metrics.descender)),
        1000,
        scale(i64::from(metrics.ascender)),
    ];
    for glyph in face.used.keys() {
        if let Some(rect) = data.bbox(*glyph) {
            bbox[0] = bbox[0].min(scale(i64::from(rect.x_min)));
            bbox[1] = bbox[1].min(scale(i64::from(rect.y_min)));
            bbox[2] = bbox[2].max(scale(i64::from(rect.x_max)));
            bbox[3] = bbox[3].max(scale(i64::from(rect.y_max)));
        }
    }
    Ok(FaceObjects {
        program: program_id,
        to_unicode,
        widths: w_array(&widths, upem),
        kind,
        name: format!("{tag}+{base}"),
        bbox,
        ascent: scale(i64::from(metrics.ascender)),
        descent: scale(i64::from(metrics.descender)),
        cap_height: scale(i64::from(if metrics.cap_height > 0 {
            metrics.cap_height
        } else {
            metrics.ascender
        })),
        italic_angle: f64::from(metrics.italic_angle),
        map,
        // A subset uses `Adobe-Identity-0`; a whole CID-keyed face keeps
        // its character collection.
        system_info: cid_system_info(if kind == Program::OpenType {
            data.cid_system_info()
        } else {
            None
        }),
    })
}

/// Returns a CIDFont `/W` array for (glyph ID, advance) pairs in order.
fn w_array(widths: &[(u16, u16)], upem: i64) -> String {
    let mut out = String::from("[");
    let mut prev: Option<u16> = None;
    for &(glyph, advance) in widths {
        let width = (i64::from(advance) * 1000 + upem / 2) / upem;
        if prev.is_some_and(|p| p.checked_add(1) == Some(glyph)) {
            let _ = write!(out, " {width}");
        } else {
            if prev.is_some() {
                out.push_str("] ");
            }
            let _ = write!(out, "{glyph} [{width}");
        }
        prev = Some(glyph);
    }
    if prev.is_some() {
        out.push(']');
    }
    out.push(']');
    out
}

/// Maps the glyph IDs in the hex strings of a content stream to the subset
/// glyph IDs of the current font. The engine writes each content stream,
/// so the strings are hex strings with four digits for each glyph, and a
/// `Tf` operator selects the font before them.
pub(super) fn remap_glyphs(content: &str, maps: &GlyphMaps) -> String {
    if maps.is_empty() {
        return content.to_owned();
    }
    let bytes = content.as_bytes();
    let mut out = String::with_capacity(content.len());
    let mut map: Option<&GidMap> = None;
    let mut name: &str = "";
    let mut copied = 0;
    let mut index = 0;
    // A hex string in a dictionary, for example `/ActualText`, is text.
    let mut depth = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'<' if bytes.get(index + 1) == Some(&b'<') => {
                depth += 1;
                index += 2;
            }
            b'>' if bytes.get(index + 1) == Some(&b'>') => {
                depth = depth.saturating_sub(1);
                index += 2;
            }
            b'<' => {
                let end = content
                    .get(index..)
                    .and_then(|s| s.find('>'))
                    .map_or(bytes.len(), |end| index + end);
                if let Some(map) = map.filter(|_| depth == 0) {
                    if let Some(prefix) = content.get(copied..=index) {
                        out.push_str(prefix);
                    }
                    if let Some(hex_bytes) = bytes.get(index + 1..end) {
                        for chunk in hex_bytes.chunks(4) {
                            let glyph = std::str::from_utf8(chunk)
                                .ok()
                                .and_then(|hex| u16::from_str_radix(hex, 16).ok())
                                .unwrap_or(0);
                            let mapped = map.get(&GlyphId(glyph)).copied().unwrap_or(0);
                            let _ = write!(out, "{mapped:04X}");
                        }
                    }
                    copied = end;
                }
                index = end + 1;
            }
            b'/' => {
                let start = index + 1;
                let mut end = start;
                while bytes
                    .get(end)
                    .is_some_and(|b| !matches!(b, b' ' | b'\n' | b'/' | b'<' | b'>' | b'[' | b'('))
                {
                    end += 1;
                }
                name = content.get(start..end).unwrap_or("");
                index = end;
            }
            b'T' if bytes.get(index + 1) == Some(&b'f')
                && index.checked_sub(1).and_then(|i| bytes.get(i)) == Some(&b' ')
                && bytes
                    .get(index + 2)
                    .is_none_or(|next| matches!(next, b' ' | b'\n')) =>
            {
                map = maps.iter().find(|(k, _)| k == name).map(|(_, v)| v);
                index += 2;
            }
            _ => index += 1,
        }
    }
    if let Some(tail) = content.get(copied.min(content.len())..) {
        out.push_str(tail);
    }
    out
}

/// Writes a form XObject. Its matrix maps the form to the unit square, as
/// an image, so one drawing operator places both.
fn write_form(
    file: &mut PdfFile,
    form: &Form,
    id: u32,
    resources: u32,
    font_entries: &str,
    maps: &GlyphMaps,
) -> Result<()> {
    match form {
        Form::Vector {
            ops,
            width,
            height,
            gstates,
        } => {
            let (w, h) = (width.max(0.01), height.max(0.01));
            let res_ref = if gstates.is_empty() {
                format!("{resources} 0 R")
            } else {
                let mut gs_dict = String::new();
                for gs in gstates {
                    let _ = write!(
                        gs_dict,
                        " /{} << /Type /ExtGState /ca {} /CA {} >>",
                        gs.name,
                        Real(f64::from(gs.fill_alpha)),
                        Real(f64::from(gs.stroke_alpha))
                    );
                }
                format!(
                    "<< /Font <<{font_entries} >> /ExtGState <<{gs_dict} >> /ProcSet [/PDF /Text] >>"
                )
            };
            file.flate_stream_fmt(
                id,
                format_args!(
                    " /Type /XObject /Subtype /Form /BBox [0 0 {} {}] /Matrix [{} 0 0 {} 0 0] /Resources {res_ref}",
                    Num(w),
                    Num(h),
                    Real(1.0 / w),
                    Real(1.0 / h)
                ),
                remap_glyphs(ops, maps).as_bytes(),
            )
        }
        Form::Page(page) => write_page_form(file, page, id),
        Form::Svg { .. } => file.flate_stream_fmt(
            id,
            format_args!(
                " /Type /XObject /Subtype /Form /BBox [0 0 1 1] /Resources {resources} 0 R"
            ),
            b"",
        ),
    }
}

/// Writes an imported PDF's copied objects once and emits each of its pages
/// as a standalone `/Page` object, preserving `/Annots`, `/Group`, and `/UserUnit`.
/// When stamped with watermark/Bates overlays, wraps the imported page's content
/// stream inside an isolated Form XObject so unbalanced `q`/`Q` or graphics state
/// mutations in the imported page can never corrupt the stamps.
#[expect(
    clippy::too_many_arguments,
    reason = "imported page emission coordinates document objects, stamps, and global page indexing"
)]
fn write_imported_document(
    file: &mut PdfFile,
    doc: &ImportedDocument,
    doc_page_ids: &[(u32, u32)],
    pages_parent: u32,
    font_entries: &str,
    watermark_gs_id: Option<u32>,
    maps: &GlyphMaps,
    overlays: &[String],
    global_page_idx: &mut usize,
    context: &Context,
) -> Result<()> {
    let imported_page_obj_ids: Vec<u32> = doc_page_ids.iter().map(|(id, _)| *id).collect();
    let obj_ids: Vec<u32> = doc.objects.iter().map(|_| file.alloc()).collect();
    for (object, &object_id) in doc.objects.iter().zip(&obj_ids) {
        context.check_deadline()?;
        file.begin(object_id);
        match &object.stream {
            Some(data) => {
                let dict = doc.serialize_dict(
                    &object.value,
                    &obj_ids,
                    &imported_page_obj_ids,
                    Some(data.len()),
                );
                file.buf.extend(dict.as_bytes());
                file.buf.extend(b"\nstream\n");
                file.buf.extend(data);
                file.buf.extend(b"\nendstream");
            }
            None => file.buf.extend(
                doc.serialize(&object.value, &obj_ids, &imported_page_obj_ids)
                    .as_bytes(),
            ),
        }
        file.end()?;
    }

    for (page, &(page_id, content_id)) in doc.pages.iter().zip(doc_page_ids) {
        context.check_deadline()?;
        let overlay = overlays
            .get(*global_page_idx)
            .map(String::as_str)
            .unwrap_or("");
        *global_page_idx += 1;

        let imported_resources = doc.serialize(&page.resources, &obj_ids, &imported_page_obj_ids);
        let [mx1, my1, mx2, my2] = page.media_box;
        let resources_str = if overlay.is_empty() {
            file.flate_stream(content_id, "", &page.content)?;
            imported_resources
        } else {
            // Wrap imported page content in a Form XObject so its graphics state and
            // resource namespace are completely isolated from our watermark/Bates stamps.
            let form_id = file.alloc();
            let [bx1, by1, bx2, by2] = match page.crop_box {
                Some([cx1, cy1, cx2, cy2]) => {
                    [mx1.min(cx1), my1.min(cy1), mx2.max(cx2), my2.max(cy2)]
                }
                None => [mx1, my1, mx2, my2],
            };
            file.flate_stream(
                form_id,
                &format!(
                    " /Type /XObject /Subtype /Form /BBox [{} {} {} {}] /Resources {imported_resources}",
                    Num(bx1),
                    Num(by1),
                    Num(bx2),
                    Num(by2),
                ),
                &page.content,
            )?;

            let remapped = remap_glyphs(overlay, maps);
            let mut content = String::with_capacity(remapped.len() + 32);
            content.push_str("q\n/WvnImpPage Do\nQ\n");
            content.push_str(&remapped);
            file.flate_stream(content_id, "", content.as_bytes())?;

            let gs_entry = watermark_gs_id.map_or(String::new(), |gs_id| {
                format!(" /ExtGState << /{WATERMARK_GS_NAME} {gs_id} 0 R >>")
            });
            format!(
                "<< /XObject << /WvnImpPage {form_id} 0 R >> /Font <<{font_entries} >>{gs_entry} /ProcSet [/PDF /Text /ImageB /ImageC /ImageI] >>"
            )
        };

        let media_box = format!("[{} {} {} {}]", Num(mx1), Num(my1), Num(mx2), Num(my2));
        let crop_box = page.crop_box.map_or(String::new(), |[cx1, cy1, cx2, cy2]| {
            format!(
                " /CropBox [{} {} {} {}]",
                Num(cx1),
                Num(cy1),
                Num(cx2),
                Num(cy2)
            )
        });
        let rotate = page
            .rotate
            .filter(|&angle| angle != 0)
            .map_or(String::new(), |angle| format!(" /Rotate {angle}"));
        let annots = page.annots.as_ref().map_or(String::new(), |obj| {
            format!(
                " /Annots {} /Tabs /S",
                doc.serialize(obj, &obj_ids, &imported_page_obj_ids)
            )
        });
        let group = page.group.as_ref().map_or(String::new(), |obj| {
            format!(
                " /Group {}",
                doc.serialize(obj, &obj_ids, &imported_page_obj_ids)
            )
        });
        let user_unit = page
            .user_unit
            .map_or(String::new(), |u| format!(" /UserUnit {}", Real(u)));
        file.object_fmt(
            page_id,
            format_args!(
                "<< /Type /Page /Parent {pages_parent} 0 R /MediaBox {media_box}{crop_box}{rotate}{user_unit}{group}{annots} /Resources {resources_str} /Contents {content_id} 0 R >>"
            ),
        )?;
    }
    Ok(())
}

/// Writes an imported page as a form XObject with its objects.
fn write_page_form(file: &mut PdfFile, page: &ImportedPage, id: u32) -> Result<()> {
    let ids: Vec<u32> = page.objects.iter().map(|_| file.alloc()).collect();
    for (object, &object_id) in page.objects.iter().zip(&ids) {
        file.begin(object_id);
        match &object.stream {
            Some(data) => {
                let dict = page.serialize_dict(&object.value, &ids, Some(data.len()));
                file.buf.extend(dict.as_bytes());
                file.buf.extend(b"\nstream\n");
                file.buf.extend(data);
                file.buf.extend(b"\nendstream");
            }
            None => file
                .buf
                .extend(page.serialize(&object.value, &ids).as_bytes()),
        }
        file.end()?;
    }
    let [x1, y1, x2, y2] = page.bbox;
    let (w, h) = ((x2 - x1).max(0.01), (y2 - y1).max(0.01));
    file.flate_stream(
        id,
        &format!(
            " /Type /XObject /Subtype /Form /BBox [{} {} {} {}] /Matrix [{} 0 0 {} {} {}] /Resources {}",
            Num(x1),
            Num(y1),
            Num(x2),
            Num(y2),
            Real(1.0 / w),
            Real(1.0 / h),
            Real(-x1 / w),
            Real(-y1 / h),
            page.serialize(&page.resources, &ids)
        ),
        &page.content,
    )
}

/// A number with up to six decimals, for matrix entries.
struct Real(f64);

impl fmt::Display for Real {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let value = if self.0.is_finite() {
            self.0.clamp(-1e9, 1e9)
        } else {
            0.0
        };
        let text = format!("{value:.6}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        f.write_str(if text == "-0" || text.is_empty() {
            "0"
        } else {
            text
        })
    }
}

/// Writes the outline tree. Each heading is the child of the nearest
/// earlier heading with a lower level.
fn write_outlines(
    file: &mut PdfFile,
    root: u32,
    ids: &[u32],
    outlines: &[Outline],
    dest: &dyn Fn(usize, f64, f64) -> String,
    context: &Context,
) -> Result<()> {
    let count = outlines.len();
    let mut parent: Vec<Option<usize>> = vec![None; count];
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); count];
    let mut top: Vec<usize> = Vec::new();
    let mut stack: Vec<usize> = Vec::new();
    let id_of = |idx: usize| ids.get(idx).copied().unwrap_or(0);
    for (index, outline) in outlines.iter().enumerate() {
        while stack
            .last()
            .is_some_and(|&open| outlines.get(open).is_some_and(|o| o.level >= outline.level))
        {
            stack.pop();
        }
        match stack.last() {
            Some(&open) => {
                if let Some(slot) = parent.get_mut(index) {
                    *slot = Some(open);
                }
                if let Some(list) = children.get_mut(open) {
                    list.push(index);
                }
            }
            None => top.push(index),
        }
        stack.push(index);
    }
    // Each item comes after its descendants in walk order, so one reverse
    // pass gives the descendant counts.
    let mut descendants = vec![0usize; count];
    for index in (0..count).rev() {
        if let Some(open) = parent.get(index).copied().flatten() {
            let add = descendants.get(index).copied().unwrap_or(0) + 1;
            if let Some(slot) = descendants.get_mut(open) {
                *slot += add;
            }
        }
    }
    let mut prev: Vec<Option<usize>> = vec![None; count];
    let mut next: Vec<Option<usize>> = vec![None; count];
    for list in children.iter().chain(std::iter::once(&top)) {
        for pair in list.windows(2) {
            if let [a, b] = *pair {
                if let Some(slot) = next.get_mut(a) {
                    *slot = Some(b);
                }
                if let Some(slot) = prev.get_mut(b) {
                    *slot = Some(a);
                }
            }
        }
    }
    for (index, outline) in outlines.iter().enumerate() {
        if index.is_multiple_of(4096) {
            context.check_deadline()?;
        }
        let mut body = format!(
            "<< /Title {} /Parent {} 0 R",
            text_string(&outline.title),
            parent.get(index).copied().flatten().map_or(root, id_of)
        );
        if let Some(before) = prev.get(index).copied().flatten() {
            let _ = write!(body, " /Prev {} 0 R", id_of(before));
        }
        if let Some(after) = next.get(index).copied().flatten() {
            let _ = write!(body, " /Next {} 0 R", id_of(after));
        }
        if let Some(ch) = children.get(index)
            && let (Some(&first), Some(&last)) = (ch.first(), ch.last())
        {
            let _ = write!(
                body,
                " /First {} 0 R /Last {} 0 R /Count {}",
                id_of(first),
                id_of(last),
                descendants.get(index).copied().unwrap_or(0)
            );
        }
        let _ = write!(
            body,
            " /Dest {} >>",
            dest(outline.page, outline.x, outline.y)
        );
        file.object(id_of(index), &body)?;
    }
    let first = top.first().map_or(0, |&index| id_of(index));
    let last = top.last().map_or(0, |&index| id_of(index));
    file.object_fmt(
        root,
        format_args!("<< /Type /Outlines /First {first} 0 R /Last {last} 0 R /Count {count} >>"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cid_system_info_gives_the_character_collection_of_the_face() {
        assert_eq!(
            cid_system_info(None),
            "<< /Registry (Adobe) /Ordering (Identity) /Supplement 0 >>"
        );
        let japan = CidSystemInfo {
            registry: "Adobe".to_owned(),
            ordering: "Japan1".to_owned(),
            supplement: 6,
        };
        assert_eq!(
            cid_system_info(Some(japan)),
            "<< /Registry (Adobe) /Ordering (Japan1) /Supplement 6 >>"
        );
    }

    #[test]
    fn formats_numbers_dates_and_strings() {
        assert_eq!(Num(12.0).to_string(), "12");
        assert_eq!(Num(12.345).to_string(), "12.35");
        assert_eq!(Num(-0.001).to_string(), "0");
        assert_eq!(Num(0.5).to_string(), "0.5");
        assert_eq!(pdf_date(0), "D:19700101000000Z");
        assert_eq!(pdf_date(1_700_000_000), "D:20231114221320Z");
        assert_eq!(text_string("A\u{e9}"), "<FEFF004100E9>");
        let mut out = String::new();
        push_literal(&mut out, b"a(b)\\c\x97");
        assert_eq!(out, "(a\\(b\\)\\\\c\\227)");
        assert_eq!(uri_string("https://x.org/a b"), "(https://x.org/a%20b)");
    }

    #[test]
    fn remapping_keeps_the_hex_strings_of_dictionaries() {
        let maps: GlyphMaps = vec![(
            "F1".to_owned(),
            GidMap::from([(GlyphId(9), 3), (GlyphId(5), 4)]),
        )];
        let content = "/Artifact <</Type /Pagination /Subtype /Footer>> BDC EMC /P <</MCID 0>> BDC BT /F1 11 Tf <0005> Tj /Span << /ActualText <FEFF2215> >> BDC /F1 11 Tf <0009> Tj EMC ET EMC";
        assert_eq!(
            remap_glyphs(content, &maps),
            "/Artifact <</Type /Pagination /Subtype /Footer>> BDC EMC /P <</MCID 0>> BDC BT /F1 11 Tf <0004> Tj /Span << /ActualText <FEFF2215> >> BDC /F1 11 Tf <0003> Tj EMC ET EMC"
        );
    }

    #[test]
    fn numbers_that_are_not_finite_stay_valid_pdf_syntax() {
        let cases = [
            (f64::INFINITY, "0"),
            (f64::NEG_INFINITY, "0"),
            (f64::NAN, "0"),
            (1e308, "1000000000"),
            (-1e308, "-1000000000"),
            (1e9 + 50.0, "1000000000"),
            (-(1e9 + 50.0), "-1000000000"),
            (-0.001, "0"),
            (12.345, "12.35"),
            (0.5, "0.5"),
        ];
        for (value, expected) in cases {
            assert_eq!(Num(value).to_string(), expected, "Num({value})");
            let mut buf = String::new();
            push_num(&mut buf, value);
            assert_eq!(buf, expected, "push_num({value})");
        }
    }

    #[test]
    fn dates_keep_four_digit_years() {
        assert_eq!(pdf_date(i64::MIN), "D:00000101000000Z");
        assert_eq!(pdf_date(i64::MAX), "D:99991231235959Z");
    }

    #[test]
    fn xml_escape_leaves_out_characters_that_xml_does_not_allow() {
        assert_eq!(
            xml_escape("a\u{FFFE}b\u{FFFF}c\u{1}d\re<&\t\n"),
            "abcde&lt;&amp;\t\n"
        );
    }
}
