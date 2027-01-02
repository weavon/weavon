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
use weavon_archive::gather::{Gather as _, Put as _};
use weavon_ast::SortCold as _;

use weavon_core::shared::{civil_date, sha256_parts};
use weavon_core::{Context, Diagnostic};

use crate::{PdfResult as Result, pdf_err};
use weavon_data::fonts::srgb_v2_icc;
use weavon_font::{
    CidSystemInfo, Direction, FaceData, FontError, GidMap, GlyphId, SubsetFormat, subset,
    to_unicode_cmap,
};

use super::DocInfo;
use super::image::{Deflater, Filter, Form, Image};
use super::page_import::{ImportedDocument, ImportedPage};
use weavon_data::push_u64;
use weavon_typeset::display::DisplayList;
use weavon_typeset::font::{Face, Fonts};
use weavon_typeset::layout::{Action, Annot, Outline, Rendered};
use weavon_typeset::text::{push_num, push_parts};
use weavon_typeset::workers::share;
use weavon_vector::{PdfDirectResource, PdfResources, PdfXObjectData};

mod conformance;
mod content;
mod fonts;
mod metadata;
mod struct_tree;
mod syntax;
mod xobjects;

pub(super) use content::{PAGE_CANVAS, hex_content};
use content::{push_font_name, push_image_name, subset_content};
#[cfg(test)]
use fonts::cid_system_info;
use fonts::{GlyphMaps, WrittenFonts, write_fonts};
pub(super) use fonts::{remap_glyphs, unusable_face};
#[cfg(test)]
use metadata::xml_escape;
use metadata::{Real, language_tag, push_real, write_outlines, xmp};
use struct_tree::{AnnotRef, tree_objects};
pub(super) use syntax::{Num, pdf_date, push_literal, text_string};
use syntax::{date_parts, push_digits, push_i64, push_rect, push_ref, uri_string};
use xobjects::{rect_text, write_form, write_image, write_imported_documents};

/// External PDF documents to prepend before and append after the body pages.
#[derive(Default)]
pub(super) struct AssemblyDocs {
    pub(super) prepend: Vec<ImportedDocument>,
    pub(super) append: Vec<ImportedDocument>,
}

/// Per-page watermark and Bates stamp overlays in global page
/// order (prepended pages, then body pages, then appended pages).
#[derive(Default)]
pub(super) struct PageStamps {
    /// One overlay per global page (empty if unstamped).
    pub(super) overlays: Vec<DisplayList>,
    /// Whether any overlay references the translucent watermark graphics state `/WvnWmGs`.
    pub(super) has_watermark: bool,
}

/// The ExtGState resource name used for translucent diagonal watermarks.
pub(super) const WATERMARK_GS_NAME: &str = "WvnWmGs";

const MIN_SHARED_BYTES: usize = 256 << 10;
const MAX_WAITING_PAGES: usize = 1024;
const DIGEST_PART_BYTES: usize = 64 << 10;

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
    /// seed is the epoch seconds, so the identifier is the same on each run.
    /// Without it, the seed is the current time with nanoseconds.
    pub(super) id_seed: Vec<u8>,
}

/// A PDF file in progress.
struct PdfFile {
    buf: Vec<u8>,
    offsets: Vec<Option<usize>>,
    limit: u64,
    stream_bytes: usize,
    max_tokens: usize,
    plain_bytes: usize,
}

impl PdfFile {
    fn new(limit: u64) -> Self {
        PdfFile {
            buf: b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n".to_vec(),
            offsets: Vec::new(),
            limit,
            stream_bytes: 0,
            max_tokens: 0,
            plain_bytes: 0,
        }
    }

    /// Reserves the next object number.
    fn alloc(&mut self) -> u32 {
        self.offsets.put(None);
        self.offsets.len() as u32
    }

    #[inline(never)]
    fn alloc_many(&mut self, count: usize) -> Vec<u32> {
        (0..count).map(|_| self.alloc()).gather()
    }

    /// Reserves the object numbers of `count` pages and their contents.
    #[inline(never)]
    fn alloc_pages(&mut self, count: usize) -> Vec<(u32, u32)> {
        (0..count).map(|_| (self.alloc(), self.alloc())).gather()
    }

