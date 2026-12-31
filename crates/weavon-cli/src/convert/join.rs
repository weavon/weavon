//! `weavon build INPUT... -o FILE` reads each input in its own format and
//! joins the documents into one.

use crate::Result;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use weavon::ast::walk::{Visitor, VisitorMut, query, walk_inlines_mut, walk_mut};
use weavon::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target, Text};
use weavon::shared::{IntoText, is_scheme_url, percent_decode};
use weavon::{
    Context, FormatId, FormatSpec, HtmlStyleEntry, MediaBag, MediaItem, ReaderOptions, formats,
};
use weavon_archive::media::image_size_and_mime;

use super::input::{self, InputReader, RawInput};
use super::{native_steps, plugin, remove_east_asian_line_breaks};
use crate::envelope::{Facts, scan_reads};
use crate::settings::Settings;

/// The settings of a build that joins its inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinInputs {
    /// The input format of `weavon.yaml`. A file does not use it when the
    /// extension of the file names a different format, except Markdown.
    pub default_from: Option<String>,
}

const IMAGE_EXTENSIONS: [&str; 5] = ["svg", "png", "jpg", "jpeg", "gif"];

/// The document of an image file, which is one paragraph with the image.
/// The text of the image is the file name without its extension.
pub(crate) fn image_document(path: &str, url: &str) -> Option<Pandoc> {
    let (stem, extension) = Path::new(path).file_name()?.to_str()?.rsplit_once('.')?;
    IMAGE_EXTENSIONS
        .iter()
        .any(|known| extension.eq_ignore_ascii_case(known))
        .then(|| Pandoc {
            blocks: vec![Block::Para(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str(stem.into_text())],
                Target::new(url, ""),
            )])],
            ..Pandoc::default()
        })
}

pub(super) fn run_format(settings: &Settings) -> Option<String> {
    let join = settings.native.join.as_ref()?;
    let format = join.default_from.as_deref().unwrap_or("markdown");
    Some(format.to_owned())
}

pub(super) fn wrap_for_join(
    reader: InputReader,
    settings: &Settings,
    spec: &FormatSpec,
    data_dir: &str,
) -> InputReader {
    let Some(join) = &settings.native.join else {
        return reader;
    };
    let given = settings.from.is_some().then(|| Box::new(reader));
    InputReader::Join(JoinReader {
        given,
        default_from: join.default_from.is_some().then(|| spec.clone()),
        data_dir: data_dir.to_owned(),
    })
}

pub(super) struct JoinReader {
    /// The reader of `-f`, which reads each input.
    given: Option<Box<InputReader>>,
    default_from: Option<FormatSpec>,
    data_dir: String,
}

#[derive(Clone, Default)]
pub(in crate::convert) struct JoinedRead {
    parts: Vec<JoinedPart>,
    images: Vec<(Text, MediaItem)>,
    image_files: HashSet<Text>,
    reusable: bool,
}

#[derive(Default)]
pub(crate) struct HtmlStyleAccumulator {
    styles: Vec<HtmlStyleEntry>,
    bytes: usize,
    unsupported: usize,
    truncated: bool,
}

