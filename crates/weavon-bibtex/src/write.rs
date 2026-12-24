use crate::CrateResult as Result;
use std::{borrow::Cow, rc::Rc};
use weavon_ast::{Attr, Block, Inline, Meta, MetaValue, Pandoc, Text};
use weavon_citeproc::case_transform::add_text_case;
use weavon_citeproc::reference::{Date, DateParts, raw_date_edtf};
use weavon_citeproc::types::TextCase;
use weavon_core::shared::chunks::inspect_tree;
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::shared::stringify_meta;
use weavon_core::{Context, Extension, WrapOption, WriterOptions};
use weavon_layout::{Doc, Sink, Tape, doc_to_tape};
use weavon_templates::{Template, Val};

use crate::{Fields, bib::MONTHS, depth_error, words};

pub(crate) fn write(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    latex: bool,
) -> Result<Text> {
    crate::check_deadline(context)?;
    let body = entries(doc, options, context, latex)?;
    let Some(template) = &options.template else {
        return Ok(weavon_core::shared::text_owned(body));
    };
    // Pandoc gives the template only the variables, never the metadata.
    let mut fields = meta_to_context(
        &Meta::default(),
        &options.variables,
        context.limits.max_nesting_depth,
        &mut |_| Ok(Doc::default()),
        &mut |_| Ok(Doc::default()),
    )?;
    fields.insert("body", Val::text(body.strip_suffix('\n').unwrap_or(&body)));
    Ok(context
        .render_template_owned(template, fields, None)?
        .into())
}

fn entries(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    latex: bool,
) -> Result<String> {
    let Some(MetaValue::MetaList(entries)) = doc.meta.get("references") else {
        return Ok(String::new());
    };
    let mut options = options.clone();
    options.extensions.disable(Extension::Smart);
    if options.wrap_text == WrapOption::WrapPreserve {
        options.wrap_text = WrapOption::WrapNone;
    }
    let width = if options.wrap_text == WrapOption::WrapAuto {
        usize::try_from(options.columns).ok()
    } else {
        None
    };
    let mut output = String::new();
    // Each field renders the whole template, so its text has a total budget.
    let mut template_budget = context.limits.max_input_size;
    let mut frame = Frame::Unknown;
    for entry in entries {
        crate::check_deadline(context)?;
        let MetaValue::MetaMap(map) = entry else {
            continue;
        };
        let Some(id) = map
            .get("id")
            .filter(|value| !matches!(value, MetaValue::MetaBool(_) | MetaValue::MetaMap(_)))
        else {
            continue;
        };
        let limit = context.limits.max_nesting_depth.min(128);
        if inspect_tree(&[], map.values(), limit, |_| {}).is_err() {
            return Err(depth_error());
        }
        let mut writer = EntryWriter {
            map,
            options: &options,
            context,
            latex,
            fields: Sink::new(width, usize::MAX),
            has_fields: false,
            template_budget: &mut template_budget,
            frame: &mut frame,
        };
        let kind = writer.fields()?;
        let fields = writer.fields.finish().unwrap_or_default();
        output.push_str(&weavon_data::concat5(
            "@",
            kind,
            "{",
            &stringify_meta(id),
            ",\n",
        ));
        if !fields.is_empty() {
            output.push_str(&fields);
            output.push('\n');
        }
        output.push_str("}\n");
        if output.len() as u64 > context.limits.max_output_size {
            return Err(crate::app_err("the bibliography exceeds the output size limit").into());
        }
    }
    Ok(output)
}

/// The word that stands for a field in [`Frame::Around`].
const FIELD_MARK: &str = "weavonfieldmark";

/// The text of the template around each field that has a [`plain_len`].
enum Frame {
    Unknown,
    /// The template can write such a field in different ways.
    Changes,
    Around(Rc<str>, Rc<str>),
}

struct EntryWriter<'a> {
    map: &'a Fields,
    options: &'a WriterOptions,
    context: &'a mut Context,
    latex: bool,
    fields: Sink,
    has_fields: bool,
    template_budget: &'a mut u64,
    frame: &'a mut Frame,
}