    fn alloc_imports(&mut self, docs: &[ImportedDocument]) -> Vec<Vec<(u32, u32)>> {
        docs.iter()
            .map(|doc| self.alloc_pages(doc.pages.len()))
            .gather()
    }

    #[inline(never)]
    fn begin(&mut self, id: u32) -> usize {
        let start = self.buf.len();
        if let Some(slot) = self.offsets.get_mut((id as usize).saturating_sub(1)) {
            *slot = Some(start);
        }
        let mut head = String::new();
        push_u64(&mut head, u64::from(id));
        head.push_str(" 0 obj\n");
        self.buf.extend_from_slice(head.as_bytes());
        start
    }

    #[inline(never)]
    fn end(&mut self) -> Result<()> {
        self.buf.extend_from_slice(b"\nendobj\n");
        self.check()
    }

    fn count_tokens(&mut self, start: usize) {
        let is_white = |byte: u8| byte <= b' ';
        let is_delimiter =
            |byte: u8| matches!(byte, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'/');
        let syntax = self.buf.get(start..).unwrap_or_default();
        let after = syntax.get(1..).unwrap_or_default();
        let starts = syntax.iter().zip(after).filter(|&(&before, &byte)| {
            !is_white(byte) & (is_white(before) | is_delimiter(before) | is_delimiter(byte))
        });
        self.max_tokens += 1 + starts.count();
    }

    #[inline(never)]
    fn check(&self) -> Result<()> {
        if self.buf.len() as u64 > self.limit {
            return Err(pdf_err(say!(
                "The PDF output exceeds {} bytes.",
                self.limit
            )));
        }
        Ok(())
    }

    #[inline(never)]
    fn object(&mut self, id: u32, body: &str) -> Result<()> {
        let start = self.begin(id);
        self.buf.extend_from_slice(body.as_bytes());
        self.count_tokens(start);
        self.end()
    }

