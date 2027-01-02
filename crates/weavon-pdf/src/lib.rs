//! PDF engine support for Weavon.

#![forbid(unsafe_code)]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[macro_use]
mod messages;
mod assembly;
pub mod compliance;
mod driver;
#[expect(
    unreachable_pub,
    reason = "assembly.rs wraps three functions of the engine"
)]
mod embedded;
mod media;
mod plan;
mod reader;
mod staging;

pub(crate) mod cold_tables {
    use std::ops::Range;
    use std::sync::OnceLock;

    include!(concat!(env!("OUT_DIR"), "/cold_tables.rs"));

    const BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cold_tables.lzma"));

    #[inline(never)]
    pub(crate) fn bytes(range: Range<usize>) -> &'static [u8] {
        static RAW: OnceLock<Vec<u8>> = OnceLock::new();
        let raw = RAW.get_or_init(|| {
            weavon_data::lzma_decompress_prefix(BLOB, usize::MAX).unwrap_or_default()
        });
        raw.get(range).unwrap_or_default()
    }

    #[inline(never)]
    pub(crate) fn text(range: Range<usize>) -> &'static str {
        std::str::from_utf8(bytes(range)).unwrap_or_default()
    }
}

use std::collections::BTreeMap;
use std::io::{self, Write};
use weavon_archive::gather::Put as _;

use weavon_ast::Pandoc;
use weavon_core::{Context, Output, Reader, Result, Text, Writer, WriterOptions};

pub(crate) use weavon_core::error::BoxError;
pub(crate) use weavon_typeset::{PdfResult, pdf_err};

pub use assembly::{
    write_embedded_pdf, write_embedded_pdf_from_writer_options,
    write_embedded_pdf_from_writer_options_with_assembly,
};
pub use compliance::{
    ComplianceCheck, ComplianceReport, ComplianceStandard, PdfAuditSurface, check_pdf_compliance,
    check_pdfa_2a, extract_pdf_audit_surface, human_report, json_report, pdf_page_count,
};
pub use embedded::{
    BatesSpec, DEFAULT_EMBEDDED_MAX_PAGES, EMBEDDED_FONT_FIELDS, EmbeddedPdfOptions,
    FRAGMENT_ENGINES, HtmlCoverage, MAX_ASSEMBLY_BYTES, MAX_EMBEDDED_MAX_PAGES,
    PDF_FALLBACK_DOCUMENT_CODE, PageSize, PdfFallbackMode, PdfPreset, PdfStandard,
    embedded_font_meta_text, embedded_font_pack_paths, embedded_font_path, system_font_covering,
    visit_embedded_html,
};
pub use plan::{PDF_ENGINES, PdfPlan, resolve_pdf_plan, validate_pdf_engine};
pub use reader::{
    PAGE_TRUNCATED_DIAGNOSTIC_CODE, PdfPageFallback, PdfPageInfo, PdfPages,
    SCANNED_PAGE_DIAGNOSTIC_CODE, STREAM_SKIPPED_DIAGNOSTIC_CODE, STRUCTURE_TREE_DIAGNOSTIC_CODE,
    copy_pdf_page, copy_pdf_page_source, extract_pdf_pages, read_pdf, read_pdf_source,
    read_pdf_with_fallback, stream_pdf_pages,
};
pub use staging::PdfHost;

/// The `--pdf-engine` value of the embedded engine in native mode. Pandoc
/// 3.14 does not know it, so compat mode rejects it.
pub const EMBEDDED_ENGINE: &str = "embedded";

use staging::Staging;

/// Arguments and diagnostics for one PDF conversion.
#[derive(Default)]
pub struct PdfOptions<'a> {
    /// Engine arguments in command-line order. Each entry is one argument.
    pub engine_arguments: &'a [Text],
    /// Plain text template variables for engine flags, such as `papersize`.
    pub variables: BTreeMap<Text, Text>,
    /// The destination for child standard error, including on success.
    pub stderr: Option<&'a mut dyn Write>,
}

/// Stages media, renders the intermediate document once, and produces PDF bytes.
///
/// Resolve the plan before selecting the writer and template. Pass the
/// standalone writer options and a callback such as
/// `|doc, options, ctx| writer.write(doc, options, ctx)`. The callback receives
/// a document with the staged image references. The PDF host loads images,
/// stages files, and runs child processes. It also resolves resources in
/// rendered HTML when the conversion context uses a sandboxed host.
/// The driver checks stream sizes when the host returns the captured output.
pub fn make_pdf(
    plan: &PdfPlan,
    doc: &Pandoc,
    writer_options: &WriterOptions,
    context: &mut Context,
    host: &mut dyn PdfHost,
    mut options: PdfOptions<'_>,
    render: impl FnOnce(&Pandoc, &WriterOptions, &mut Context) -> Result<Output>,
) -> Result<Vec<u8>> {
    if host.is_sandboxed() {
        return Err(pdf_err(cold!("The sandbox does not permit PDF engine execution.")).into());
    }

    let mut staging = Staging::new(host, plan.engine, context.start_guard())?;
    let limits = context.limits;
    let prepared = media::prepare(
        doc,
        plan,
        context,
        &mut staging,
        writer_options.dpi,
        &mut options,
    )?;
    let output = render(&prepared, writer_options, context)?;
    let input = driver::intermediate_bytes(plan.engine, output, context, staging.host)?;
    check_size(
        input.len(),
        limits.max_input_size,
        cold!("Intermediate document"),
    )?;
    Ok(driver::run(
        plan,
        doc,
        &input,
        &mut staging,
        &mut options,
        context,
    )?)
}

fn check_size(size: usize, limit: u64, label: &str) -> PdfResult<()> {
    if size as u64 > limit {
        return Err(pdf_err(say!("{} exceeds {} bytes.", label, limit)));
    }
    Ok(())
}

fn file_error(path: &str, error: io::Error) -> BoxError {
    pdf_err(weavon_ast::join_text!(path, ": ", error))
}

/// Returns a reader for the requested format, if available.
pub fn reader(_format: &str) -> Option<Reader> {
    None
}

/// O(1) `u32`-keyed map sharing one `HashMap<u32, usize>` monomorphization across `weavon-pdf`.
pub(crate) struct U32Map<V> {
    idx: std::collections::HashMap<u32, usize>,
    vals: Vec<(u32, V)>,
}

impl<V> Default for U32Map<V> {
    fn default() -> Self {
        Self::new()
    }
}

impl<V> U32Map<V> {
    pub(crate) fn new() -> Self {
        Self {
            idx: std::collections::HashMap::new(),
            vals: Vec::new(),
        }
    }

    pub(crate) fn len(&self) -> usize {
        self.vals.len()
    }

    pub(crate) fn clear(&mut self) {
        self.idx.clear();
        self.vals.clear();
    }

    pub(crate) fn contains_key(&self, key: &u32) -> bool {
        self.idx.contains_key(key)
    }

    pub(crate) fn get(&self, key: &u32) -> Option<&V> {
        self.idx.get(key).map(|&i| &self.vals[i].1)
    }

    #[inline(never)]
    pub(crate) fn insert(&mut self, key: u32, value: V) {
        if let Some(&i) = self.idx.get(&key) {
            self.vals[i].1 = value;
        } else {
            let i = self.vals.len();
            self.vals.put((key, value));
            self.idx.insert(key, i);
        }
    }

    pub(crate) fn keys(&self) -> impl Iterator<Item = u32> + '_ {
        self.vals.iter().map(|(k, _)| *k)
    }
}

/// Returns a writer for the requested format, if available.
pub fn writer(_format: &str) -> Option<Writer> {
    None
}
