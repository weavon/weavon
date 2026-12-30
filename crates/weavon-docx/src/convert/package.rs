use super::*;
use std::collections::BTreeMap;
use weavon_core::shared::IntoText;

/// Reads a DOCX binary archive into a [`Pandoc`] document.
pub(crate) fn read_docx(
    bytes: &[u8],
    options: &ReaderOptions,
    context: &mut Context,
) -> weavon_core::Result<Pandoc> {
    if bytes.len() as u64 > context.limits.max_input_size {
        return Err(Error::Parse(
            weavon_ast::join_text!(
                "DOCX input size ",
                bytes.len(),
                " exceeds limit of ",
                context.limits.max_input_size,
                " bytes"
            )
            .into_text(),
        ));
    }

    let mode = context.compat_mode();
    let mut limits = ArchiveLimits::from_limits(&context.limits);
    if context.preserve_office_shadow() {
        limits.max_total = limits
            .max_total
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| Error::Parse("the DOCX shadow exceeds the archive size limit".into()))?;
    }
    let mut zip = Archive::open_in_mode(bytes, limits, mode).map_err(|err| {
        err.native_refusal("DOCX", mode)
            .unwrap_or_else(|| map_open_error(err))
    })?;
    if mode.is_native() {
        check_names(zip.entry_names())?;
    }
    let source = snapshot_package(&mut zip, context)?;
    let archive = match &source {
        Some(source) => PartSource::Snapshot(source),
        None => PartSource::Zip(Box::new(zip)),
    };
    read_parts(
        archive,
        source.as_ref().map(|package| (package, bytes)),
        options,
        context,
    )
}

/// Reads a DOCX binary archive and collects per-block review annotations aligned
/// with the returned document blocks.
pub(crate) fn read_for_review(
    bytes: &[u8],
    options: &ReaderOptions,
    context: &mut Context,
) -> weavon_core::Result<crate::ReviewDocx> {
    if bytes.len() as u64 > context.limits.max_input_size {
        return Err(Error::Parse(
            weavon_ast::join_text!(
                "DOCX input size ",
                bytes.len(),
                " exceeds limit of ",
                context.limits.max_input_size,
                " bytes"
            )
            .into_text(),
        ));
    }
    let mode = context.compat_mode();
    let limits = ArchiveLimits::from_limits(&context.limits);
    let zip = Archive::open_in_mode(bytes, limits, mode).map_err(|err| {
        err.native_refusal("DOCX", mode)
            .unwrap_or_else(|| map_open_error(err))
    })?;
    if mode.is_native() {
        check_names(zip.entry_names())?;
    }
    let mut collector = ReviewMetaCollector::default();
    let (doc, blocks) = read_parts_inner(
        PartSource::Zip(Box::new(zip)),
        None,
        options,
        context,
        Some(&mut collector),
    )?;
    Ok(crate::ReviewDocx {
        doc,
        blocks,
        has_revisions: collector.has_revisions,
    })
}

pub(crate) fn read_source(
    input: &dyn weavon_core::byte_source::ByteSource,
    options: &ReaderOptions,
    context: &mut Context,
) -> weavon_core::Result<Pandoc> {
    use weavon_archive::zip::{KernelSource, SourceArchive};
    let source = KernelSource::new(input);
    let mut stop = SourceArchive::stop(context);
    if !context.preserve_office_shadow()
        && let Some(archive) = SourceArchive::open(&source, context, &mut stop)?
    {
        if context.compat_mode().is_native() {
            check_names(archive.entry_names())?;
        }
        let doc = read_parts(
            PartSource::Indexed(Box::new(archive)),
            None,
            options,
            context,
        );
        context.check_deadline()?;
        return doc;
    }
    if context.preserve_office_shadow() && input.len() > context.limits.max_archive_size {
        return Err(Error::Parse(
            "the DOCX shadow exceeds the archive size limit".into(),
        ));
    }
    let bytes = weavon_core::byte_source::collect_source(input, context)?;
    read_docx(&bytes, options, context)
}

