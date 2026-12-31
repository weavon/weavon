use std::borrow::Cow;
use weavon_archive::gather::Gather as _;

use weavon_ast::{MetaValue, Pandoc, join_text};
use weavon_core::byte_source::SliceSource;
use weavon_core::shared::stringify_meta;
use weavon_core::templates::Val;
use weavon_core::{Context, Diagnostic, Result, WriterOptions};
use weavon_cos::{
    CosDoc, CosError, CosLimits, Indirect, ParsePolicy, StandardClaims, TagSources, merge_tags,
    remove_claims, unshared_claims,
};

use crate::compliance::{ComplianceReport, ComplianceStandard, check_pdf_compliance_in};
use crate::embedded::{self, EmbeddedPdfOptions, MAX_ASSEMBLY_BYTES, PdfStandard};
use crate::{BoxError, PdfResult, pdf_err};

const UNTAGGED: &str = "W_PDF_ASSEMBLY_UNTAGGED";
const NOT_ARCHIVE: &str = "W_PDF_ASSEMBLY_NON_PDFA";
const NONCOMPLIANT: &str = "W_PDF_UA_NONCOMPLIANT";

/// The form XObject of the engine for an imported page with a stamp.
const PAGE_FORM: &str = "WvnImpPage";

/// Writes a document as PDF with the embedded engine.
///
/// The title block and the PDF metadata come from the `title`, `subtitle`,
/// `author`, `date` and `lang` metadata fields. When
/// [`Context::source_date_epoch`] gives a time, the dates and the file
/// identifier come from that time and the content only, so two runs give
/// the same bytes.
///
/// The PDF claims the standards of [`EmbeddedPdfOptions::standards`]. The
/// pages of [`EmbeddedPdfOptions::prepend_pdfs`] and
/// [`EmbeddedPdfOptions::append_pdfs`] keep their structure tags. A PDF with
/// such pages makes a claim only when each file makes this claim and the PDF
/// passes the check. The warnings `W_PDF_ASSEMBLY_NON_PDFA` and
/// `W_PDF_ASSEMBLY_UNTAGGED` name the first file that prevents a claim.
///
/// The metadata fields `pdf-preset`, `pdf-standard`, `pdf-css`,
/// `pdf-columns` and `header-includes` (geometry, packages and `\newcommand`
/// macros) apply when the options leave them open. Each note goes at the
/// foot of the page of its call. The metadata field `pdf-notes` with the
/// value `endnotes`, or its aliases `notes` and `endnotes`, put the notes in
/// one end section, as compat mode always does.
///
/// A raw LaTeX block with commands that the engine cannot typeset gives the
/// diagnostic `W_PDF_UNSUPPORTED_RAW_LATEX`. With
/// [`PdfFallbackMode::Fragment`](crate::PdfFallbackMode::Fragment), an
/// external LaTeX engine compiles the block, and the PDF shows it as a
/// vector figure.
/// [`PdfFallbackMode::Document`](crate::PdfFallbackMode::Document) gives an
/// error with the code
/// [`PDF_FALLBACK_DOCUMENT_CODE`](crate::PDF_FALLBACK_DOCUMENT_CODE). Only
/// [`EmbeddedPdfOptions::fallback`] and [`Context::trusted_pdf_fallback`]
/// enable an external engine. The metadata field `pdf-fallback` has no
/// effect and gives the warning `W_PDF_FALLBACK_UNTRUSTED`.
///
/// In native mode, the font packs of the user data directory and the paths
/// in `mainfont`, `monofont`, `CJKmainfont` and `pdf-font` add fonts. A path
/// names a `.ttf`, `.otf`, `.ttc` or `.otc` file, and `#N` after it selects
/// a face of a collection. A CSS `font-family` list gives each character the
/// first face of the list that has it, then the fallback fonts. A glyph that
/// no font has gives `W_PDF_GLYPH_MISSING`, a script that needs a complex
/// shaper gives `W_PDF_SCRIPT_NEEDS_SHAPER`, and a formula that does not lay
/// out gives `W_PDF_MATH_FALLBACK`.
///
/// In native mode, the raw HTML elements `<div>`, `<p>`, `<figure>`,
/// `<table>`, `<a href>`, `<img>` and `<br>` become document nodes. Another
/// raw HTML tag that the engine does not style gives
/// `W_PDF_RAW_HTML_IGNORED`.
///
/// Images load from the media bag, from `data:` URIs and through the host,
/// with the resource path and `context.limits.max_resource_size`. A
/// sandboxed host gets no network images. An image that does not load, or
/// that is not a baseline or progressive JPEG or a non-interlaced PNG, gives
/// the diagnostic `W_PDF_IMAGE_FALLBACK`, and the PDF shows its alt text. An
/// SVG image becomes a vector form XObject. An SVG feature that the engine
/// does not draw gives `W_SVG_FEATURE_UNSUPPORTED`. The limits are 8192
/// pixels for each side, 32 MiB of decoded data for each PNG image, 256 MiB
/// of stored image data for each document (or the value of
/// `-V pdf-max-image-mib`), 4096 different images, 4096 image sources that
/// load and 1024 image sources that fail. The `width` and `height`
/// attributes set the image size. An image without them has its natural size
/// at its own resolution, or at 72 dpi.
///
/// # Errors
///
/// Native output fails if a font is missing a glyph. For a preview with
/// warnings, call [`Context::set_allow_missing_pdf_glyphs`] with `true`.
///
/// An error for options that are not valid, for more than
/// [`EmbeddedPdfOptions::max_pages`] pages, for an output larger than
/// `context.limits.max_output_size`, and after the conversion deadline. A
/// prepended or appended file without the claim of a standard gives an error
/// when the options name this standard.
///
/// ```
/// use weavon_ast::{Block, Inline, Pandoc};
/// use weavon_core::Context;
/// use weavon_pdf::{EmbeddedPdfOptions, write_embedded_pdf};
///
/// let doc = Pandoc {
///     meta: Default::default(),
///     blocks: vec![Block::Para(vec![Inline::Str("Hello".into())])],
/// };
/// let pdf = write_embedded_pdf(&doc, &EmbeddedPdfOptions::default(), &mut Context::pure())?;
/// assert!(pdf.starts_with(b"%PDF-1.7"));
/// # Ok::<(), weavon_core::Error>(())
/// ```
pub fn write_embedded_pdf(
    doc: &Pandoc,
    options: &EmbeddedPdfOptions,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let attached = Attached {
        before: &options.prepend_pdfs,
        after: &options.append_pdfs,
    };
    let request = match &options.standards {
        Some(standards) => Request::exact(standards, attached.is_empty()),
        None => Request::named(&meta_text(doc), attached.is_empty()),
    };
    let start = context.diagnostics().len();
    let mut options = Cow::Borrowed(options);
    if request.engine.is_some() {
        options.to_mut().standards.clone_from(&request.engine);
    }
    let pdf = embedded::write_embedded_pdf(doc, &options, context)?;
    if attached.is_empty() {
        request.claim.settle(start, context);
        return Ok(pdf);
    }
    Ok(attached.finish(pdf, &request, start, context)?)
}