    /// Writes a stream object. `entries` are more dictionary entries, each
    /// with a leading space.
    #[inline(never)]
    fn stream(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<()> {
        let start = self.begin(id);
        let mut head = String::from("<< /Length ");
        push_u64(&mut head, data.len() as u64);
        push_parts(&mut head, &[entries, " >>\nstream\n"]);
        self.buf.extend_from_slice(head.as_bytes());
        self.count_tokens(start);
        self.buf.extend_from_slice(data);
        self.stream_bytes += data.len();
        self.buf.extend_from_slice(b"\nendstream");
        self.end()
    }

    /// Writes a stream object with the data compressed by zlib.
    #[inline(never)]
    fn flate_stream(&mut self, id: u32, entries: &str, data: &[u8]) -> Result<()> {
        let stream = Flate::new(&mut Deflater::default(), data)?;
        self.compressed_stream(id, entries, &stream)
    }

    fn compressed_stream(&mut self, id: u32, entries: &str, stream: &Flate) -> Result<()> {
        self.plain_bytes += stream.plain_bytes;
        let dict = weavon_ast::join_text!(" /Filter /FlateDecode", entries);
        self.stream(id, &dict, &stream.data)
    }

    #[inline(never)]
    fn finish(mut self, root: u32, info: u32, id_seed: &[u8], threads: usize) -> Result<Vec<u8>> {
        let mut id = String::with_capacity(32);
        for &byte in &file_digest(&self.buf, id_seed, threads)[..16] {
            id.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
            id.push(char::from(b"0123456789abcdef"[usize::from(byte & 0xF)]));
        }
        let start = self.buf.len();
        let size = self.offsets.len() + 1;
        let xref = weavon_ast::join_text!("xref\n0 ", size, "\n0000000000 65535 f \n");
        self.buf.extend_from_slice(xref.as_bytes());
        for offset in &self.offsets {
            let offset = offset.ok_or_else(|| {
                pdf_err(cold!("The embedded PDF engine left an object unwritten."))
            })?;
            let mut row = [b'0'; 20];
            row[10..].copy_from_slice(b" 00000 n \n");
            let mut n = offset;
            for slot in row[..10].iter_mut().rev() {
                *slot = b'0' + (n % 10) as u8;
                n /= 10;
            }
            self.buf.extend_from_slice(&row);
        }
        let trailer = say!(
            "trailer
<< /Size {} /Root {} 0 R /Info {} 0 R /ID [<{}> <{}>] >>
startxref
{}
%%EOF
",
            size,
            root,
            info,
            id,
            id,
            start
        );
        self.buf.extend_from_slice(trailer.as_bytes());
        self.check()?;
        Ok(self.buf)
    }
}

fn file_digest(file: &[u8], id_seed: &[u8], threads: usize) -> [u8; 32] {
    let parts: Vec<&[u8]> = file.chunks(DIGEST_PART_BYTES).gather();
    let threads = if file.len() < MIN_SHARED_BYTES {
        1
    } else {
        threads
    };
    let digest = |part: &[u8]| sha256_parts(&[part]);
    let done = share(parts.len(), threads, |_: &mut (), index| {
        Some(digest(parts.get(index)?))
    });
    let digests: Vec<[u8; 32]> = (done.into_iter().zip(&parts))
        .map(|(done, part)| done.unwrap_or_else(|| digest(part)))
        .collect();
    sha256_parts(&[digests.as_flattened(), id_seed])
}

struct Flate {
    plain_bytes: usize,
    data: Vec<u8>,
}

impl Flate {
    fn new(deflater: &mut Deflater, data: &[u8]) -> Result<Self> {
        let plain_bytes = data.len();
        let data = deflater
            .compress(data)
            .map_err(|error| pdf_err(say!("The stream compression failed: {}", error)))?;
        Ok(Self { plain_bytes, data })
    }
}

pub(super) struct Assembled {
    pub(super) bytes: Vec<u8>,
    pub(super) proves_ua: bool,
}

/// Writes the pages, the links, the outline, the images, the structure
/// tree and the metadata as a PDF file.
#[expect(
    clippy::too_many_arguments,
    reason = "the pages and the images come from different stages"
)]
pub(super) fn assemble(
    rendered: &Rendered,
    images: &[Image],
    info: &DocInfo,
    stamp: &Stamp,
    profile: Profile,
    attachments: &AssemblyDocs,
    stamps: &PageStamps,
    threads: usize,
    context: &mut Context,
) -> Result<Assembled> {
    let has_attachments = !attachments.prepend.is_empty() || !attachments.append.is_empty();
    check_attachments(profile, attachments, has_attachments, context)?;

    let mut file = PdfFile::new(context.limits.max_output_size);
    let ids = ObjectIds::allocate(&mut file, rendered, images, attachments, stamps);
    let ObjectIds {
        catalog,
        pages,
        info: info_id,
        resources,
        watermark_gs: watermark_gs_id,
        outline_root,
        metadata,
        ..
    } = ids;
    let page_ids = &ids.body_pages;
    let image_ids = &ids.images;

    if let Some(gs_id) = watermark_gs_id {
        file.object(gs_id, cold!("<< /Type /ExtGState /ca 0.16 /CA 0.16 >>"))?;
    }

    let fonts = write_fonts(&mut file, &rendered.fonts, context)?;
    let WrittenFonts {
        entries: font_entries,
        maps,
    } = &fonts;
    let mut resource_dict = weavon_ast::join_text!("<< /Font <<", font_entries, " >>");
    if let Some(gs_id) = watermark_gs_id {
        resource_dict.push_str(&weavon_ast::join_text!(
            " /ExtGState << /",
            WATERMARK_GS_NAME,
            " ",
            gs_id,
            " 0 R >>"
        ));
    }
    if image_ids.is_empty() {
        resource_dict.push_str(cold!(" /ProcSet [/PDF /Text] >>"));
    } else {
        resource_dict.push_str(" /XObject <<");
        for (index, &(id, _)) in image_ids.iter().enumerate() {
            resource_dict.push(' ');
            push_image_name(&mut resource_dict, index);
            push_ref(&mut resource_dict, id);
        }
        resource_dict.push_str(cold!(" >> /ProcSet [/PDF /Text /ImageB /ImageC] >>"));
    }
    file.object(resources, &resource_dict)?;
    drop(resource_dict);

    for (image, &(id, alpha_id)) in images.iter().zip(image_ids) {
        context.check_deadline()?;
        match &image.form {
            Some(form) => write_form(&mut file, form, id, resources, font_entries, maps)?,
            None => write_image(&mut file, image, id, alpha_id)?,
        }
    }

    let dest = |page: usize, x: f64, y: f64| {
        let page_id = page_ids.get(page).map_or(0, |p| p.0);
        let mut out = String::from("[");
        push_u64(&mut out, u64::from(page_id));
        out.push_str(" 0 R /XYZ ");
        push_num(&mut out, x);
        out.push(' ');
        push_num(&mut out, y);
        out.push_str(" null]");
        out
    };

    let annot_refs = write_annots(&mut file, rendered, &ids.annots, &dest)?;

    write_page_tree(
        &mut file,
        rendered,
        attachments,
        &ids,
        &fonts,
        stamps,
        threads,
        context,
    )?;

    drop(fonts);
    if let Some(root) = outline_root {
        write_outlines(
            &mut file,
            root,
            &ids.outlines,
            &rendered.outlines,
            &dest,
            context,
        )?;
    }

    context.check_deadline()?;
    let page_objects: Vec<u32> = page_ids.iter().map(|(id, _)| *id).collect();
    let tree = tree_objects(
        &rendered.tree,
        rendered.is_vertical(),
        &mut || file.alloc(),
        &page_objects,
        &annot_refs,
    );
    drop((page_objects, annot_refs));
    for (id, body) in tree.objects {
        file.object(id, &body)?;
    }

    let lang_code = language_tag(&info.lang);
    let intents = write_info_and_intents(
        &mut file,
        info_id,
        metadata,
        info,
        &lang_code,
        stamp.seconds,
        profile,
    )?;

    let names = if rendered.named_dests.is_empty() {
        String::new()
    } else {
        let dests_id = file.alloc();
        let mut body = String::from("<< /Names [");
        for (name, page, x, y) in &rendered.named_dests {
            if *page < page_ids.len() {
                body.push(' ');
                push_literal(&mut body, name.as_bytes());
                push_parts(&mut body, &[" ", &dest(*page, *x, *y)]);
            }
        }
        body.push_str(" ] >>");
        file.object(dests_id, &body)?;
        weavon_ast::join_text!(" /Names << /Dests ", dests_id, " 0 R >>")
    };
    let mut lang = String::new();
    push_literal(&mut lang, lang_code.as_bytes());
    let outlines = outline_root.map_or(String::new(), |root| {
        weavon_ast::join_text!(" /Outlines ", root, " 0 R /PageMode /UseOutlines")
    });
    let mark_info = if has_attachments && !profile.ua {
        ""
    } else {
        cold!(" /MarkInfo << /Marked true >>")
    };
    let direction = if rendered.is_vertical() {
        " /Direction /R2L"
    } else {
        ""
    };
    file.object(
        catalog,
        &say!(
            "<< /Type /Catalog /Pages {} 0 R{}{} /Lang {} /ViewerPreferences << /DisplayDocTitle true{} >>{} /StructTreeRoot {} 0 R /Metadata {} 0 R{} >>",
            pages,
            outlines,
            names,
            lang,
            direction,
            mark_info,
            tree.root,
            metadata,
            intents
        ),
    )?;
    let proves_ua = profile.ua
        && conformance::proves_ua(
            &file, rendered, images, info, &lang_code, stamps, &tree.kept,
        );
    Ok(Assembled {
        bytes: file.finish(catalog, info_id, &stamp.id_seed, threads)?,
        proves_ua,
    })
}