impl HtmlStyleAccumulator {
    pub(crate) fn push(
        &mut self,
        styles: Vec<HtmlStyleEntry>,
        truncated: bool,
        block_offset: usize,
    ) {
        use weavon::shared::css_media::{
            PrintMediaEval, evaluate_print_media_query_list, truncate_utf8,
        };

        const MAX_JOINED_STYLE_BYTES: usize = 1 << 20;
        const MAX_UNSUPPORTED_MEDIA_BLOCKS: usize = 64;

        self.truncated |= truncated;
        for mut entry in styles {
            entry.before_block = entry.before_block.saturating_add(block_offset);
            let eval = match entry.media.as_deref() {
                Some(query) => evaluate_print_media_query_list(query),
                None => PrintMediaEval::Applies,
            };
            match eval {
                PrintMediaEval::Skipped => {}
                PrintMediaEval::Unsupported => {
                    if self.unsupported < MAX_UNSUPPORTED_MEDIA_BLOCKS {
                        self.unsupported += 1;
                        self.styles.push(entry);
                    }
                }
                PrintMediaEval::Applies => {
                    let entry_bytes = entry.bytes.max(entry.css.len());
                    let remaining = MAX_JOINED_STYLE_BYTES.saturating_sub(self.bytes);
                    if entry_bytes <= remaining {
                        self.bytes += entry_bytes;
                        self.styles.push(entry);
                    } else {
                        let slice = truncate_utf8(&entry.css, remaining);
                        self.bytes = MAX_JOINED_STYLE_BYTES;
                        if remaining > 0 {
                            let css = if slice.trim().is_empty() {
                                Text::default()
                            } else {
                                Text::new(slice)
                            };
                            self.styles.push(HtmlStyleEntry {
                                before_block: entry.before_block,
                                media: entry.media,
                                css,
                                bytes: remaining,
                            });
                        }
                        if let Some(tail) = entry.css.get(slice.len()..)
                            && !tail.trim().is_empty()
                        {
                            self.truncated = true;
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn finish(self) -> (Vec<HtmlStyleEntry>, bool) {
        (self.styles, self.truncated)
    }
}

#[derive(Clone)]
struct JoinedPart {
    doc: Pandoc,
    media: MediaBag,
    source: String,
    expand_charts: bool,
    html_head_styles: Vec<HtmlStyleEntry>,
    html_head_styles_truncated: bool,
}

impl JoinedRead {
    pub(super) fn is_reusable(&self) -> bool {
        self.reusable
    }

    pub(super) fn has_charts(&self) -> bool {
        self.parts.iter().any(|part| part.expand_charts)
    }

    pub(super) fn remove_east_asian_line_breaks(&mut self) {
        for part in &mut self.parts {
            remove_east_asian_line_breaks(&mut part.doc);
        }
    }

    pub(super) fn finish(
        self,
        writer: &str,
        settings: &Settings,
        mut facts: Option<&mut Facts>,
        context: &mut Context,
    ) -> Result<Pandoc> {
        let mut parts = Vec::with_capacity(self.parts.len());
        for mut part in self.parts {
            if part.expand_charts {
                let earlier_media = std::mem::replace(&mut context.media, part.media);
                let mut source =
                    (!part.source.is_empty() && part.source != "-").then_some(part.source);
                let result = scan_reads(facts.as_deref_mut(), context, &mut |context| {
                    native_steps::expand_charts_for_source(
                        &mut part.doc,
                        source.take(),
                        writer,
                        settings,
                        context,
                    )
                });
                part.media = std::mem::replace(&mut context.media, earlier_media);
                result?;
            }
            parts.push(Part {
                doc: part.doc,
                media: part.media,
                html_head_styles: part.html_head_styles,
                html_head_styles_truncated: part.html_head_styles_truncated,
            });
        }
        let (joined, html_head_styles, html_head_styles_truncated) =
            join_parts(parts, &self.image_files, &mut context.media);
        for (path, item) in self.images {
            context.media.insert(path, item);
        }
        context.set_html_head_styles(html_head_styles, html_head_styles_truncated);
        Ok(joined)
    }
}

impl JoinReader {
    /// The format that reads `input`. `format` is the format of `-f`.
    pub(super) fn format_of(&self, input: &RawInput, format: &Text) -> Result<Text> {
        match self.given {
            Some(_) => Ok(format.clone()),
            None => self.own_format(input).map(|spec| spec.name),
        }
    }

    fn own_format(&self, input: &RawInput) -> Result<FormatSpec> {
        let named = formats::native_extension_format(&input.name);
        if let Some(spec) = &self.default_from
            && named.is_none_or(|name| name == FormatId::Markdown || name == spec.name)
        {
            return Ok(spec.clone());
        }
        let name = match named {
            Some(name) => name,
            None => formats::native_input_format(&input.name, &input.bytes)?,
        };
        input::format_spec_with_mode(name, weavon::CompatMode::Native)
    }

    pub(super) fn read(
        &mut self,
        format: &str,
        settings: &Settings,
        raw: Vec<RawInput>,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        let joined = self.read_parts(format, settings, raw, options, context)?;
        let writer = options.output_format.as_deref().unwrap_or("");
        joined.finish(writer, settings, None, context)
    }

    pub(super) fn read_parts(
        &mut self,
        format: &str,
        settings: &Settings,
        raw: Vec<RawInput>,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<JoinedRead> {
        let format = format.into_text();
        let reads_images = self.given.is_none();
        let is_image = |name: &str| reads_images && image_document(name, "").is_some();
        let file_scope = settings.file_scope.then(|| {
            let names = raw.iter().map(|input| input.name.as_str());
            input::file_scope_paths(names.filter(|name| !is_image(name)))
        });
        let mut reusable = self.given.as_ref().is_none_or(|reader| reader.is_builtin());
        let mut parts = Vec::new();
        let mut images = Vec::new();
        let mut image_files = HashSet::new();
        for input in raw {
            let name = input.name.clone();
            let path = media_name(&name);
            if reads_images && let Some(doc) = image_document(&name, path) {
                let (_, mime) = image_size_and_mime(&input.bytes, Some(path));
                let item = MediaItem {
                    mime_type: mime.unwrap_or("application/octet-stream").into(),
                    contents: input.bytes,
                };
                image_files.insert(path.into_text());
                images.push((path.into_text(), item));
                parts.push(JoinedPart {
                    doc,
                    media: MediaBag::default(),
                    source: name,
                    expand_charts: false,
                    html_head_styles: Vec::new(),
                    html_head_styles_truncated: false,
                });
                continue;
            }
            let own_format = match &file_scope {
                Some(_) => self.format_of(&input, &format)?,
                None => format.clone(),
            };
            let earlier_media = std::mem::take(&mut context.media);
            context.clear_html_head_styles();
            let (mut doc, expand_charts, part_reusable) = match &mut self.given {
                Some(reader) => {
                    let mut doc = reader.read(&format, settings, vec![input], options, context)?;
                    include(&mut doc, &name, options, settings, context)?;
                    (
                        doc,
                        options.extensions.contains(weavon::Extension::XCharts),
                        true,
                    )
                }
                None => self.read_in_own_format(settings, input, options, context)?,
            };
            let (html_head_styles, html_head_styles_truncated) = context.take_html_head_styles();
            reusable &= part_reusable;
            let media = std::mem::replace(&mut context.media, earlier_media);
            if let Some(paths) = &file_scope
                && let Some((_, prefix)) = paths.iter().find(|(path, _)| *path == name)
            {
                input::scope_file(&mut doc, &own_format, prefix, paths);
            }
            let mut part = Part {
                doc,
                media,
                html_head_styles,
                html_head_styles_truncated,
            };
            resolve_image_paths(&mut part, &name, &mut image_files, context);
            parts.push(JoinedPart {
                doc: part.doc,
                media: part.media,
                source: name,
                expand_charts,
                html_head_styles: part.html_head_styles,
                html_head_styles_truncated: part.html_head_styles_truncated,
            });
        }
        // The spans and the source package belong to one input, not to the
        // joined document.
        *context.span_table_mut() = weavon::SpanTable::default();
        context.set_office_shadow(None);
        Ok(JoinedRead {
            parts,
            images,
            image_files,
            reusable,
        })
    }

    fn read_in_own_format(
        &self,
        settings: &Settings,
        input: RawInput,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<(Pandoc, bool, bool)> {
        let names = [input.name.clone()];
        if formats::native_extension_format(&input.name).is_none()
            && plugin::are_local_files(&names)
            && let Some(plugin) = plugin::plugin_for_inputs(&names, context)?
        {
            let doc =
                InputReader::Plugin(plugin).read("", settings, vec![input], options, context)?;
            return Ok((doc, false, false));
        }
        let spec = self.own_format(&input)?;
        let (mut reader, extensions) =
            InputReader::select(&spec, settings, &self.data_dir, context)?;
        let is_run_format = self
            .default_from
            .as_ref()
            .is_some_and(|run| run.name == spec.name);
        let reusable = reader.is_builtin()
            && (is_run_format
                || !matches!(
                    FormatId::from_name(&spec.name),
                    Some(FormatId::Ipynb | FormatId::Rst | FormatId::T2t)
                ));
        let mut options = options.clone();
        options.extensions = extensions;
        if settings.toc {
            options
                .extensions
                .enable(weavon::Extension::AutoIdentifiers);
        }
        let east_asian = weavon::Extension::EastAsianLineBreaks;
        let joins_lines = options.extensions.contains(east_asian);
        options.extensions.disable(east_asian);
        let mut part = reader.read(&spec.name, settings, vec![input], &options, context)?;
        if joins_lines {
            remove_east_asian_line_breaks(&mut part);
        }
        include(&mut part, &names[0], &options, settings, context)?;
        let expand_charts = options.extensions.contains(weavon::Extension::XCharts);
        Ok((part, expand_charts, reusable))
    }
}

fn include(
    doc: &mut Pandoc,
    input: &str,
    options: &ReaderOptions,
    settings: &Settings,
    context: &mut Context,
) -> Result<()> {
    let input = if input.is_empty() { "-" } else { input };
    native_steps::include(doc, &[input.to_owned()], options, settings, context)
}

struct Part {
    doc: Pandoc,
    media: MediaBag,
    html_head_styles: Vec<HtmlStyleEntry>,
    html_head_styles_truncated: bool,
}

fn media_name(path: &str) -> &str {
    path.strip_prefix("./").unwrap_or(path)
}

fn resolve_image_paths(
    part: &mut Part,
    input: &str,
    files: &mut HashSet<Text>,
    context: &mut Context,
) {
    let folder = Path::new(input)
        .parent()
        .and_then(Path::to_str)
        .filter(|folder| !folder.is_empty() && !super::is_http_url(input));
    let host = context.host();
    let Part { doc, media, .. } = part;
    walk_inlines_mut(doc, |inline| {
        let Inline::Image(b) = inline else {
            return;
        };
        let url = &mut b.2.url;
        let path = media_name(url);
        let is_file = !matches!(path.chars().next(), None | Some('#' | '?'));
        let is_in_media = media.get(url).is_some() || media.get(path).is_some();
        if !is_file || is_in_media || is_scheme_url(url) {
            return;
        }
        if let Some(folder) = folder
            && Path::new(url.as_str()).is_relative()
        {
            let in_folder = |path: &str| weavon::ast::join_text!(folder, "/", path).into_text();
            let is_in_folder = host.file_exists(&in_folder(path))
                || host.file_exists(&in_folder(&percent_decode(path)));
            let is_hidden_by_sandbox = host.is_sandboxed() && !host.file_exists(url);
            if is_in_folder || is_hidden_by_sandbox {
                *url = in_folder(path);
            }
        }
        files.insert(media_name(url).into_text());
    });
}

/// Joins the parts. An identifier that an earlier part has, and a media path
/// that an earlier part or an image file has, get a new name in the later
/// part.
fn join_parts(
    parts: Vec<Part>,
    image_files: &HashSet<Text>,
    all_media: &mut MediaBag,
) -> (Pandoc, Vec<HtmlStyleEntry>, bool) {
    let mut joined = Pandoc::default();
    let mut all_ids = HashSet::new();
    let mut html_styles = HtmlStyleAccumulator::default();
    for Part {
        mut doc,
        media,
        html_head_styles,
        html_head_styles_truncated,
    } in parts
    {
        let mut renames = Renames::default();
        for (path, item) in media.iter() {
            let is_used = |path: &str| {
                all_media.get(path).is_some_and(|other| other != item)
                    || image_files.contains(media_name(path))
            };
            let unique = if is_used(path) {
                let (stem, extension) = path.split_at(path.rfind('.').unwrap_or(path.len()));
                let new = unique_name(stem, extension, |new| {
                    is_used(new) || media.get(new).is_some()
                });
                renames.media.insert(path.clone(), new.clone());
                new
            } else {
                path.clone()
            };
            all_media.insert(unique, item.clone());
        }
        let mut ids = Ids::default();
        query(&doc, &mut ids);
        for id in &ids.0 {
            if all_ids.contains(id) {
                let new = unique_name(id, "", |new| all_ids.contains(new) || ids.0.contains(new));
                all_ids.insert(new.clone());
                renames.ids.insert(id.clone(), new);
            }
        }
        all_ids.extend(ids.0);
        walk_mut(&mut doc, &mut renames);
        join_meta(&mut joined.meta, doc.meta);
        html_styles.push(
            html_head_styles,
            html_head_styles_truncated,
            joined.blocks.len(),
        );
        joined.blocks.extend(doc.blocks);
    }
    let (styles, truncated) = html_styles.finish();
    (joined, styles, truncated)
}

fn join_meta(joined: &mut Meta, part: Meta) {
    for (key, value) in part.0 {
        let keeps_all = matches!(key.as_str(), "references" | "bibliography");
        match joined.0.get_mut(&key) {
            None => {
                joined.0.insert(key, value);
            }
            Some(first) if keeps_all => {
                let mut items = meta_items(std::mem::replace(first, MetaValue::MetaList(vec![])));
                items.extend(meta_items(value));
                *first = MetaValue::MetaList(items);
            }
            Some(_) => {}
        }
    }
}

fn meta_items(value: MetaValue) -> Vec<MetaValue> {
    match value {
        MetaValue::MetaList(items) => items,
        value => vec![value],
    }
}

fn unique_name(stem: &str, end: &str, is_used: impl Fn(&str) -> bool) -> Text {
    let mut number = 1usize;
    loop {
        let new = format!("{stem}-{number}{end}");
        if !is_used(&new) {
            return new.into_text();
        }
        number += 1;
    }
}

#[derive(Default)]
struct Ids(BTreeSet<Text>);

impl Ids {
    fn add(&mut self, attr: &Attr) {
        if !attr.id.is_empty() {
            self.0.insert(attr.id.clone());
        }
    }
}

impl Visitor for Ids {
    fn block(&mut self, block: &Block) {
        match block {
            Block::Header(b) => self.add(&b.1),
            Block::Div(b) => self.add(&b.0),
            Block::CodeBlock(b) => self.add(&b.0),
            Block::Figure(b) => self.add(&b.0),
            Block::Table(table) => self.add(&table.attr),
            _ => {}
        }
    }

    fn inline(&mut self, inline: &Inline) {
        match inline {
            Inline::Span(b) => self.add(&b.0),
            Inline::Code(b) => self.add(&b.0),
            Inline::Link(b) | Inline::Image(b) => self.add(&b.0),
            _ => {}
        }
    }
}

#[derive(Default)]
struct Renames {
    ids: HashMap<Text, Text>,
    media: HashMap<Text, Text>,
}

impl Renames {
    fn attr(&self, attr: &mut Attr) {
        if let Some(new) = self.ids.get(&attr.id) {
            attr.id = new.clone();
        }
    }

    fn url(&self, url: &mut Text) {
        let new = self.media.get(url);
        if let Some(new) = new.or_else(|| self.media.get(media_name(url))) {
            *url = new.clone();
        }
    }
}

impl VisitorMut for Renames {
    fn block(&mut self, block: &mut Block) {
        match block {
            Block::Header(b) => self.attr(&mut b.1),
            Block::Div(b) => self.attr(&mut b.0),
            Block::CodeBlock(b) => self.attr(&mut b.0),
            Block::Figure(b) => self.attr(&mut b.0),
            Block::Table(table) => self.attr(&mut table.attr),
            _ => {}
        }
    }

    fn inline(&mut self, inline: &mut Inline) {
        match inline {
            Inline::Span(b) => self.attr(&mut b.0),
            Inline::Code(b) => self.attr(&mut b.0),
            Inline::Link(b) => {
                self.attr(&mut b.0);
                let url = &mut b.2.url;
                if let Some(id) = url.strip_prefix('#')
                    && let Some(new) = self.ids.get(percent_decode(id).as_str())
                {
                    *url = weavon::ast::join_text!("#", new).into_text();
                } else {
                    self.url(url);
                }
            }
            Inline::Image(b) => {
                self.attr(&mut b.0);
                self.url(&mut b.2.url);
            }
            // A cross-reference such as `@Fig:plot` names the identifier `fig:plot`.
            Inline::Cite(b) => {
                for citation in &mut b.0 {
                    if let Some((prefix, name)) = citation.id.split_once(':') {
                        let id = format!("{}:{name}", prefix.to_ascii_lowercase());
                        if let Some((_, new)) = self
                            .ids
                            .get(id.as_str())
                            .and_then(|new| new.split_once(':'))
                        {
                            citation.id = weavon::ast::join_text!(prefix, ":", new).into_text();
                        }
                    }
                }
            }
            _ => {}
        }
    }
}