/// Writes a document as PDF with the embedded engine and settings from the
/// writer options.
///
/// The settings come from the template variables first and then from the
/// metadata: `pdf-preset`, `papersize`, `margin` (or a `margin=` entry of
/// `geometry`), `fontsize`, `pagestyle` (`empty` removes the page numbers),
/// `title`, `subtitle`, `author`, `date` and `lang`. A value that the engine
/// cannot read, for example `fontsize: big`, keeps the default. A value that
/// is out of range, for example `fontsize: 2pt` or a margin that leaves less
/// than 72 points for the content, returns an error.
///
/// `pdf-standard` names the standards that the PDF claims. With `pdfa-2b`
/// or `pdfa-2u` and no `pdfua-1`, the PDF also claims PDF/UA-1 when it
/// passes the check. With `none`, the PDF makes no claim.
///
/// Only the template variables, and not the metadata, set the limits
/// `pdf-max-pages` (`1..=10000`) and `pdf-max-image-mib` (`1..=4096`). The
/// limit of the stored image data is at most
/// `context.limits.max_output_size`.
///
/// # Errors
///
/// The errors of [`write_embedded_pdf`].
pub fn write_embedded_pdf_from_writer_options(
    doc: &Pandoc,
    writer_options: &WriterOptions,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let request = Request::named(&option_text(doc, writer_options), true);
    let start = context.diagnostics().len();
    let options = request.writer_options(writer_options);
    let pdf = embedded::write_embedded_pdf_from_writer_options(doc, &options, context)?;
    request.claim.settle(start, context);
    Ok(pdf)
}