fn write_info_and_intents(
    file: &mut PdfFile,
    info_id: u32,
    metadata: u32,
    info: &DocInfo,
    lang_code: &str,
    seconds: i64,
    profile: Profile,
) -> Result<String> {
    let date = pdf_date(seconds);
    let mut info_dict = String::from("<<");
    if let Some(title) = &info.title {
        push_parts(&mut info_dict, &[" /Title ", &text_string(title)]);
    }
    if !info.authors.is_empty() {
        push_parts(
            &mut info_dict,
            &[" /Author ", &text_string(&info.authors.join(", "))],
        );
    }
    info_dict.push_str(&say!(
        " /Creator (Weavon) /Producer (Weavon Embedded PDF Engine) /CreationDate ({}) /ModDate ({}) >>",
        date,
        date
    ));
    file.object(info_id, &info_dict)?;
    file.stream(
        metadata,
        cold!(" /Type /Metadata /Subtype /XML"),
        xmp(info, lang_code, seconds, profile).as_bytes(),
    )?;
    let Some(_) = profile.archive else {
        return Ok(String::new());
    };
    let icc = srgb_v2_icc();
    if icc.is_empty() {
        return Err(pdf_err(cold!(
            "The sRGB color profile for PDF/A is missing."
        )));
    }
    let id = file.alloc();
    file.flate_stream(id, " /N 3", icc)?;
    Ok(say!(
        " /OutputIntents [<< /Type /OutputIntent /S /GTS_PDFA1 /OutputConditionIdentifier (sRGB) /RegistryName (http://www.color.org) /Info (sRGB IEC61966-2.1) /DestOutputProfile {} 0 R >>]",
        id
    ))
}