fn check_names(names: Vec<&str>) -> weavon_core::Result<()> {
    if let Some(name) = names
        .into_iter()
        .find(|name| !weavon_core::is_relative_entry_name(name.as_bytes()))
    {
        return Err(Error::Parse(text_from(&format!(
            "The DOCX file has the unsafe ZIP entry name '{name}'. An entry name must be a relative path with no .. segment and no backslash, so Weavon refuses the file."
        ))));
    }
    Ok(())
}

fn snapshot_package(
    zip: &mut Archive<'_>,
    context: &mut Context,
) -> Result<Option<Arc<SourcePackage>>> {
    if !context.preserve_office_shadow() {
        return Ok(None);
    }
    context.set_office_shadow(None);
    let mut entries = BTreeMap::new();
    let names: Vec<_> = zip.entry_names().into_iter().map(str::to_owned).collect();
    for name in names {
        context.check_deadline()?;
        if let Some(bytes) = zip.read(&name).map_err(map_read_error)? {
            entries.insert(name, bytes);
        }
    }
    Ok(Some(Arc::new(SourcePackage { entries })))
}

pub(super) fn main_part_path(
    archive: &mut PartSource<'_>,
    xml_budget: &XmlBudget,
) -> Result<String> {
    let root_rels_bytes = archive
        .read("_rels/.rels")
        .map_err(map_read_error)?
        .ok_or_else(|| Error::Some(doc_error().into_text()))?;
    let root_rels_doc = parse_xml_strict(root_rels_bytes, xml_budget)?;
    let root_rels = parse_relationships(&root_rels_doc);
    let main_target = root_rels
        .iter()
        .find(|r| !r.external && r.kind.ends_with("/officeDocument"))
        .map(|r| r.target.as_str())
        .ok_or_else(|| Error::Some(doc_error().into_text()))?;
    resolve_target("", main_target).ok_or_else(|| Error::Some(doc_error().into_text()).into())
}

pub(super) fn record_shadow(
    mut shadow: OfficeShadow,
    raw: &[Option<Arc<str>>],
    origins: Vec<Option<Range<usize>>>,
    doc: &Pandoc,
    meta_blocks: usize,
    bytes: &[u8],
) -> OfficeShadow {
    for (block, origin) in doc.blocks.iter().zip(origins.into_iter().skip(meta_blocks)) {
        let Some(original) = origin.and_then(|range| raw.get(range)) else {
            continue;
        };
        if let [Some(xml)] = original {
            shadow.record_block(block, Arc::clone(xml));
        } else if original.iter().all(Option::is_some) {
            let xml: String = original.iter().filter_map(Option::as_deref).collect();
            shadow.record_block(block, xml);
        }
    }
    shadow.record_hash(crate::shadow::document_hash(doc));
    for &(key, separator) in crate::writer::CORE_PROPERTY_SEPARATORS {
        if let Some(value) = doc.meta.0.get(key) {
            let text = crate::writer::metadata::core_value(value, separator);
            shadow.record_hash(crate::shadow::meta_property_hash(key, &text));
        }
    }
    shadow.keep_archive(bytes);
    shadow
}

pub(super) enum PartSource<'a> {
    Zip(Box<Archive<'a>>),
    Indexed(Box<weavon_archive::zip::SourceArchive<'a>>),
    Snapshot(&'a SourcePackage),
}

impl PartSource<'_> {
    pub(super) fn read(
        &mut self,
        path: &str,
    ) -> std::result::Result<Option<Vec<u8>>, ArchiveError> {
        match self {
            Self::Zip(zip) => zip.read(path),
            Self::Indexed(zip) => zip.read(path),
            Self::Snapshot(source) => Ok(source.entries.get(path).cloned()),
        }
    }
}

/// Returns `true` when `bytes` begins with UTF-8/UTF-16 XML markup.
fn looks_like_xml(bytes: &[u8]) -> bool {
    let trimmed = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if trimmed.starts_with(&[0xFF, 0xFE]) || trimmed.starts_with(&[0xFE, 0xFF]) {
        return true;
    }
    trimmed
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|&b| b == b'<')
}