/// Writes a document as PDF as [`write_embedded_pdf_from_writer_options`]
/// does, with the pages of external PDF files before and after its pages.
///
/// The caller gives the bytes of the files, and the metadata of the document
/// cannot name a file. [`write_embedded_pdf`] tells how the structure tags
/// and the claims of the files go into the PDF.
///
/// # Errors
///
/// The errors of [`write_embedded_pdf`].
pub fn write_embedded_pdf_from_writer_options_with_assembly(
    doc: &Pandoc,
    writer_options: &WriterOptions,
    prepend_pdfs: Vec<Vec<u8>>,
    append_pdfs: Vec<Vec<u8>>,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let attached = Attached {
        before: &prepend_pdfs,
        after: &append_pdfs,
    };
    if attached.is_empty() {
        return write_embedded_pdf_from_writer_options(doc, writer_options, context);
    }
    let request = Request::named(&option_text(doc, writer_options), false);
    let start = context.diagnostics().len();
    let pdf = embedded::write_embedded_pdf_from_writer_options_with_assembly(
        doc,
        &request.writer_options(writer_options),
        prepend_pdfs.clone(),
        append_pdfs.clone(),
        context,
    )?;
    Ok(attached.finish(pdf, &request, start, context)?)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UaClaim {
    /// The caller named PDF/UA-1, so a PDF without the claim gives an error or
    /// a warning.
    Asked,
    /// The PDF makes the claim when it passes the check.
    Offered,
    Refused,
}

impl UaClaim {
    /// Removes the message of the engine about a claim that the caller did
    /// not name.
    fn settle(self, start: usize, context: &mut Context) {
        if self == UaClaim::Offered {
            drop_diagnostics(NONCOMPLIANT, start, context);
        }
    }
}

struct Request {
    claim: UaClaim,
    asks_archive: bool,
    /// The standards for the engine, when they are not those of the caller.
    engine: Option<Vec<PdfStandard>>,
}

impl Request {
    fn new(claim: UaClaim, asks_archive: bool, engine: Option<Vec<PdfStandard>>) -> Self {
        Request {
            claim,
            asks_archive,
            engine,
        }
    }

    /// The engine refuses PDF/UA-1 for a PDF that is not `whole`, which is a
    /// PDF with imported pages.
    fn exact(standards: &[PdfStandard], whole: bool) -> Self {
        let is_archive = |standard: &&PdfStandard| **standard != PdfStandard::Ua1;
        let archive: Vec<PdfStandard> = standards.iter().filter(is_archive).copied().gather();
        let asks_archive = !archive.is_empty();
        if archive.len() == standards.len() {
            return Request::new(UaClaim::Refused, asks_archive, None);
        }
        Request::new(UaClaim::Asked, asks_archive, (!whole).then_some(archive))
    }

    /// Reads the values of `pdf-standard`. With a name that the engine does
    /// not know, the engine gets the values as they are.
    fn named(text: &str, whole: bool) -> Self {
        if text.is_empty() {
            return Request::new(UaClaim::Offered, false, None);
        }
        let standards: Option<Vec<PdfStandard>> = text
            .split([',', ' '])
            .filter(|name| !name.is_empty() && !name.eq_ignore_ascii_case("none"))
            .map(PdfStandard::parse)
            .collect();
        match standards {
            Some(mut standards)
                if !standards.is_empty() && !standards.contains(&PdfStandard::Ua1) =>
            {
                standards.push(PdfStandard::Ua1);
                Request::new(UaClaim::Offered, true, whole.then_some(standards))
            }
            standards => Request::exact(&standards.unwrap_or_default(), whole),
        }
    }

    fn writer_options<'a>(&self, options: &'a WriterOptions) -> Cow<'a, WriterOptions> {
        let mut options = Cow::Borrowed(options);
        if let Some(standards) = &self.engine {
            let name = |standard: &PdfStandard| match standard {
                PdfStandard::A2b => "pdfa-2b",
                PdfStandard::A2u => "pdfa-2u",
                PdfStandard::Ua1 => "pdfua-1",
            };
            let names: Vec<&str> = standards.iter().map(name).collect();
            let text = if names.is_empty() {
                "none".to_owned()
            } else {
                names.join(",")
            };
            let variables = &mut options.to_mut().variables;
            variables.insert("pdf-standard", Val::text(text));
        }
        options
    }
}