impl EntryWriter<'_> {
    fn fields(&mut self) -> Result<&'static str> {
        let kind = self.text("type");
        let genre = self.text("genre");
        let lang = self.text("language");
        let bib_kind = match kind.as_str() {
            "chapter"
                if self.map.contains_key("editor") && self.map.contains_key("container-title") =>
            {
                "incollection"
            }
            "chapter" | "entry-encyclopedia" if !self.latex || kind == "chapter" => "inbook",
            "entry-encyclopedia" => "inreference",
            "thesis" if genre == "mathesis" => "mastersthesis",
            "thesis" => "phdthesis",
            "report" if self.latex => "report",
            "report" => "techreport",
            other => match weavon_data::cold::lookup(weavon_data::cold::BIBTEX_WRITE_KIND, other) {
                Some(mapped)
                    if self.latex
                        || weavon_ast::is_name!(
                            mapped,
                            "article" | "book" | "booklet" | "inproceedings" | "unpublished"
                        ) =>
                {
                    mapped
                }
                _ => "misc",
            },
        };
        for &(key, target) in &[
            ("author", "author"),
            ("editor", "editor"),
            ("translator", "translator"),
            ("container-author", "bookauthor"),
        ] {
            if let Some(value) = self.map.get(key) {
                self.render(target, &render_names(value))?;
            }
        }
        self.normal("publisher", "publisher")?;
        if let Some(value) = self.map.get("title") {
            let mut content = inlines(value).into_owned();
            if lang.is_empty() || lang == "en" || lang.starts_with("en-") {
                let mut first = true;
                protect_title(&mut content, &mut first);
                content = add_text_case(
                    None,
                    TextCase::TitleCase,
                    content,
                    self.context.limits.max_nesting_depth,
                )
                .map_err(|_| depth_error())?;
            } else if !self.latex {
                content = vec![Inline::span(Attr::default(), content)];
            }
            self.render("title", &content)?;
        }
        weavon_ast::match_name! { bib_kind,
            "article" | "review" => self.normal("container-title", "journal")?,
            "inbook" | "incollection" | "inreference" | "inproceedings" => {
                self.normal("container-title", "booktitle")?;
            },
            _ => {}
        }
        for &(key, target) in &[
            ("collection-title", "series"),
            ("edition", "edition"),
            ("volume", "volume"),
            ("number-of-volumes", "volumes"),
        ] {
            self.normal(key, target)?;
        }
        for &key in &["issue", "collection-number", "number"] {
            if self.map.contains_key(key) {
                self.normal(key, "number")?;
                break;
            }
        }
        self.normal("page", "pages")?;
        if self.latex {
            self.normal("version", "version")?;
        }
        let thesis_type = match genre.as_str() {
            "mathesis" => "mastersthesis",
            "phdthesis" => "phdthesis",
            _ => "",
        };
        self.text_field("type", thesis_type);
        self.dates()?;
        self.normal("publisher-place", "address")?;
        if !self.latex {
            self.normal("note", "note")?;
        }
        for &(key, target) in &[
            ("URL", "url"),
            ("DOI", "doi"),
            ("ISBN", "isbn"),
            ("ISSN", "issn"),
        ] {
            if !self.latex && matches!(target, "isbn" | "issn") {
                continue;
            }
            let text = self
                .map
                .get(key)
                .or_else(|| self.map.get(target))
                .map(stringify_meta);
            self.text_field(target, &text.unwrap_or_default());
        }
        if self.latex {
            self.normal("note", "note")?;
            self.normal("language", "langid")?;
        }
        self.normal("abstract", "abstract")?;
        self.normal("annote", "annote")?;
        if self.latex {
            let subtype = match kind.as_str() {
                "article-magazine" => "magazine",
                "article-newspaper" => "newspaper",
                _ => "",
            };
            self.text_field("entrysubtype", subtype);
        }
        Ok(bib_kind)
    }

    fn text(&self, key: &str) -> Text {
        self.map.get(key).map(stringify_meta).unwrap_or_default()
    }

    fn normal(&mut self, key: &str, target: &str) -> Result<()> {
        if let Some(value) = self.map.get(key) {
            self.render(target, &inlines(value))?;
        }
        Ok(())
    }

    fn text_field(&mut self, key: &str, text: &str) {
        if !text.is_empty() {
            self.push_field(key, |out| out.text(text));
        }
    }

    fn push_field(&mut self, key: &str, contents: impl FnOnce(&mut Sink)) {
        let out = &mut self.fields;
        if std::mem::replace(&mut self.has_fields, true) {
            out.text(",");
            out.newline();
        }
        out.text_parts(&["  ", key, " = "]);
        out.open_nest(4);
        out.text("{");
        contents(out);
        out.text("}");
        out.close();
    }

    fn render(&mut self, key: &str, inlines: &[Inline]) -> Result<()> {
        if inlines.is_empty() {
            return Ok(());
        }
        let plain = plain_len(inlines).filter(|_| !self.options.prefer_ascii);
        if self.options.template.is_some() {
            return self.render_standalone(key, inlines, plain);
        }
        if plain.is_some() {
            self.push_field(key, |out| write_plain(out, inlines));
            return Ok(());
        }
        let doc = weavon_latex::inlines_to_doc(inlines, self.options, self.context)?;
        let contents = doc_to_tape(&doc).unwrap_or_else(|| {
            let mut contents = Tape::default();
            contents.text(&doc.render(None));
            contents
        });
        if !contents.is_empty() {
            self.push_field(key, |out| out.append(&contents));
        }
        Ok(())
    }

    /// Pandoc renders each field as a standalone LaTeX document with the
    /// template, and then joins the words of that text.
    fn render_standalone(
        &mut self,
        key: &str,
        inlines: &[Inline],
        plain: Option<usize>,
    ) -> Result<()> {
        if let (Some(len), Frame::Around(before, after)) = (plain, &*self.frame) {
            let (before, after) = (Rc::clone(before), Rc::clone(after));
            self.charge(before.len() + len + after.len())?;
            self.push_field(key, |out| {
                let start = out.mark();
                write_words(out, &before);
                if out.wrote_since(start) {
                    out.space();
                }
                write_plain(out, inlines);
                if !after.trim().is_empty() {
                    out.space();
                    write_words(out, &after);
                }
            });
            return Ok(());
        }
        let messages = |context: &Context| (context.log().len(), context.diagnostics().len());
        let before = messages(self.context);
        let text = self.latex_document(inlines.to_vec())?;
        self.charge(text.len())?;
        // Each field repeats the messages of the template.
        let silent = messages(self.context) == before;
        if plain.is_some() && matches!(self.frame, Frame::Unknown) {
            *self.frame = if silent {
                self.frame()?
            } else {
                Frame::Changes
            };
        }
        if !text.trim().is_empty() {
            self.push_field(key, |out| write_words(out, &text));
        }
        Ok(())
    }

    fn frame(&mut self) -> Result<Frame> {
        // A pipe or a partial can change the text of the field.
        let source = self.options.template.as_ref().map_or("", Template::source);
        if source.contains(['/', '^']) || source.contains("()") {
            return Ok(Frame::Changes);
        }
        let mark = weavon_core::shared::text_from(FIELD_MARK);
        let text = self.latex_document(vec![Inline::Str(mark)])?;
        Ok(match text.split_once(FIELD_MARK) {
            Some((before, after))
                if !after.contains(FIELD_MARK)
                    && before.chars().next_back().is_none_or(char::is_whitespace)
                    && after.chars().next().is_none_or(char::is_whitespace) =>
            {
                Frame::Around(before.into(), after.into())
            }
            _ => Frame::Changes,
        })
    }

    fn charge(&mut self, len: usize) -> Result<()> {
        *self.template_budget = self
            .template_budget
            .checked_sub(len as u64)
            .ok_or_else(|| crate::app_err("the standalone fields exceed the input size limit"))?;
        Ok(())
    }

    fn latex_document(&mut self, inlines: Vec<Inline>) -> Result<Text> {
        let field = Pandoc {
            meta: Meta::default(),
            blocks: vec![Block::Plain(inlines)],
        };
        Ok(weavon_latex::write_latex(
            &field,
            self.options,
            self.context,
        )?)
    }

    fn dates(&mut self) -> Result<()> {
        if self.latex {
            for &(key, target) in &[
                ("issued", "date"),
                ("event-date", "eventdate"),
                ("accessed", "urldate"),
            ] {
                if let Some(value) = self.map.get(key) {
                    let date = date(value).unwrap_or_default();
                    let mut value = date
                        .parts
                        .iter()
                        .map(|parts| match parts.0.as_slice() {
                            [year, rest @ ..] => {
                                let mut text = if *year == 0 {
                                    "00".into()
                                } else {
                                    weavon_data::i64_str(*year)
                                };
                                for part in rest.iter().take(2) {
                                    text.push('-');
                                    weavon_data::push_i64_padded(&mut text, *part, 2);
                                }
                                text
                            }
                            [] => String::new(),
                        })
                        .collect::<Vec<_>>()
                        .join("/");
                    if date.circa && !value.is_empty() {
                        value.push('~');
                    }
                    if value.is_empty() {
                        self.push_field(target, |_| {});
                    } else {
                        self.render(target, &words(&value))?;
                    }
                }
            }
        } else if let Some(date) = self.map.get("issued").and_then(date)
            && date.parts.len() <= 2
        {
            let years = date
                .parts
                .iter()
                .map(|p| {
                    p.0.first()
                        .map(|year| weavon_data::prefix_i64_padded("", *year, 4))
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>();
            self.text_field("year", &years.join("--"));
            let mut months = Some(Vec::with_capacity(date.parts.len()));
            for p in &date.parts {
                let Some(&month) = p.0.get(1) else {
                    months = None;
                    break;
                };
                let name = usize::try_from(month)
                    .ok()
                    .and_then(|month| month.checked_sub(1))
                    .and_then(|index| MONTHS.get(index));
                if let Some(vec) = &mut months {
                    vec.push(name.map_or_else(|| month.to_string(), |name| (*name).to_owned()));
                }
            }
            if let Some(months) = months {
                self.text_field("month", &months.join("--"));
            }
        }
        Ok(())
    }
}

/// Returns the length of the LaTeX text of inlines that have only words with
/// single spaces between them, and spans that LaTeX puts in braces.
fn plain_len(inlines: &[Inline]) -> Option<usize> {
    let mut after_space = true;
    let mut len = 0;
    for inline in inlines {
        len += match inline {
            Inline::Str(text) if crate::plain_word(text) => text.len(),
            Inline::Space if !after_space => 1,
            Inline::Span(b) if b.0.id.is_empty() && b.0.attributes.is_empty() => {
                let marks = |class: &Text| matches!(class.as_str(), "nocase" | "bibtex-protected");
                if !b.0.classes.iter().all(marks) {
                    return None;
                }
                plain_len(&b.1)? + 2
            }
            _ => return None,
        };
        after_space = matches!(inline, Inline::Space);
    }
    (!after_space || inlines.is_empty()).then_some(len)
}

/// Writes inlines that have a [`plain_len`].
fn write_plain(out: &mut Sink, inlines: &[Inline]) {
    for inline in inlines {
        match inline {
            Inline::Str(text) => out.text_sized(text, text.len()),
            Inline::Span(b) => {
                out.text("{");
                write_plain(out, &b.1);
                out.text("}");
            }
            _ => out.space(),
        }
    }
}

fn write_words(out: &mut Sink, text: &str) {
    for (index, word) in text.split_whitespace().enumerate() {
        if index > 0 {
            out.space();
        }
        out.text(word);
    }
}

fn inlines(value: &MetaValue) -> Cow<'_, [Inline]> {
    let made = match value {
        MetaValue::MetaInlines(parts) => return Cow::Borrowed(parts),
        MetaValue::MetaBlocks(blocks) => {
            let mut out = Vec::new();
            for block in blocks {
                if let Block::Plain(parts) | Block::Para(parts) = block {
                    if !out.is_empty() {
                        out.push(Inline::Space);
                    }
                    out.extend_from_slice(parts);
                }
            }
            out
        }
        MetaValue::MetaString(text) => words(text),
        MetaValue::MetaBool(_) | MetaValue::MetaMap(_) | MetaValue::MetaList(_) => Vec::new(),
    };
    Cow::Owned(made)
}