// Scan local tag names so an alternate XML prefix or non-`.xml` part path
// cannot hide a revision. If an XML part uses UTF-16, do not replay it in
// accept or reject mode.
pub(super) fn has_revisions(source: &SourcePackage, main_part: &str) -> bool {
    source.entries.iter().any(|(path, bytes)| {
        let is_xml_part = path == main_part
            || path.ends_with(".xml")
            || (!path.starts_with("word/media/")
                && !path.starts_with("word/embeddings/")
                && looks_like_xml(bytes));
        is_xml_part
            && (bytes.contains(&0)
                || bytes.split(|&byte| byte == b'<').skip(1).any(|tag| {
                    let name = tag
                        .split(|byte| byte.is_ascii_whitespace() || matches!(byte, b'/' | b'>'))
                        .next()
                        .unwrap_or_default();
                    matches!(
                        name.rsplit(|&byte| byte == b':').next().unwrap_or_default(),
                        b"ins"
                            | b"del"
                            | b"moveFrom"
                            | b"moveTo"
                            | b"rPrChange"
                            | b"pPrChange"
                            | b"sectPrChange"
                            | b"tblPrChange"
                            | b"tblGridChange"
                            | b"tblPrExChange"
                            | b"trPrChange"
                            | b"tcPrChange"
                            | b"cellIns"
                            | b"cellDel"
                            | b"cellMerge"
                            | b"numberingChange"
                    )
                }))
    })
}

#[cold]
#[inline(never)]
pub(super) fn map_open_error(err: ArchiveOpenError) -> Error {
    match err {
        ArchiveOpenError::Archive(
            ArchiveError::InputTooLarge { .. }
            | ArchiveError::TooManyEntries { .. }
            | ArchiveError::DuplicateNames
            | ArchiveError::EntryTooLarge { .. }
            | ArchiveError::TotalTooLarge { .. }
            | ArchiveError::CompressionRatioExceeded { .. },
        ) => Error::Parse(err.to_string().into_text()),
        _ => Error::Some(
            weavon_ast::join_text!(crate::cold::get(crate::cold::ERR_UNPACK_PREFIX), err)
                .into_text(),
        ),
    }
}

#[cold]
#[inline(never)]
pub(super) fn map_read_error(err: ArchiveError) -> Error {
    match err {
        ArchiveError::EntryTooLarge { .. }
        | ArchiveError::TotalTooLarge { .. }
        | ArchiveError::CompressionRatioExceeded { .. } => {
            Error::Parse(err.to_string().into_text())
        }
        _ => Error::Some(doc_error().into_text()),
    }
}

#[cold]
#[inline(never)]
pub(super) fn map_xml_error(err: XmlParseError) -> Error {
    if let Some(refusal) = err.native_refusal("DOCX") {
        return refusal;
    }
    match XmlError::from(err) {
        XmlError::NotUtf8 { byte, .. } => {
            let mut msg = String::from("Cannot decode byte '\\x");
            weavon_data::push_hex(&mut msg, u64::from(byte), 2, false);
            msg.push_str("': Data.Text.Internal.Encoding: Invalid UTF-8 stream");
            Error::Fatal(msg.into_text())
        }
        XmlError::Depth(limit) => Error::Parse(
            weavon_data::wrap_u64(
                crate::cold::get(crate::cold::ERR_XML_DEPTH),
                limit as u64,
                " levels",
            )
            .into_text(),
        ),
        XmlError::EntityBudget => {
            Error::Parse(crate::cold::get(crate::cold::ERR_XML_ENTITY).into_text())
        }
        XmlError::DomBudget => Error::Parse(crate::cold::get(crate::cold::ERR_XML_DOM).into_text()),
        _ => Error::Some(doc_error().into_text()),
    }
}

fn parse_xml_strict(bytes: Vec<u8>, limits: &XmlBudget) -> Result<CompactDoc> {
    CompactDoc::parse_bytes(bytes, limits).map_err(|err| map_xml_error(err).into())
}