fn option_text(doc: &Pandoc, options: &WriterOptions) -> String {
    let mut text = String::new();
    let values = match options.variables.get("pdf-standard") {
        Some(Val::List(items)) => items.as_slice(),
        value => value.map(std::slice::from_ref).unwrap_or_default(),
    };
    for value in values {
        if let Val::Simple(value) = value {
            add_name(&mut text, &value.render(None));
        }
    }
    if text.is_empty() {
        return meta_text(doc);
    }
    text
}

fn meta_text(doc: &Pandoc) -> String {
    let values = match doc.meta.0.get("pdf-standard") {
        None | Some(MetaValue::MetaBool(_)) => &[][..],
        Some(MetaValue::MetaList(items)) => items.as_slice(),
        Some(value) => std::slice::from_ref(value),
    };
    let mut text = String::new();
    for value in values {
        add_name(&mut text, &stringify_meta(value));
    }
    text
}

fn add_name(text: &mut String, name: &str) {
    if !name.trim().is_empty() {
        text.push_str(name);
        text.push(',');
    }
}

/// Removes each diagnostic with `code` from the diagnostics after `start`.
fn drop_diagnostics(code: &str, start: usize, context: &mut Context) {
    let added = context.diagnostics().get(start..).unwrap_or_default();
    if !added.iter().any(|diagnostic| diagnostic.code == code) {
        return;
    }
    let kept: Vec<_> = (start..)
        .zip(added)
        .filter(|(_, diagnostic)| diagnostic.code != code)
        .map(|(at, diagnostic)| (diagnostic.clone(), context.diagnostic_node(at).cloned()))
        .gather();
    context.truncate_diagnostics(start);
    for (diagnostic, node) in kept {
        match node {
            Some(node) => context.emit_node_diagnostic(diagnostic, node),
            None => context.emit_diagnostic(diagnostic),
        }
    }
}

struct Attached<'a> {
    before: &'a [Vec<u8>],
    after: &'a [Vec<u8>],
}

/// Why the PDF makes no PDF/UA-1 claim.
enum Gap {
    /// The files do not permit the claim, for this reason.
    Files(String),
    /// The PDF does not pass these checks.
    Checks(String),
}

fn refuse(
    standard: &str,
    code: &str,
    is_asked: bool,
    reason: &str,
    context: &mut Context,
) -> PdfResult<()> {
    if is_asked {
        return Err(pdf_err(say!(
            "{} (--pdf-standard) is not possible with these --pdf-prepend and --pdf-append files, because {}.",
            standard,
            reason
        )));
    }
    context.emit_diagnostic(
        Diagnostic::warning(
            code,
            say!("The PDF does not claim {}, because {}.", standard, reason),
        )
        .with_help(cold!("Run --pdf-check on each file of --pdf-prepend and --pdf-append, and make the files that fail again with the standard. For PDF/A, each file also needs an output intent for the same color space.")),
    );
    Ok(())
}

