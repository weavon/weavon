use std::{borrow::Cow, collections::HashMap};
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, str_from, text_from};

use crate::CrateResult as Result;
use crate::place::{Place, field};
use crate::schema::{
    Fault, NumberFormat, Object, array, budget_error, charge, decoding, encode, integer, invalid,
    is_text, metadata, object, text,
};
use weavon_archive::media::{
    base64_decode_lenient, decode_percent_bytes, extension_for_mime, sha1_hex,
};
use weavon_ast::{
    Attr, Block, Format, Inline, Meta, MetaValue, OrderedMap, Pandoc, Target, Text,
    json::{JsonKind, JsonValue, parse_value},
    source::{NodeKind, NodePath, SourceSpan, SpanTable},
    walk::walk_inlines_mut,
};
use weavon_core::{Context, Extension, FormatId, IpynbOutput, MediaItem, ReaderOptions, Sources};

type Decoded<T> = std::result::Result<T, Fault>;

fn required<'a, T>(
    map: JsonValue<'a>,
    key: &'static str,
    decode: fn(JsonValue<'a>) -> Option<T>,
) -> Decoded<T> {
    map.lookup(key).and_then(decode).ok_or(Fault::Field(key))
}

fn optional<'a, T>(
    map: JsonValue<'a>,
    key: &'static str,
    decode: fn(JsonValue<'a>) -> Option<T>,
) -> Decoded<Option<T>> {
    map.lookup(key)
        .filter(|value| value.kind() != JsonKind::Null)
        .map(|value| decode(value).ok_or(Fault::Field(key)))
        .transpose()
}

fn only_object(value: JsonValue<'_>) -> Option<JsonValue<'_>> {
    (value.kind() == JsonKind::Object).then_some(value)
}

fn string(value: JsonValue<'_>) -> Option<&str> {
    value.as_str()
}

fn push(attr: &mut Attr, key: &str, value: &str) {
    attr.attributes.push((text_from(key), text_from(value)));
}

fn attr(id: &str, classes: &[&str]) -> Attr {
    let classes = classes.iter().map(|class| text_from(class)).collect();
    Attr::new(id, classes, Vec::new())
}

pub(crate) fn read(
    sources: &Sources,
    options: &ReaderOptions,
    context: &mut Context,
) -> Result<Pandoc> {
    crate::check_deadline(context)?;
    let size = sources
        .0
        .iter()
        .map(|source| source.text.len() as u64)
        .fold(0, u64::saturating_add);
    if size > context.limits.max_input_size {
        return Err(budget_error());
    }
    let native = context.compat_mode().is_native();
    let mut source = sources.concat();
    source.push('\n');
    let tape = parse_value(&source, context.limits.max_nesting_depth).map_err(|error| {
        if error.is_too_deep() {
            decoding("Notebook exceeds the nesting limit")
        } else {
            let message = error.to_string();
            if message == "Trailing garbage" {
                if native {
                    decoding("The notebook has text after its JSON value")
                } else {
                    invalid()
                }
            } else {
                decoding(&message)
            }
        }
    })?;
    let root = tape.root();
    let root = only_object(root).ok_or_else(|| {
        decoding(&weavon_ast::join_text!(
            "Error in $: parsing Notebook failed, expected Object, but encountered ",
            root.type_name()
        ))
    })?;
    let version = root
        .lookup("nbformat")
        .filter(|value| value.kind() != JsonKind::Null)
        .map(|value| {
            integer(value).ok_or_else(|| match value.kind() {
                JsonKind::Number(source) => decoding(&weavon_ast::join_text!("Error in $.nbformat: parsing Int failed, value is either floating or will cause over or underflow ", source)),
                _ => decoding(&weavon_ast::join_text!("Error in $.nbformat: parsing Int failed, expected Number, but encountered ", value.type_name())),
            })
        })
        .transpose()?
        .unwrap_or_default();
    if version > 4 {
        return Err(if native {
            decoding(&weavon_ast::join_text!(
                "Weavon reads nbformat 4 and earlier, and the notebook has nbformat ",
                version
            ))
        } else {
            invalid()
        });
    }
    let explain = |fault: Fault| fault.explain("The notebook", native);
    let minor = optional(root, "nbformat_minor", integer)
        .map_err(explain)?
        .unwrap_or_default();
    let fields = optional(root, "metadata", object)
        .map_err(explain)?
        .unwrap_or_default();
    let mut markdown_options = options.clone();
    markdown_options.standalone = false;
    let mut notebook = Notebook {
        options,
        markdown_options,
        budget: usize::try_from(
            context
                .limits
                .max_input_size
                .min(context.limits.max_archive_size)
                .min(size.max(1024).saturating_mul(64)),
        )
        .unwrap_or(usize::MAX),
        context,
        spans: SpanTable::new(),
    };
    let place = if notebook.context.track_source_spans() {
        Place::new(&source)
    } else {
        Place::default()
    };
    let language = fields
        .get("kernelspec")
        .and_then(|value| value.lookup("language"))
        .and_then(|value| value.as_str())
        .unwrap_or("python");
    let mut places = place.get("cells").children();
    let cells = if version == 4 {
        required(root, "cells", array)
            .map_err(explain)?
            .collect::<Vec<_>>()
    } else {
        if root.lookup("worksheets").is_none() {
            return Err(decoding("Error in $: key \"worksheets\" not found"));
        }
        let mut cells = Vec::new();
        places.clear();
        for (_, sheet) in place.get("worksheets").children() {
            places.extend(sheet.get("cells").children());
        }
        for sheet in required(root, "worksheets", array).map_err(explain)? {
            let sheet = only_object(sheet).ok_or_else(|| explain(Fault::Field("worksheets")))?;
            cells.extend(required(sheet, "cells", array).map_err(explain)?);
        }
        cells
    };
    let mut meta = OrderedMap::new();
    for (key, value) in fields {
        meta.insert(
            key.into_text(),
            metadata(value, &mut notebook.budget, notebook.context)?,
        );
    }
    for (key, number) in [("nbformat", version), ("nbformat_minor", minor)] {
        let number = MetaValue::MetaString(weavon_data::i64_str(number).into_text());
        meta.insert(key.into_text(), number);
    }
    meta.sort_keys();
    let mut places = places.into_iter();
    let mut blocks = Vec::with_capacity(cells.len());
    for (number, cell) in (1_usize..).zip(cells) {
        let place = places.next().unwrap_or_default().1;
        let index = blocks.len();
        let block = only_object(cell)
            .ok_or(Fault::CellNotObject)
            .and_then(|cell| notebook.cell(cell, (index, place), language, version < 4))
            .map_err(|fault| fault.explain(&weavon_ast::join_text!("Cell ", number), native))?;
        blocks.push(block);
    }
    *notebook.context.span_table_mut() = notebook.spans;
    let mut doc_meta = OrderedMap::new();
    doc_meta.insert("jupyter".into_text(), MetaValue::MetaMap(meta));
    Ok(Pandoc {
        meta: Meta(doc_meta),
        blocks,
    })
}

struct Notebook<'a> {
    options: &'a ReaderOptions,
    markdown_options: ReaderOptions,
    context: &'a mut Context,
    budget: usize,
    spans: SpanTable,
}