#[cold]
#[inline(never)]
fn check_optional_err(err: XmlParseError) -> Result<()> {
    match err {
        XmlParseError::Xml(XmlError::Depth(_) | XmlError::EntityBudget | XmlError::DomBudget)
        | XmlParseError::ExternalEntity { .. } => Err(map_xml_error(err).into()),
        _ => Ok(()),
    }
}

/// Returns the result of parsing an optional part. A syntax error drops the
/// part, as Pandoc does. A resource limit and, in native mode, an external
/// entity stop the conversion, so that the output does not lose the part
/// without a message.
pub(super) fn optional_part<T>(parsed: std::result::Result<T, XmlParseError>) -> Result<Option<T>> {
    match parsed {
        Ok(part) => Ok(Some(part)),
        Err(err) => {
            check_optional_err(err)?;
            Ok(None)
        }
    }
}

pub(super) struct DocParts {
    pub(super) styles: StyleSheet,
    pub(super) numbering: Numbering,
    pub(super) footnotes: NotesPart,
    pub(super) endnotes: NotesPart,
    pub(super) comments: CommentsPart,
}

impl DocParts {
    pub(super) fn load(
        archive: &mut PartSource<'_>,
        rels_part: &str,
        doc_rels: &parts::RelsIndex,
        native: bool,
        xml_budget: &XmlBudget,
    ) -> Result<Self> {
        let child = |kind| main_child_part(rels_part, doc_rels, kind, native);
        let styles = load_optional_part(archive, child("/styles"), xml_budget)?
            .map(|doc| StyleSheet::parse(&doc))
            .unwrap_or_default();
        let numbering = match load_optional_part_bytes(archive, child("/numbering")) {
            Some(bytes) => optional_part(Numbering::parse_bytes(bytes, xml_budget))?,
            None => None,
        }
        .unwrap_or_default();
        let footnotes = load_notes_part(archive, child("/footnotes"), "footnote", xml_budget)?;
        let endnotes = load_notes_part(archive, child("/endnotes"), "endnote", xml_budget)?;
        let comments = load_comments_part(archive, child("/comments"), xml_budget)?;
        Ok(Self {
            styles,
            numbering,
            footnotes,
            endnotes,
            comments,
        })
    }

    pub(super) fn notes_or_comments_have_tables(&self) -> bool {
        self.footnotes.has_tables() || self.endnotes.has_tables() || self.comments.has_tables()
    }
}

pub(super) struct ItemReviewMeta {
    pub(super) para_id: Option<u32>,
    pub(super) revs: Vec<u32>,
    pub(super) comment_ids: Vec<String>,
}

#[derive(Default)]
pub(super) struct ReviewMetaCollector {
    pub(super) items: Vec<ItemReviewMeta>,
    pub(super) pending_comments: Vec<String>,
    pub(super) has_revisions: bool,
}

pub(super) fn collect_review_blocks(
    collector: &ReviewMetaCollector,
    origins: &[Option<std::ops::Range<usize>>],
    meta_blocks: usize,
    block_count: usize,
) -> Vec<crate::BlockReviewMeta> {
    let top = origins.get(meta_blocks..).unwrap_or_default();
    let mut review_blocks = Vec::with_capacity(block_count);
    for block_idx in 0..block_count {
        let mut meta = crate::BlockReviewMeta::default();
        if let Some(range) = top.get(block_idx).and_then(Option::as_ref) {
            for item in collector.items.get(range.clone()).unwrap_or_default() {
                if meta.para_id.is_none() {
                    meta.para_id = item.para_id;
                }
                for &rev in &item.revs {
                    if !meta.revision_ids.contains(&rev) {
                        meta.revision_ids.push(rev);
                    }
                }
                for id in &item.comment_ids {
                    if !meta.comment_ids.iter().any(|seen| seen == id) {
                        meta.comment_ids.push(id.clone());
                    }
                }
            }
        }
        review_blocks.push(meta);
    }
    review_blocks
}