impl Attached<'_> {
    fn is_empty(&self) -> bool {
        self.before.is_empty() && self.after.is_empty()
    }

    #[inline(never)]
    fn finish(
        &self,
        pdf: Vec<u8>,
        request: &Request,
        start: usize,
        context: &mut Context,
    ) -> PdfResult<Vec<u8>> {
        drop_diagnostics(UNTAGGED, start, context);
        let limits = CosLimits {
            policy: ParsePolicy::Repair,
            max_entries: 1 << 23,
            max_decoded_len: MAX_ASSEMBLY_BYTES as u64,
            max_total_decoded_len: MAX_ASSEMBLY_BYTES as u64,
            max_repair_len: 0,
            max_output_len: context.limits.max_output_size,
            cancel: context.cancel_token().cloned(),
            deadline: context.deadline(),
            ..CosLimits::default()
        };
        let asks_archive = request.asks_archive;
        let pdf = self.settle_archive(pdf, asks_archive, &limits, context)?;
        let (pdf, gap) = match self.merge(&pdf, request.claim, &limits, context) {
            Ok(merged) => merged,
            Err(error) => {
                context.check_deadline()?;
                let reason = say!(
                    "the structure tags of the files cannot be joined ({})",
                    error
                );
                (pdf, Some(Gap::Files(reason)))
            }
        };
        match (request.claim, gap) {
            (UaClaim::Refused, _) | (_, None) => {}
            (claim, Some(Gap::Files(reason))) => {
                let is_asked = claim == UaClaim::Asked;
                refuse("PDF/UA-1", UNTAGGED, is_asked, &reason, context)?;
            }
            (UaClaim::Offered, Some(Gap::Checks(_))) => {}
            (UaClaim::Asked, Some(Gap::Checks(reasons))) => context.emit_diagnostic(
                Diagnostic::warning(
                    NONCOMPLIANT,
                    say!("The document does not satisfy PDF/UA-1 checks ({}); omitting the PDF/UA-1 claim from XMP metadata.", reasons),
                )
                .with_help(embedded::UA_HELP.text()),
            ),
        }
        Ok(pdf)
    }

    fn first_without(
        &self,
        test: &dyn Fn(&CosDoc<'_>) -> std::result::Result<bool, CosError>,
        limits: &CosLimits,
    ) -> Option<String> {
        for (kind, files) in [("prepended", self.before), ("appended", self.after)] {
            for (index, file) in files.iter().enumerate() {
                let file = SliceSource(&file[..]);
                let passed = CosDoc::open(&file, limits.clone()).and_then(|file| test(&file));
                if !passed.unwrap_or(false) {
                    return Some(join_text!(kind, " PDF #", index + 1));
                }
            }
        }
        None
    }

    #[inline(never)]
    fn settle_archive(
        &self,
        pdf: Vec<u8>,
        is_asked: bool,
        limits: &CosLimits,
        context: &mut Context,
    ) -> PdfResult<Vec<u8>> {
        let source = SliceSource(&pdf[..]);
        let main = CosDoc::open(&source, limits.clone()).map_err(cos_err)?;
        let claims = StandardClaims::of(&main).map_err(cos_err)?;
        let Some(level) = &claims.pdfa else {
            return Ok(pdf);
        };
        let standard = join_text!(
            "PDF/A-",
            level.part,
            "",
            level.conformance.to_ascii_lowercase()
        );
        let shares = |file: &CosDoc<'_>| Ok(unshared_claims(&main, file)?.pdfa.is_none());
        let Some(name) = self.first_without(&shares, limits) else {
            return Ok(pdf);
        };
        context.check_deadline()?;
        let reason = say!("{} does not claim {}", name, standard);
        refuse(&standard, NOT_ARCHIVE, is_asked, &reason, context)?;
        let mut settled = Vec::with_capacity(pdf.len());
        remove_claims(&main, &claims, &mut settled).map_err(cos_err)?;
        Ok(settled)
    }

    #[inline(never)]
    fn merge(
        &self,
        pdf: &[u8],
        claim: UaClaim,
        limits: &CosLimits,
        context: &Context,
    ) -> std::result::Result<(Vec<u8>, Option<Gap>), CosError> {
        let main = SliceSource(pdf);
        let (before, after) = (sources(self.before), sources(self.after));
        let main = CosDoc::open(&main, limits.clone())?;
        let (before, after) = (open(&before, limits)?, open(&after, limits)?);
        let write = |metadata: Option<&[u8]>| {
            let sources = TagSources {
                before: &before,
                after: &after,
                form_name: PAGE_FORM,
                metadata,
            };
            let mut out = Vec::with_capacity(pdf.len());
            merge_tags(&main, &sources, limits, &mut out).map(|()| out)
        };
        let claims_ua = |file: &CosDoc<'_>| Ok(StandardClaims::of(file)?.is_pdfua1());
        let gap = if claim == UaClaim::Refused {
            None
        } else if let Some(file) = self.first_without(&claims_ua, limits) {
            Some(Gap::Files(say!("{} does not claim PDF/UA-1", file)))
        } else {
            let packet = ua_packet(&main)?;
            let tagged = write(packet.as_deref().map(str::as_bytes))?;
            let mut checker = Context::pure();
            checker.set_deadline(context.deadline());
            checker.set_cancel_token(context.cancel_token().cloned());
            let report = check_pdf_compliance_in(&tagged, ComplianceStandard::PdfUa1, &checker)
                .map_err(|_| CosError::Timeout)?;
            if report.passed {
                return Ok((tagged, None));
            }
            Some(Gap::Checks(reasons(&report)))
        };
        Ok((write(None)?, gap))
    }
}

