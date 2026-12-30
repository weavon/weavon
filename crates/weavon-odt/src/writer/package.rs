use std::collections::HashSet;
use std::path::Path;

use crate::CrateResult as Result;
use weavon_archive::gather::{Gather as _, Put as _};
use weavon_archive::media::{decode_percent_bytes, is_safe_media_path, mime_from_extension};
use weavon_archive::xml::{XmlBudget, XmlDoc, XmlLimits, XmlOptions};
use weavon_archive::zip::{Archive, ArchiveError, ArchiveLimits, ArchiveWriter};
use weavon_ast::{Pandoc, SortCold as _};
use weavon_core::shared::archive_timestamp;
use weavon_core::{CompatMode, Context, Error, WriterOptions};

use super::document_parts::{XML, document_language, flat_document, meta_xml, styles_xml};
use super::resources::valid_uri_component;
use super::{Format, escaped, render};
use crate::ns::{self, OFFICE, is_el};

pub(super) const MIME: &str = "application/vnd.oasis.opendocument.text";
const FORMULA_MIME: &str = "application/vnd.oasis.opendocument.formula";

pub(super) const MANIFEST_FILE: &str = "META-INF/manifest.xml";

#[derive(Default)]
pub(super) struct Resources {
    parts: Vec<(String, Part)>,
    /// The parts that the conversion adds, in order. Pandoc puts each new
    /// part in front of the others, so the archive holds them in reverse.
    added: Vec<String>,
    /// The entries of the reference document in its order. Pandoc keeps
    /// this order for the entries that it does not add.
    layout: Vec<String>,
    pub(super) next_index: usize,
    added_bytes: u64,
    /// The text width in inches of the page layout of the reference
    /// `styles.xml`. `None`: the conversion has no reference styles, and the
    /// default reference gives 6.5 inches.
    pub(super) text_width: Option<f64>,
}

/// The entries of the reference document when the conversion has none.
/// Pandoc's own reference gives this order.
const DEFAULT_LAYOUT: [&str; 3] = ["manifest.rdf", "styles.xml", "meta.xml"];

struct Part {
    media_type: String,
    bytes: Vec<u8>,
}

impl Resources {
    pub(super) fn contains(&self, path: &str) -> bool {
        self.parts.iter().any(|(k, _)| k == path)
    }

    /// Adds a part that the conversion makes, such as a picture or a formula.
    pub(super) fn add(&mut self, path: String, media_type: impl Into<String>, bytes: Vec<u8>) {
        self.add_inner(path, media_type.into(), bytes);
    }

    #[inline(never)]
    fn add_inner(&mut self, path: String, media_type: String, bytes: Vec<u8>) {
        self.added.push(path.clone());
        self.insert_inner(path, media_type, bytes);
    }

    fn insert(&mut self, path: String, media_type: impl Into<String>, bytes: Vec<u8>) {
        self.insert_inner(path, media_type.into(), bytes);
    }

    #[inline(never)]
    fn insert_inner(&mut self, path: String, media_type: String, bytes: Vec<u8>) {
        let part = Part { media_type, bytes };
        if let Some((_, existing)) = self.parts.iter_mut().find(|(k, _)| k == &path) {
            *existing = part;
        } else {
            self.parts.put((path, part));
        }
    }

    fn ordered_entry_names(&self) -> impl Iterator<Item = &str> {
        std::iter::once("content.xml")
            .chain(self.added.iter().rev().map(String::as_str))
            .chain(self.layout.iter().map(String::as_str))
    }

    pub(super) fn charge(&mut self, context: &Context, bytes: usize, entries: usize) -> Result<()> {
        self.added_bytes = self.added_bytes.saturating_add(bytes as u64);
        if self.added_bytes > context.limits.max_archive_size
            || self.parts.len().saturating_add(entries) > context.limits.max_archive_entries
        {
            return Err(crate::BoxError::from(Error::App(
                weavon_core::shared::text_from("The OpenDocument package limit was exceeded."),
            )));
        }
        Ok(())
    }
}