fn protect_title(parts: &mut [Inline], first: &mut bool) {
    for item in parts {
        match item {
            Inline::Str(text) if !text.is_empty() => {
                if !*first && text.chars().any(char::is_uppercase) {
                    let inner = Inline::Str(std::mem::take(text));
                    *item = Inline::span(protected_attr(), vec![inner]);
                }
                *first = false;
            }
            Inline::Span(b) if b.0.is_empty() || b.0.has_class("nocase") => {
                let (_, items) = &mut **b;
                protect_title(items, &mut false);
                *first = false;
            }
            Inline::Span(_) | Inline::SmallCaps(_) | Inline::Math(_, _) => *first = false,
            Inline::Emph(items)
            | Inline::Strong(items)
            | Inline::Quoted(_, items)
            | Inline::Underline(items)
            | Inline::Strikeout(items) => protect_title(items, first),
            Inline::Link(b) => {
                let (_, items, _) = &mut **b;
                protect_title(items, first)
            }
            _ => {}
        }
    }
}

fn protected_attr() -> Attr {
    Attr::new(
        "",
        vec![
            weavon_core::shared::text_from("nocase"),
            weavon_core::shared::text_from("bibtex-protected"),
        ],
        Vec::new(),
    )
}

fn render_names(value: &MetaValue) -> Vec<Inline> {
    let items = match value {
        MetaValue::MetaList(items) => items.as_slice(),
        item => std::slice::from_ref(item),
    };
    let mut out = Vec::new();
    for item in items {
        let parts = if let MetaValue::MetaMap(map) = item {
            let get = |key| map.get(key).map(stringify_meta).filter(|v| !v.is_empty());
            if let Some(literal) = get("literal") {
                literal_name(&literal)
            } else {
                let last = ["non-dropping-particle", "family", "suffix"]
                    .into_iter()
                    .filter_map(get)
                    .collect::<Vec<_>>()
                    .join(" ");
                let first = ["given", "dropping-particle"]
                    .into_iter()
                    .filter_map(get)
                    .collect::<Vec<_>>()
                    .join(" ");
                words(&if first.is_empty() {
                    last
                } else {
                    weavon_data::concat3(&last, ", ", &first)
                })
            }
        } else {
            literal_name(&stringify_meta(item))
        };
        if !parts.is_empty() {
            if !out.is_empty() {
                out.extend([
                    Inline::Space,
                    Inline::Str(weavon_core::shared::text_from("and")),
                    Inline::Space,
                ]);
            }
            out.extend(parts);
        }
    }
    out
}