fn cos_err(error: CosError) -> BoxError {
    pdf_err(error.to_string())
}

fn sources(files: &[Vec<u8>]) -> Vec<SliceSource<&[u8]>> {
    files.iter().map(|file| SliceSource(&file[..])).collect()
}

fn open<'s>(
    files: &'s [SliceSource<&'s [u8]>],
    limits: &CosLimits,
) -> std::result::Result<Vec<CosDoc<'s>>, CosError> {
    files
        .iter()
        .map(|file| CosDoc::open(file, limits.clone()))
        .collect()
}

/// Returns the XMP packet of the engine with the PDF/UA-1 claim. PDF/A-2
/// needs an extension schema for the property (ISO 19005-2, 6.6.2.3).
#[inline(never)]
fn ua_packet(pdf: &CosDoc<'_>) -> std::result::Result<Option<String>, CosError> {
    let catalog = match pdf.root() {
        Some(root) => pdf.get_object(root)?,
        None => return Ok(None),
    };
    let metadata = catalog
        .as_object()
        .and_then(|catalog| catalog.as_dict()?.get(b"Metadata"));
    let Some(Indirect::Stream(stream)) = metadata.map(|value| pdf.resolve(value)).transpose()?
    else {
        return Ok(None);
    };
    let mut packet = String::from_utf8(pdf.decode_stream(&stream)?).unwrap_or_default();
    let (Some(properties), Some(end)) = (
        packet.find("</rdf:Description>"),
        packet.rfind("</rdf:RDF>"),
    ) else {
        return Ok(None);
    };
    if packet.contains("<pdfaid:part>") {
        let schema = crate::cold_tables::text(crate::cold_tables::PDFUA_EXTENSION);
        packet.insert_str(end, schema);
    }
    packet.insert_str(properties, "<pdfuaid:part>1</pdfuaid:part>\n");
    Ok(Some(packet))
}

fn reasons(report: &ComplianceReport) -> String {
    let mut reasons = String::new();
    for check in report.checks.iter().filter(|check| !check.passed) {
        if !reasons.is_empty() {
            reasons.push_str("; ");
        }
        reasons.push_str(&check.id);
        reasons.push_str(": ");
        reasons.push_str(&check.message);
    }
    reasons
}