impl Notebook<'_> {
    #[inline(never)]
    fn mark(&mut self, path: &[usize], kind: NodeKind, range: std::ops::Range<usize>) {
        if let Some(span) = SourceSpan::from_range(range).filter(|span| !span.is_empty()) {
            let path = path.iter().map(|index| *index as u32);
            self.spans.insert(NodePath::from_indices(path), kind, span);
        }
    }

    fn mark_text(&mut self, path: &[usize], kind: NodeKind, place: Place<'_>, key: &str) {
        self.mark(path, kind, place.get(key).pieces(0).all());
    }

    #[inline(never)]
    fn attrs(&mut self, metadata: Object<'_>, strings: bool) -> Result<Vec<(Text, Text)>> {
        let mut out = Vec::new();
        for (key, value) in metadata {
            crate::check_deadline(self.context)?;
            let text = if let Some(text) = value.as_str().filter(|_| strings) {
                charge(&mut self.budget, 1 + text.len())?;
                text_from(text)
            } else {
                encode(value, NumberFormat::Compact, &mut self.budget)?.into_text()
            };
            out.push((key.into_text(), text));
        }
        Ok(out)
    }

    fn cell(
        &mut self,
        cell: JsonValue<'_>,
        (index, place): (usize, Place<'_>),
        language: &str,
        legacy: bool,
    ) -> Decoded<Block> {
        crate::check_deadline(self.context)?;
        self.mark(&[index], NodeKind::Div, place.span());
        let kind = required(cell, "cell_type", string)?;
        let id = optional(cell, "id", string)?.unwrap_or_default();
        let metadata = if legacy {
            optional(cell, "metadata", object)?.unwrap_or_default()
        } else {
            required(cell, "metadata", object)?
        };
        let mut attr = attr(id, &["cell", kind]);
        let raw_markdown = self.options.extensions.contains(Extension::RawMarkdown);
        let blocks = match kind {
            "markdown" | "heading"
                if kind == "heading" && legacy || kind == "markdown" && !raw_markdown =>
            {
                let mut source = required(cell, "source", text)?;
                let mut prefix = 0;
                if kind == "heading" {
                    let level = required(cell, "level", integer)?.clamp(1, 6) as usize;
                    source
                        .to_mut()
                        .insert_str(0, str_from("###### ", 6 - level));
                    prefix = level + 1;
                    *attr.classes.at_mut(1) = "markdown".into_text();
                }
                let mut blocks = weavon_markdown::read_markdown(
                    &source,
                    "",
                    &self.markdown_options,
                    self.context,
                )?
                .blocks;
                let spans = std::mem::take(self.context.span_table_mut());
                let pieces = place.get("source").pieces(prefix);
                for (path, entry) in spans.iter() {
                    let path = path.indices().iter().map(|part| *part as usize);
                    let path: Vec<_> = std::iter::once(index).chain(path).collect();
                    self.mark(&path, entry.kind, pieces.map(entry.span));
                }
                let attachments = optional(cell, "attachments", object)?.unwrap_or_default();
                let mut media: Decoded<()> = Ok(());
                let native = self.context.compat_mode().is_native();
                let mut resolved = HashMap::<String, String>::new();
                walk_inlines_mut(&mut blocks, |inline| {
                    if let Inline::Image(b) = inline
                        && let Some(name) = b.2.url.strip_prefix("attachment:")
                    {
                        if let Some(path) = resolved.get(name) {
                            b.2.url = text_from(path);
                            return;
                        }
                        let mut path = if attr.id.is_empty() {
                            name.to_owned()
                        } else {
                            weavon_ast::join_text!(attr.id, "-", name)
                        };
                        let name_decoded = decode_percent_bytes(name, name.len())
                            .and_then(|bytes| String::from_utf8(bytes).ok());
                        if media.is_ok()
                            && let Some(bundle) = attachments.get(name).or_else(|| {
                                name_decoded.as_deref().and_then(|key| attachments.get(key))
                            })
                        {
                            media = (|| {
                                let invalid = || Fault::Field("attachments");
                                let bundle = object(*bundle).ok_or_else(invalid)?;
                                if let Some((mime, bytes)) = bundle.into_iter().next() {
                                    let content = text(bytes).ok_or_else(invalid)?;
                                    let content_path = native
                                        && (attr.id.is_empty()
                                            || self.context.media.get(&path).is_some());
                                    let target = (!content_path).then_some(path.as_str());
                                    path = self.media(mime, content, target)?;
                                }
                                Ok(())
                            })();
                        }
                        let url = text_from(&path);
                        resolved.insert(name.to_owned(), path);
                        b.2.url = url;
                    }
                });
                media?;
                blocks
            }
            "code" => {
                let key = if legacy { "input" } else { "source" };
                let source = required(cell, key, text)?;
                self.mark_text(&[index, 0], NodeKind::CodeBlock, place, key);
                if let Some(count) = optional(
                    cell,
                    if legacy {
                        "prompt_number"
                    } else {
                        "execution_count"
                    },
                    integer,
                )? {
                    push(&mut attr, "execution_count", &weavon_data::i64_str(count));
                }
                if legacy && cell.lookup("language").is_some() {
                    let language = required(cell, "language", string)?;
                    push(&mut attr, "language", language);
                }
                let code = Block::code_block(self::attr("", &[language]), source.into_text());
                let mut blocks = vec![code];
                let mut places = place.get("outputs").children().into_iter();
                for output in required(cell, "outputs", array)? {
                    let output = only_object(output).ok_or(Fault::Field("outputs"))?;
                    let place = places.next().unwrap_or_default().1;
                    let path = [index, blocks.len()];
                    blocks.push(self.output(output, path, place, legacy)?);
                }
                blocks
            }
            "raw" | "markdown" => {
                let mut format = kind;
                if kind == "raw" {
                    let mime = ["raw_mimetype", "format"]
                        .into_iter()
                        .find_map(|key| metadata.get(key).and_then(|value| value.as_str()))
                        .unwrap_or("ipynb");
                    format = raw_format(mime).unwrap_or(mime);
                }
                self.mark_text(&[index, 0], NodeKind::RawBlock, place, "source");
                vec![Block::raw_block(
                    Format(format.into_text()),
                    required(cell, "source", text)?.into_text(),
                )]
            }
            _ => return Err(Fault::Field("cell_type")),
        };
        attr.attributes.extend(self.attrs(metadata, true)?);
        Ok(Block::div(attr, blocks))
    }

    fn output(
        &mut self,
        output: JsonValue<'_>,
        [cell, index]: [usize; 2],
        place: Place<'_>,
        legacy: bool,
    ) -> Decoded<Block> {
        crate::check_deadline(self.context)?;
        self.mark(&[cell, index], NodeKind::Div, place.span());
        let kind = required(output, "output_type", string)?;
        let kind = match (legacy, kind) {
            (true, "pyout") => "execute_result",
            (true, "pyerr") => "error",
            _ => kind,
        };
        let all = self.options.ipynb_output == IpynbOutput::All
            || self.options.output_format.as_deref() == Some(FormatId::Ipynb.as_str());
        let none = self.options.ipynb_output == IpynbOutput::None;
        let native = self.context.compat_mode().is_native();
        let mut attr = attr("", &["output", kind]);
        let blocks = weavon_ast::match_name! { kind,
            "stream" | "error" => {
                let text = if kind == "stream" {
                    attr.classes
                        .push(required(output, if legacy { "stream" } else { "name" }, string)?.into_text());
                    required(output, "text", text)?
                } else {
                    for &key in &["ename", "evalue"] {
                        push(&mut attr, key, required(output, key, string)?);
                    }
                    let mut trace = String::new();
                    for line in required(output, "traceback", array)? {
                        trace.push_str(line.as_str().ok_or(Fault::Field("traceback"))?);
                        trace.push('\n');
                    }
                    trace.into()
                };
                if none {
                    vec![]
                } else {
                    let key = if kind == "stream" { "text" } else { "traceback" };
                    self.mark_text(&[cell, index, 0], NodeKind::CodeBlock, place, key);
                    vec![Block::code_block(
                        Attr::default(),
                        if all {
                            text.into_text()
                        } else {
                            strip_terminal(text, native).into_text()
                        },
                    )]
                }
            },
            "execute_result" | "display_data" => {
                if kind == "execute_result" {
                    let key = if legacy {
                        "prompt_number"
                    } else {
                        "execution_count"
                    };
                    let count = if !legacy
                        && self.context.compat_mode().is_native()
                        && (output.lookup(key)).is_some_and(|count| count.kind() == JsonKind::Null)
                    {
                        "null".to_owned()
                    } else {
                        weavon_data::i64_str(required(output, key, integer)?)
                    };
                    push(&mut attr, "execution_count", &count);
                }
                let metadata = if legacy {
                    optional(output, "metadata", object)?.unwrap_or_default()
                } else {
                    required(output, "metadata", object)?
                };
                let mut data = if legacy {
                    legacy_mimes()
                        .filter_map(|(key, mime)| output.lookup(key).map(|raw| (mime, raw)))
                        .collect()
                } else {
                    required(output, "data", object)?
                };
                let wrong_data = || Fault::Field("data");
                for (mime, value) in &data {
                    if !is_json(mime) && !is_text(*value) {
                        return Err(wrong_data());
                    }
                }
                if none {
                    data.clear();
                } else if !all {
                    let preferred = match self
                        .options
                        .output_format
                        .as_deref()
                        .and_then(FormatId::from_name)
                    {
                        Some(
                            FormatId::Html
                            | FormatId::Html4
                            | FormatId::Html5
                            | FormatId::Revealjs
                            | FormatId::S5
                            | FormatId::Slideous
                            | FormatId::Slidy
                            | FormatId::Dzslides,
                        ) => "text/html",
                        Some(FormatId::Latex | FormatId::Beamer) => "text/latex",
                        Some(FormatId::Markdown) => "text/markdown",
                        _ => "",
                    };
                    let best = data
                        .keys()
                        .filter_map(|mime| rank(mime, preferred).map(|rank| (rank, *mime)))
                        .min()
                        .map(|(_, mime)| mime);
                    data.retain(|mime, _| Some(*mime) == best);
                }
                let mut blocks = Vec::new();
                let places = if legacy { place } else { place.get("data") }.fields();
                for (mime, raw) in data {
                    let key = if legacy {
                        legacy_mimes()
                            .find(|(_, m)| *m == mime)
                            .map_or(mime, |(k, _)| k)
                    } else {
                        mime
                    };
                    let place = field(&places, key);
                    let at = [cell, index, blocks.len()];
                    let mut source = place.pieces(0).all();
                    if is_json(mime) {
                        source = place.span();
                        let code = encode(raw, NumberFormat::Compact, &mut self.budget)?;
                        let block = Block::code_block(self::attr("", &["json"]), code.into_text());
                        self.mark(&at, NodeKind::of_block(&block), source);
                        blocks.push(block);
                        continue;
                    }
                    let text = text(raw).ok_or_else(wrong_data)?;
                    let block = if mime == "application/pdf" || mime.starts_with("image/") {
                        let path = self.media(mime, text, None)?;
                        let image_attr = (metadata.get(mime).copied())
                            .filter(|value| value.kind() != JsonKind::Null)
                            .map(|value| object(value).ok_or(Fault::Field("metadata")))
                            .transpose()?
                            .unwrap_or_default();
                        let image_attr = self.attrs(image_attr, false)?;
                        let [cell, index, block] = at;
                        self.mark(&[cell, index, block, 0], NodeKind::Image, source.clone());
                        Block::Para(vec![Inline::image(
                            Attr::new("", vec![], image_attr),
                            vec![],
                            Target::new(path, ""),
                        )])
                    } else if let Some(format) = raw_format(mime) {
                        Block::raw_block(Format(format.into_text()), text.into_text())
                    } else if mime == "text/plain" {
                        let text = if all { text } else { strip_terminal(text, native) };
                        Block::code_block(Attr::default(), text.into_text())
                    } else {
                        continue;
                    };
                    self.mark(&at, NodeKind::of_block(&block), source);
                    blocks.push(block);
                }
                blocks
            },
            _ => return Err(Fault::Field("output_type")),
        };
        Ok(Block::div(attr, blocks))
    }

    #[inline(never)]
    fn media(&mut self, mime: &str, text: Cow<'_, str>, path: Option<&str>) -> Result<String> {
        let limit = usize::try_from(self.context.limits.max_resource_size)
            .unwrap_or(usize::MAX)
            .min(self.budget);
        let bytes = if mime == "image/svg+xml" {
            if text.len() > limit {
                return Err(budget_error());
            }
            text.into_owned().into_bytes()
        } else {
            base64_decode_lenient(&text, limit).ok_or_else(budget_error)?
        };
        let path = path.map(str::to_owned).unwrap_or_else(|| {
            let mut name = sha1_hex(&bytes);
            if let Some(extension) = extension_for_mime(mime) {
                name.push('.');
                name.push_str(extension);
            }
            name
        });
        charge(&mut self.budget, bytes.len())?;
        self.context.media.insert(
            path.clone(),
            MediaItem {
                mime_type: mime.into_text(),
                contents: bytes,
            },
        );
        Ok(path)
    }
}