fn check_attachments(
    profile: Profile,
    attachments: &AssemblyDocs,
    has_attachments: bool,
    context: &mut Context,
) -> Result<()> {
    if profile.ua && has_attachments {
        return Err(pdf_err(cold!(
            "PDF/UA-1 cannot be combined with prepended or appended PDFs because imported pages cannot preserve full /StructTreeRoot and /ParentTree remapping."
        )));
    }
    if profile.archive.is_some() {
        for (kind, list) in [
            ("prepended", &attachments.prepend),
            ("appended", &attachments.append),
        ] {
            for (idx, doc) in list.iter().enumerate() {
                if doc.uses_device_cmyk() {
                    let message = say!(
                        "Cannot assemble {} PDF #{} under PDF/A-2: it uses DeviceCMYK color space, which is incompatible with the emitted sRGB OutputIntent.",
                        kind,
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
    Ok(())
}

struct ObjectIds {
    catalog: u32,
    pages: u32,
    info: u32,
    resources: u32,
    watermark_gs: Option<u32>,
    prepend_pages: Vec<Vec<(u32, u32)>>,
    body_pages: Vec<(u32, u32)>,
    append_pages: Vec<Vec<(u32, u32)>>,
    annots: Vec<u32>,
    outline_root: Option<u32>,
    outlines: Vec<u32>,
    images: Vec<(u32, Option<u32>)>,
    metadata: u32,
}

impl ObjectIds {
    fn allocate(
        file: &mut PdfFile,
        rendered: &Rendered,
        images: &[Image],
        attachments: &AssemblyDocs,
        stamps: &PageStamps,
    ) -> Self {
        let catalog = file.alloc();
        let pages = file.alloc();
        let info_id = file.alloc();
        let resources = file.alloc();
        let watermark_gs_id = stamps.has_watermark.then(|| file.alloc());
        let prepend_page_ids = file.alloc_imports(&attachments.prepend);
        let page_ids = file.alloc_pages(rendered.pages.len());
        let append_page_ids = file.alloc_imports(&attachments.append);
        let annot_ids = file.alloc_many(rendered.annots.len());
        let outline_root = (!rendered.outlines.is_empty()).then(|| file.alloc());
        let outline_ids = file.alloc_many(rendered.outlines.len());
        let image_ids: Vec<(u32, Option<u32>)> = images
            .iter()
            .map(|image| (file.alloc(), image.alpha.as_ref().map(|_| file.alloc())))
            .collect();
        let metadata = file.alloc();
        Self {
            catalog,
            pages,
            info: info_id,
            resources,
            watermark_gs: watermark_gs_id,
            prepend_pages: prepend_page_ids,
            body_pages: page_ids,
            append_pages: append_page_ids,
            annots: annot_ids,
            outline_root,
            outlines: outline_ids,
            images: image_ids,
            metadata,
        }
    }
}

fn link_text(annot: &Annot) -> &str {
    match &annot.action {
        _ if !annot.contents.is_empty() => &annot.contents,
        Action::Uri(uri) if !uri.is_empty() => uri,
        _ => "Link",
    }
}

fn write_annots(
    file: &mut PdfFile,
    rendered: &Rendered,
    annot_ids: &[u32],
    dest: &dyn Fn(usize, f64, f64) -> String,
) -> Result<Vec<Option<AnnotRef>>> {
    // Each tagged annotation gets a parent tree key after the page keys.
    let page_count = rendered.pages.len();
    let mut annot_refs: Vec<Option<AnnotRef>> = Vec::with_capacity(rendered.annots.len());
    let mut next_key = page_count;
    for (annot, &id) in rendered.annots.iter().zip(annot_ids) {
        let tagged = annot.elem.map(|_| {
            next_key += 1;
            AnnotRef {
                obj: id,
                page: annot.page,
                key: next_key - 1,
            }
        });
        let target = match &annot.action {
            Action::Uri(uri) => {
                weavon_ast::join_text!("/A << /S /URI /URI ", uri_string(uri), " >>")
            }
            Action::Dest { page, x, y } => weavon_ast::join_text!("/Dest ", dest(*page, *x, *y)),
        };
        let contents = weavon_ast::join_text!(" /Contents ", text_string(link_text(annot)));
        let parent = tagged.as_ref().map_or(String::new(), |tagged| {
            weavon_ast::join_text!(" /StructParent ", tagged.key)
        });
        file.object(
            id,
            &say!(
                "<< /Type /Annot /Subtype /Link /Rect {} /Border [0 0 0] {} /F 4{}{} >>",
                rect_text(annot.rect),
                target,
                contents,
                parent
            ),
        )?;
        annot_refs.put(tagged);
    }
    Ok(annot_refs)
}

/// The contents of `pages` in their order. Workers share the pages when they
/// have at least [`MIN_SHARED_BYTES`] bytes. A page that no worker finished is `None`.
fn compress_pages(
    pages: &[(&DisplayList, Option<&DisplayList>)],
    maps: &GlyphMaps,
    threads: usize,
    context: &Context,
) -> Vec<Option<Flate>> {
    let size: usize = pages.iter().map(|(page, _)| page.byte_len()).sum();
    let threads = if size < MIN_SHARED_BYTES { 1 } else { threads };
    let deadline = context.deadline();
    let cancel = context.cancel_token().cloned();
    share(pages.len(), threads, |deflater, index| {
        if (cancel.as_ref()).is_some_and(|token| token.is_cancelled())
            || Context::check_deadline_at(deadline).is_err()
        {
            return None;
        }
        compress_page(deflater, *pages.get(index)?, maps).ok()
    })
}

fn compress_page(
    deflater: &mut Deflater,
    (page, overlay): (&DisplayList, Option<&DisplayList>),
    maps: &GlyphMaps,
) -> Result<Flate> {
    let mut content = subset_content(page, maps);
    if let Some(overlay) = overlay.filter(|overlay| !overlay.is_empty()) {
        content.push(b'\n');
        content.extend(subset_content(overlay, maps));
    }
    Flate::new(deflater, &content)
}

#[expect(
    clippy::too_many_arguments,
    reason = "the pages come from different stages"
)]
fn write_page_tree(
    file: &mut PdfFile,
    rendered: &Rendered,
    attachments: &AssemblyDocs,
    ids: &ObjectIds,
    fonts: &WrittenFonts,
    stamps: &PageStamps,
    threads: usize,
    context: &Context,
) -> Result<()> {
    let &ObjectIds {
        pages,
        resources,
        watermark_gs: watermark_gs_id,
        prepend_pages: ref prepend_page_ids,
        body_pages: ref page_ids,
        append_pages: ref append_page_ids,
        annots: ref annot_ids,
        ..
    } = ids;
    let WrittenFonts {
        entries: font_entries,
        maps,
    } = fonts;
    let page_count = rendered.pages.len();
    let mut global_page_idx = 0usize;

    write_imported_documents(
        file,
        &attachments.prepend,
        prepend_page_ids,
        pages,
        font_entries,
        watermark_gs_id,
        maps,
        &stamps.overlays,
        &mut global_page_idx,
        context,
    )?;

    let mut by_page: Vec<Vec<u32>> = vec![Vec::new(); page_count];
    for (annot, &id) in rendered.annots.iter().zip(annot_ids) {
        if let Some(ids) = by_page.get_mut(annot.page) {
            ids.push(id);
        }
    }
    let overlays = stamps.overlays.get(global_page_idx..).unwrap_or_default();
    global_page_idx += page_count;
    let contents: Vec<_> = (rendered.pages.iter().enumerate())
        .map(|(index, page)| (page, overlays.get(index)))
        .collect();
    let size: usize = rendered.pages.iter().map(DisplayList::byte_len).sum();
    file.buf.reserve(size / 4);
    let mut deflater = Deflater::default();
    let compressed = contents.chunks(MAX_WAITING_PAGES).flat_map(|pages| {
        let shared = compress_pages(pages, maps, threads, context);
        pages.iter().zip(shared)
    });
    for (index, (((&content, shared), &(page_id, content_id)), page_annots)) in
        compressed.zip(page_ids).zip(&by_page).enumerate()
    {
        context.check_deadline()?;
        let stream = match shared {
            Some(stream) => stream,
            None => compress_page(&mut deflater, content, maps)?,
        };
        file.compressed_stream(content_id, "", &stream)?;
        let (pw, ph) = rendered
            .page_sizes
            .get(index)
            .copied()
            .unwrap_or((rendered.width, rendered.height));
        let media_box = weavon_ast::join_text!("[0 0 ", Num(pw), " ", Num(ph), "]");
        let mut annots = String::new();
        for &id in page_annots {
            push_ref(&mut annots, id);
        }
        let annots = if annots.is_empty() {
            String::new()
        } else {
            weavon_ast::join_text!(" /Annots [", annots, " ]")
        };
        file.object(
            page_id,
            &say!(
                "<< /Type /Page /Parent {} 0 R /MediaBox {} /Resources {} 0 R /Contents {} 0 R{} /StructParents {} /Tabs /S >>",
                pages,
                media_box,
                resources,
                content_id,
                annots,
                index
            ),
        )?;
    }

    write_imported_documents(
        file,
        &attachments.append,
        append_page_ids,
        pages,
        font_entries,
        watermark_gs_id,
        maps,
        &stamps.overlays,
        &mut global_page_idx,
        context,
    )?;

    let all_pages = prepend_page_ids
        .iter()
        .flatten()
        .chain(page_ids)
        .chain(append_page_ids.iter().flatten());
    let mut kids = String::new();
    let mut count = 0;
    for &(id, _) in all_pages {
        if count > 0 {
            kids.push(' ');
        }
        push_u64(&mut kids, u64::from(id));
        kids.push_str(" 0 R");
        count += 1;
    }
    file.object(
        pages,
        &say!("<< /Type /Pages /Kids [{}] /Count {} >>", kids, count),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_typeset::font::FontId;

    #[test]
    fn the_width_array_starts_a_group_at_each_gap() {
        let widths = [(0, 500), (1, 510), (2, 520), (5, 530)];
        assert_eq!(
            super::fonts::w_array(&widths, 1000),
            "[0 [500 510 520] 5 [530]]"
        );
    }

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
    fn a_file_digest_depends_on_the_file_and_not_on_the_threads() {
        let mut file: Vec<u8> = (0..MIN_SHARED_BYTES + DIGEST_PART_BYTES / 2)
            .map(|n| n as u8)
            .collect();
        let digest = file_digest(&file, b"seed", 1);
        for threads in [0, 2, 3, 8] {
            assert_eq!(file_digest(&file, b"seed", threads), digest, "{threads}");
        }
        assert_ne!(file_digest(&file, b"other", 1), digest);
        file[DIGEST_PART_BYTES] ^= 1;
        assert_ne!(file_digest(&file, b"seed", 1), digest);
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
        let mut maps = GlyphMaps::default();
        maps.insert(
            FontId::Program(1),
            &GidMap::from([(GlyphId(9), 3), (GlyphId(5), 4)]),
        );
        let content = "/Artifact <</Type /Pagination /Subtype /Footer>> BDC EMC /P <</MCID 0>> BDC BT /F1 11 Tf <0005> Tj /Span << /ActualText <FEFF2215> >> BDC /F1 11 Tf <0009> Tj EMC ET EMC";
        assert_eq!(
            String::from_utf8(remap_glyphs(content, &maps)).unwrap(),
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
            assert_eq!(Num(value).to_string(), expected, "{value}");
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