pub(super) fn write_odt(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<Vec<u8>> {
    let (reference, resources) = reference(options, context, true)?;
    let (content, mut resources) = render(doc, options, context, Format::Odt, resources)?;
    let stamp = archive_timestamp(context);
    let meta = meta_xml(&doc.meta, stamp);
    let lang = document_language(&doc.meta, context);
    let styles = styles_xml(reference, options, lang.as_ref(), context)?;
    resources.charge(
        context,
        content
            .len()
            .saturating_add(styles.len())
            .saturating_add(meta.len()),
        5,
    )?;
    resources.insert(
        "content.xml".into(),
        "application/xml",
        content.into_bytes(),
    );
    resources.insert("styles.xml".into(), "application/xml", styles.into_bytes());
    resources.insert("meta.xml".into(), "application/xml", meta.into_bytes());
    let manifest = manifest(&resources);
    resources.charge(context, manifest.len().saturating_add(MIME.len()), 2)?;
    write_package(resources, &manifest, stamp, context)
}

pub(super) fn write_package(
    mut resources: Resources,
    manifest: &str,
    stamp: i64,
    context: &Context,
) -> Result<Vec<u8>> {
    let mut archive = ArchiveWriter::new();
    archive
        .write_stored_with_time("mimetype", MIME.as_bytes(), Some(stamp))
        .map_err(zip_error)?;
    let mut parts = std::mem::take(&mut resources.parts);
    let mut take_part = |name: &str| -> Option<Part> {
        let idx = parts.iter().position(|(k, _)| k == name)?;
        Some(parts.swap_remove(idx).1)
    };
    let mut write = |name: &str, bytes: &[u8]| {
        archive
            .write_deflated_checked(name, bytes, Some(stamp), || context.check_deadline())?
            .map_err(zip_error)
    };
    let meta = take_part("meta.xml")
        .map(|part| part.bytes)
        .unwrap_or_default();
    write("meta.xml", &meta)?;
    write(MANIFEST_FILE, manifest.as_bytes())?;
    for name in resources.ordered_entry_names() {
        if let Some(part) = take_part(name) {
            write(name, &part.bytes)?;
        }
    }
    parts.sort_cold_by(|a, b| a.0.cmp(&b.0));
    for (name, part) in parts {
        write(&name, &part.bytes)?;
    }
    (archive.finish().map_err(zip_error)).map_err(Into::into)
}

pub(super) fn write_fodt(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
) -> Result<weavon_ast::Text> {
    let (reference, resources) = reference(options, context, false)?;
    let (content, _) = render(doc, options, context, Format::Fodt, resources)?;
    let lang = document_language(&doc.meta, context);
    let styles = styles_xml(reference, options, lang.as_ref(), context)?;
    let content = parse_xml(&content, "content.xml", context)?.root;
    if !is_el(&content, OFFICE, "document-content") && !is_el(&content, OFFICE, "document") {
        return Err(crate::BoxError::from(Error::App(
            weavon_core::shared::text_from(
                "The FODT template must produce an OpenDocument root element.",
            ),
        )));
    }
    let meta = meta_xml(&doc.meta, archive_timestamp(context));
    let meta = parse_xml(&meta, "meta.xml", context)?.root;
    let styles = parse_xml(&styles, "styles.xml", context)?.root;
    Ok(weavon_core::shared::text_owned(flat_document(
        &content, &styles, &meta,
    )))
}

pub(super) fn zip_error(error: ArchiveError) -> Error {
    crate::app_err_fmt(format_args!("Could not write ODT: {error}"))
}

pub(super) fn parse_xml(value: &str, name: &str, context: &Context) -> Result<XmlDoc> {
    parse_xml_with(
        value,
        name,
        &XmlBudget::new(XmlLimits::from_conversion_limits(
            &context.conversion_limits(),
        )),
    )
}

/// Parses an XML part of the reference document. It uses the XML memory of
/// the conversion, and native mode refuses an external entity.
pub(super) fn parse_reference_xml(value: &str, name: &str, context: &Context) -> Result<XmlDoc> {
    parse_xml_with(value, name, &XmlBudget::for_document(context))
}

fn parse_xml_with(value: &str, name: &str, budget: &XmlBudget) -> Result<XmlDoc> {
    (budget.parse(value, XmlOptions::default()).map_err(|error| {
        error
            .native_refusal("ODT reference")
            .unwrap_or_else(|| Error::Xml {
                file: weavon_core::shared::text_owned(weavon_data::concat3("'", name, "'")),
                message: error.format_pandoc(),
            })
    }))
    .map_err(Into::into)
}

fn reference(
    options: &WriterOptions,
    context: &mut Context,
    copy_parts: bool,
) -> Result<(Option<Vec<u8>>, Resources)> {
    let data_dirs: Vec<String> = context
        .state
        .all_data_dirs()
        .map(ToOwned::to_owned)
        .gather();
    let explicit = options.reference_doc.as_deref();
    let path = if let Some(name) = explicit {
        Some(reference_path(name, context)?)
    } else {
        data_dirs
            .iter()
            .map(|dir| weavon_data::concat2(dir, "/reference.odt"))
            .find(|path| is_file(context, path))
    };
    let mut resources = Resources::default();
    let limit = usize::try_from(context.limits.max_resource_size).unwrap_or(usize::MAX);
    if let Some(path) = path {
        let input = context.read_file_limited(&path, limit)?;
        let mut limits = ArchiveLimits::from_limits(&context.limits);
        limits.max_input = context.limits.max_resource_size;
        let mode = context.compat_mode();
        let mut archive = Archive::open_in_mode(&input, limits, CompatMode::Native)
            .map_err(|error| error.reference_doc_error("ODT", &path, mode))?;
        let styles = archive.read("styles.xml").map_err(zip_error)?;
        resources.text_width = styles
            .as_deref()
            .map(|styles| super::resources::text_width(styles, context));
        resources.layout = archive
            .entry_names()
            .into_iter()
            .map(str::to_owned)
            .gather();
        if copy_parts {
            let names: Vec<_> = archive
                .entry_names()
                .into_iter()
                .filter(|name| is_safe_media_path(name) && !reserved_part(name))
                .map(str::to_owned)
                .gather();
            for name in names {
                if let Some(bytes) = archive.read(&name).map_err(zip_error)? {
                    resources.charge(context, bytes.len(), 1)?;
                    resources.insert(name.clone(), part_type(&name), bytes);
                }
            }
        }
        return Ok((styles, resources));
    }
    let mut styles = None;
    resources.layout = DEFAULT_LAYOUT.map(str::to_owned).to_vec();
    for dir in &data_dirs {
        if styles.is_none() {
            let path = weavon_data::concat2(dir, "/odt/styles.xml");
            if is_file(context, &path) {
                let bytes = context.read_file_limited(&path, limit)?;
                resources.text_width = Some(super::resources::text_width(&bytes, context));
                styles = Some(bytes);
            }
        }
        if copy_parts {
            for name in ["manifest.rdf", "settings.xml"] {
                if !resources.contains(name) {
                    let path = weavon_data::concat3(dir, "/odt/", name);
                    if is_file(context, &path) {
                        let bytes = context.read_file_limited(&path, limit)?;
                        resources.charge(context, bytes.len(), 1)?;
                        resources.insert(name.into(), part_type(name), bytes);
                        if !resources.layout.iter().any(|entry| entry == name) {
                            resources.layout.push(name.into());
                        }
                    }
                }
            }
        }
    }
    if copy_parts && !resources.contains("manifest.rdf") {
        let rdf = concat!(
            "<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" ",
            "xmlns:pkg=\"http://docs.oasis-open.org/ns/office/1.2/meta/pkg#\">",
            "<pkg:Document rdf:about=\"\"><pkg:hasPart rdf:resource=\"content.xml\" />",
            "<pkg:hasPart rdf:resource=\"styles.xml\" /></pkg:Document></rdf:RDF>",
        );
        resources.charge(context, rdf.len(), 1)?;
        resources.insert(
            "manifest.rdf".into(),
            "application/rdf+xml",
            rdf.as_bytes().to_vec(),
        );
    }
    Ok((styles, resources))
}

fn reference_path(name: &str, context: &mut Context) -> Result<String> {
    if let Some(uri) = name.strip_prefix("file://") {
        let path = uri
            .strip_prefix("localhost")
            .filter(|path| path.starts_with('/'))
            .unwrap_or(uri);
        let path = path.split(['?', '#']).next().unwrap_or_default();
        if path.starts_with('/')
            && valid_uri_component(path, b":@/")
            && let Some(bytes) = decode_percent_bytes(path, path.len())
            && !bytes.contains(&0)
            && let Ok(path) = String::from_utf8(bytes)
        {
            return Ok(path);
        }
        return Err(crate::BoxError::from(Error::ResourceNotFound(
            weavon_core::shared::text_from(name),
        )));
    }
    if Path::new(name).is_absolute() {
        return Ok(name.to_owned());
    }
    for dir in context.state.resource_path.clone() {
        let path = if dir == "." {
            name.to_owned()
        } else {
            Path::new(&dir).join(name).to_string_lossy().into_owned()
        };
        if is_file(context, &path) {
            return Ok(path);
        }
    }
    Err(crate::BoxError::from(Error::ResourceNotFound(
        weavon_core::shared::text_from(name),
    )))
}

fn reserved_part(path: &str) -> bool {
    matches!(
        path,
        "mimetype" | "content.xml" | "styles.xml" | "meta.xml" | MANIFEST_FILE
    )
}

fn is_file(context: &mut Context, path: &str) -> bool {
    matches!(
        context.host().path_kind(path, true),
        Ok(weavon_core::PathKind::File)
    )
}

fn part_type(path: &str) -> &'static str {
    if path.ends_with(".xml") {
        "application/xml"
    } else if path.ends_with(".rdf") {
        "application/rdf+xml"
    } else if path.ends_with(".txt") {
        "text/plain"
    } else {
        mime_from_extension(path).unwrap_or("application/octet-stream")
    }
}