/// The MIME type of each output key before nbformat 4.
const LEGACY_MIMES: &str = "text=text/plain html=text/html latex=text/latex \
    svg=image/svg+xml png=image/png jpeg=image/jpeg json=application/json";

fn legacy_mimes() -> impl Iterator<Item = (&'static str, &'static str)> {
    LEGACY_MIMES
        .split(' ')
        .filter_map(|row| row.split_once('='))
}

fn is_json(mime: &str) -> bool {
    mime == "application/json" || (mime.starts_with("application/") && mime.ends_with("+json"))
}

fn raw_format(mime: &str) -> Option<&str> {
    weavon_ast::match_name! { mime,
        "text/html" => Some("html"),
        "text/latex" | "application/pdf" => Some("latex"),
        "text/markdown" => Some("markdown"),
        _ => None,
    }
}

fn rank(mime: &str, preferred: &str) -> Option<u8> {
    if mime == preferred {
        return Some(0);
    }
    if mime == "application/pdf" {
        return Some(1);
    }
    if mime.starts_with("image/") {
        return Some(2);
    }
    if is_json(mime) {
        return Some(3);
    }
    Some(weavon_ast::match_name! { mime,
        "text/plain" => 4,
        "text/html" => 5,
        "text/latex" => 6,
        "text/markdown" => 7,
        _ => return None,
    })
}

/// Removes the color codes of a terminal. Pandoc removes the text from `ESC [`
/// to the next `m`. Native mode removes one complete control sequence.
fn strip_terminal(text: Cow<'_, str>, native: bool) -> Cow<'_, str> {
    if !text.contains("\x1b[") {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = &*text;
    while let Some((plain, code)) = rest.split_once("\x1b[") {
        out.push_str(plain);
        rest = code
            .split_once(|c: char| c == 'm' || native && ('@'..='~').contains(&c))
            .map_or("", |(_, after)| after);
    }
    out.push_str(rest);
    out.into()
}