fn literal_name(text: &str) -> Vec<Inline> {
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Inline::span(Attr::default(), words(text))]
    }
}

fn date(value: &MetaValue) -> Option<Date> {
    match value {
        MetaValue::MetaMap(map) => {
            if let Some(raw) = map.get("raw") {
                return raw_date_edtf(&stringify_meta(raw));
            }
            let parts = if let Some(MetaValue::MetaList(dates)) = map.get("date-parts") {
                dates
                    .iter()
                    .filter_map(|date| {
                        let MetaValue::MetaList(parts) = date else {
                            return None;
                        };
                        Some(DateParts(
                            parts
                                .iter()
                                .take(3)
                                .map(|p| weavon_data::parse_i64(&stringify_meta(p)).unwrap_or(0))
                                .collect(),
                        ))
                    })
                    .collect()
            } else {
                date_parts(map).into_iter().collect()
            };
            let circa = map
                .get("circa")
                .is_some_and(|b| stringify_meta(b) == "true");
            Some(Date {
                parts,
                circa,
                ..Date::default()
            })
        }
        MetaValue::MetaList(dates) => {
            let parts = dates
                .iter()
                .filter_map(|value| {
                    let MetaValue::MetaMap(map) = value else {
                        return None;
                    };
                    date_parts(map)
                })
                .collect();
            Some(Date {
                parts,
                ..Date::default()
            })
        }
        _ => raw_date_edtf(&stringify_meta(value)),
    }
}

fn date_parts(map: &Fields) -> Option<DateParts> {
    let get = |key| {
        map.get(key)
            .and_then(|value| weavon_data::parse_i64(&stringify_meta(value)))
    };
    let year = get("year")?;
    let mut parts = vec![year];
    if let Some(month) = get("month").or_else(|| get("season")?.checked_add(20)) {
        parts.push(month);
        if let Some(day) = get("day") {
            parts.push(day);
        }
    }
    Some(DateParts(parts))
}
