//! `weavon build INPUT... -o FILE` reads each input in its own format and
//! joins the documents into one.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::Path;

use weavon::ast::walk::{Visitor, VisitorMut, query, walk_inlines_mut, walk_mut};
use weavon::ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Target, Text};
use weavon::shared::{IntoText, is_scheme_url, percent_decode};
use weavon::{Context, FormatId, FormatSpec, MediaBag, ReaderOptions, Result, formats};

use super::input::{self, InputReader, RawInput};
use super::{native_steps, plugin, remove_east_asian_line_breaks};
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
    inputs: &[String],
    spec: &FormatSpec,
    data_dir: &str,
) -> InputReader {
    let Some(join) = &settings.native.join else {
        return reader;
    };
    let given = settings.from.is_some().then(|| Box::new(reader));
    let one_read = match &given {
        Some(reader) => reader.is_builtin(),
        None => inputs.iter().all(|input| {
            let format = formats::native_extension_format(input).and_then(FormatId::from_name);
            image_document(input, "").is_some()
                || !matches!(
                    format,
                    None | Some(FormatId::Ipynb | FormatId::Rst | FormatId::T2t)
                )
        }),
    };
    InputReader::Join(JoinReader {
        given,
        one_read,
        default_from: join.default_from.is_some().then(|| spec.clone()),
        data_dir: data_dir.to_owned(),
    })
}

pub(super) struct JoinReader {
    /// The reader of `-f`, which reads each input.
    given: Option<Box<InputReader>>,
    /// `true` when the document is the same for each output format, so one
    /// read serves each `-o`.
    pub(super) one_read: bool,
    default_from: Option<FormatSpec>,
    data_dir: String,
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
        let format = format.into_text();
        let file_scope = settings
            .file_scope
            .then(|| input::file_scope_paths(raw.iter().map(|input| input.name.as_str())));
        let mut parts = Vec::new();
        let mut image_files = HashSet::new();
        for (index, input) in raw.into_iter().enumerate() {
            let name = input.name.clone();
            let own_format = match &file_scope {
                Some(_) => self.format_of(&input, &format)?,
                None => format.clone(),
            };
            let earlier_media = std::mem::take(&mut context.media);
            let mut doc = match &mut self.given {
                Some(reader) => {
                    let mut doc = reader.read(&format, settings, vec![input], options, context)?;
                    include(&mut doc, &name, options, settings, context)?;
                    doc
                }
                None => self.read_in_own_format(settings, input, options, context)?,
            };
            let media = std::mem::replace(&mut context.media, earlier_media);
            if let Some(paths) = &file_scope
                && let Some((_, prefix)) = paths.get(index)
            {
                input::scope_file(&mut doc, &own_format, prefix, paths);
            }
            let mut part = Part { doc, media };
            resolve_image_paths(&mut part, &name, &mut image_files);
            parts.push(part);
        }
        // The spans and the source package belong to one input, not to the
        // joined document.
        *context.span_table_mut() = weavon::SpanTable::default();
        context.office_shadow = None;
        Ok(join_parts(parts, &image_files, &mut context.media))
    }

    fn read_in_own_format(
        &self,
        settings: &Settings,
        input: RawInput,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        let names = [input.name.clone()];
        let url = match input.name.rsplit_once('/') {
            Some((_, name)) if !super::is_http_url(&input.name) => name,
            _ => input.name.as_str(),
        };
        if let Some(image) = image_document(&input.name, url) {
            return Ok(image);
        }
        if formats::native_extension_format(&input.name).is_none()
            && plugin::are_local_files(&names)
            && let Some(plugin) = plugin::plugin_for_inputs(&names, context)?
        {
            return InputReader::Plugin(plugin).read("", settings, vec![input], options, context);
        }
        let spec = self.own_format(&input)?;
        let (mut reader, extensions) =
            InputReader::select(&spec, settings, &self.data_dir, context)?;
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
        Ok(part)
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
}

/// Makes the image paths relative to the working folder, and adds them to
/// `files`.
fn resolve_image_paths(part: &mut Part, input: &str, files: &mut HashSet<Text>) {
    let folder = Path::new(input)
        .parent()
        .and_then(Path::to_str)
        .filter(|folder| !folder.is_empty() && !super::is_http_url(input));
    let Part { doc, media } = part;
    walk_inlines_mut(doc, |inline| {
        let Inline::Image(b) = inline else {
            return;
        };
        let url = &mut b.2.url;
        if media.get(url).is_some() || is_scheme_url(url) {
            return;
        }
        if let Some(folder) = folder
            && Path::new(url.as_str()).is_relative()
            && Path::new(folder)
                .join(percent_decode(url).as_str())
                .is_file()
        {
            *url = weavon::ast::join_text!(folder, "/", url).into_text();
        }
        files.insert(url.clone());
    });
}

/// Joins the parts. An identifier that an earlier part has, and a media path
/// that an earlier part or an image file has, get a new name in the later
/// part.
fn join_parts(parts: Vec<Part>, image_files: &HashSet<Text>, all_media: &mut MediaBag) -> Pandoc {
    let mut joined = Pandoc::default();
    let mut all_ids = HashSet::new();
    for Part { mut doc, media } in parts {
        let mut renames = Renames::default();
        for (path, item) in media.iter() {
            let is_used = |path: &str| {
                all_media.get(path).is_some_and(|other| other != item) || image_files.contains(path)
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
        joined.blocks.extend(doc.blocks);
    }
    joined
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
        if let Some(new) = self.media.get(url) {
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