/// Writes the manifest as Pandoc does: `content.xml`, the added parts in
/// reverse order, the other parts in the order of the reference, and then the
/// folder of each formula part, one time for each part in it.
fn manifest(resources: &Resources) -> String {
    let mut out = weavon_data::concat_slices(&[
        XML,
        "<manifest:manifest xmlns:manifest=\"",
        ns::MANIFEST,
        "\" manifest:version=\"1.3\">\n  <manifest:file-entry manifest:media-type=\"",
        MIME,
        "\" manifest:full-path=\"/\" manifest:version=\"1.3\" />\n",
    ]);
    let mut extra_keys: Vec<&str> = resources.parts.iter().map(|(k, _)| k.as_str()).gather();
    extra_keys.sort_cold();
    let mut seen = HashSet::new();
    let listed: Vec<&str> = resources
        .ordered_entry_names()
        .chain(extra_keys)
        .filter(|path| {
            *path != "mimetype"
                && *path != MANIFEST_FILE
                && resources.contains(path)
                && seen.insert(*path)
        })
        .gather();
    for path in &listed {
        let Some((_, part)) = resources.parts.iter().find(|(k, _)| k == path) else {
            continue;
        };
        weavon_data::push_slices(
            &mut out,
            &[
                "  <manifest:file-entry manifest:media-type=\"",
                &escaped(&part.media_type),
                "\" manifest:full-path=\"",
                &escaped(path),
                "\" />\n",
            ],
        );
    }
    for path in &listed {
        if path.starts_with("Formula-")
            && let Some((folder, _)) = path.split_once('/')
        {
            weavon_data::push_slices(
                &mut out,
                &[
                    "  <manifest:file-entry manifest:media-type=\"",
                    FORMULA_MIME,
                    "\" manifest:full-path=\"",
                    &escaped(folder),
                    "/\" />\n",
                ],
            );
        }
    }
    out.push_str("</manifest:manifest>");
    out
}
