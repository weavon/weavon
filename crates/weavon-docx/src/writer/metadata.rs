use std::cell::RefCell;
use weavon_ast::slicing::CellExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

use crate::Result;
use weavon_ast::{Block, Inline, Meta, MetaValue, Pandoc};
use weavon_core::shared::civil_date;
use weavon_core::shared::meta_context::meta_to_context;
use weavon_core::shared::stringify_meta;
use weavon_core::{Context, Error, Term};
use weavon_layout::{Doc, literal};
use weavon_templates::{Context as TemplateContext, Template, Val};

use super::Renderer;
use super::blocks::Flow;
use super::inlines::Run;
use super::styles::Kind;
use super::xml::{Arg, Budget, Xml, size_error};

impl Renderer<'_> {
    pub(super) fn document(&mut self, doc: &Pandoc, section: &str) -> Result<String> {
        let max_depth = self.context.limits.max_nesting_depth;
        let lang = doc.meta.0.get("lang").map(stringify_meta);
        let bidi = doc
            .meta
            .0
            .get("dir")
            .is_some_and(|value| stringify_meta(value) == "rtl");
        let run = Run::default()
            .with_language(lang.as_deref())
            .with_inherited_rtl(bidi)
            .with_native_lang(self.native);
        let flow = Flow {
            run,
            bidi,
            ..Flow::default()
        };
        let mut body = self.budget.lines();
        self.blocks(&mut body, &doc.blocks, flow, 0)?;
        let abstract_meta = doc.meta.0.get("abstract");
        let skip_abstract = self.options.variables.0.contains_key("abstract")
            || matches!(
                abstract_meta,
                Some(MetaValue::MetaList(_) | MetaValue::MetaMap(_) | MetaValue::MetaBool(_))
            );
        let filtered_meta = skip_abstract.then(|| {
            let mut meta = doc.meta.clone();
            meta.0.remove("abstract");
            meta
        });
        let meta_for_context = filtered_meta.as_ref().unwrap_or(&doc.meta);
        let context_abstract = meta_for_context.0.get("abstract");
        let options = self.options;
        let renderer = RefCell::new(&mut *self);
        let mut fields = meta_to_context(
            meta_for_context,
            &options.variables,
            max_depth,
            &mut |blocks: &[Block]| {
                let mut renderer = renderer.write_ref();
                let is_abstract = matches!(context_abstract, Some(MetaValue::MetaBlocks(value)) if std::ptr::eq(value.as_slice(), blocks));
                let is_title = ["title", "subtitle", "author", "date"].iter().any(|name| {
                    matches!(meta_for_context.0.get(name), Some(MetaValue::MetaBlocks(value)) if std::ptr::eq(value.as_slice(), blocks))
                });
                let mut out;
                if is_title && let [Block::Plain(inlines) | Block::Para(inlines)] = blocks {
                    out = renderer.budget.xml();
                    renderer.inlines(&mut out, inlines, run, 0)?;
                } else {
                    out = renderer.budget.lines();
                    renderer.blocks(
                        &mut out,
                        blocks,
                        Flow {
                            style: is_abstract.then_some("Abstract"),
                            ..flow
                        },
                        0,
                    )?;
                }
                Ok(literal(out.into_string()?))
            },
            &mut |inlines| {
                let mut renderer = renderer.write_ref();
                let mut out = renderer.budget.xml();
                renderer.inlines(&mut out, inlines, run, 0)?;
                Ok(literal(out.into_string()?))
            },
        )?;
        self.abstract_fields(&mut fields, doc, flow)?;
        let title_style_ids = self.title_style_ids(&mut fields)?;
        self.contents_fields(&mut fields, doc, flow)?;
        let body_xml = body.into_string()?;
        fields.insert(
            "body",
            Val::Simple(literal_with_deadline(&body_xml, self.context)?),
        );
        fields.insert("sectpr", Val::text(section));
        self.context.check_deadline()?;
        let mut rendered = self.render_template(&fields)?;
        if self.native && bidi {
            let abstract_title = match fields.get("abstract-title") {
                Some(Val::Simple(doc)) => Some(doc.render(None)),
                _ => None,
            };
            rendered = inject_bidi_on_title_block(
                &rendered,
                &title_style_ids,
                abstract_title.as_deref(),
                &body_xml,
            );
        }
        self.budget.charge(rendered.len())?;
        Ok(rendered)
    }

    fn abstract_fields(
        &mut self,
        fields: &mut TemplateContext,
        doc: &Pandoc,
        flow: Flow<'_>,
    ) -> Result<()> {
        let first = self.first;
        if !self.options.variables.0.contains_key("abstract") {
            match doc.meta.0.get("abstract") {
                Some(MetaValue::MetaInlines(_) | MetaValue::MetaString(_)) => {
                    if let Some(Val::Simple(value)) = fields.0.remove("abstract") {
                        let mut abstract_xml = self.budget.xml();
                        self.open_paragraph(&mut abstract_xml, &mut { flow }, Some("Abstract"));
                        abstract_xml.raw(
                            &value
                                .render_limited(self.budget.remaining())
                                .ok_or_else(size_error)?,
                        );
                        abstract_xml.raw("</w:p>");
                        fields.insert("abstract", Val::text(abstract_xml.into_string()?));
                    }
                }
                Some(MetaValue::MetaBlocks(_)) | None => {}
                Some(MetaValue::MetaList(items)) if self.native => {
                    fields.0.remove("abstract");
                    let mut abstract_xml = self.budget.lines();
                    self.render_abstract_list(&mut abstract_xml, items, flow, 0)?;
                    let xml = abstract_xml.into_string()?;
                    if !xml.is_empty() {
                        fields.insert("abstract", Val::text(xml));
                    }
                }
                Some(_) => {
                    fields.0.remove("abstract");
                }
            }
        }
        self.first = first;
        if !self.options.variables.0.contains_key("abstract-title") {
            let label = doc
                .meta
                .0
                .get("abstract-title")
                .map_or_else(|| self.context.term(Term::Abstract), stringify_meta);
            let mut encoded = self.budget.xml();
            encoded.escaped(&label);
            fields.insert("abstract-title", Val::text(encoded.into_string()?));
        }
        Ok(())
    }

    fn render_abstract_list(
        &mut self,
        out: &mut Xml,
        items: &[MetaValue],
        flow: Flow<'_>,
        depth: usize,
    ) -> Result<()> {
        self.depth(depth)?;
        for item in items {
            match item {
                MetaValue::MetaBlocks(blocks) => {
                    self.blocks(
                        out,
                        blocks,
                        Flow {
                            style: Some("Abstract"),
                            ..flow
                        },
                        depth + 1,
                    )?;
                }
                MetaValue::MetaInlines(inlines) => {
                    self.open_paragraph(out, &mut { flow }, Some("Abstract"));
                    self.inlines(out, inlines, flow.run, depth + 1)?;
                    out.raw("</w:p>");
                }
                MetaValue::MetaString(text) => {
                    self.open_paragraph(out, &mut { flow }, Some("Abstract"));
                    self.inlines(out, &[Inline::Str(text.clone())], flow.run, depth + 1)?;
                    out.raw("</w:p>");
                }
                MetaValue::MetaList(nested) => {
                    self.render_abstract_list(out, nested, flow, depth + 1)?;
                }
                MetaValue::MetaMap(_) | MetaValue::MetaBool(_) => {}
            }
        }
        Ok(())
    }

    fn title_style_ids(&mut self, fields: &mut TemplateContext) -> Result<Vec<String>> {
        let mut title_style_ids = Vec::with_capacity(5);
        for (field, name) in [
            ("title", "Title"),
            ("subtitle", "Subtitle"),
            ("author", "Author"),
            ("date", "Date"),
            ("abstract-title", "AbstractTitle"),
        ] {
            let mut id = self.budget.xml();
            id.escaped(self.styles.id(Kind::Paragraph, name));
            let style_id = id.into_string()?;
            title_style_ids.push(style_id.clone());
            fields.insert(
                weavon_data::concat2(field, "-style-id"),
                Val::text(style_id),
            );
        }
        Ok(title_style_ids)
    }

    fn contents_fields(
        &mut self,
        fields: &mut TemplateContext,
        doc: &Pandoc,
        flow: Flow<'_>,
    ) -> Result<()> {
        let toc = self.options.table_of_contents || meta_truthy(&doc.meta, "toc");
        if toc {
            let gallery = "Table of Contents";
            let value = doc.meta.0.get("toc-title");
            let default_title = [Inline::Str(match value {
                Some(MetaValue::MetaString(text)) => text.clone(),
                _ => text_from(gallery),
            })];
            let title = match value {
                Some(MetaValue::MetaString(text)) if text.is_empty() => &[][..],
                Some(MetaValue::MetaInlines(inlines)) if !inlines.is_empty() => inlines,
                Some(MetaValue::MetaBlocks(blocks)) => match blocks.as_slice() {
                    [Block::Plain(inlines) | Block::Para(inlines)] => inlines,
                    _ => &default_title[..],
                },
                _ => &default_title[..],
            };
            let instruction =
                weavon_data::wrap_i64(r#"TOC \o "1-"#, self.options.toc_depth, r#"" \h \z \u"#);
            fields.insert(
                "toc",
                Val::text(self.contents(title, gallery, &instruction, flow)?),
            );
        } else {
            fields.0.remove("toc");
        }
        for (enabled, field, term, gallery, style) in [
            (
                self.options.list_of_figures || meta_truthy(&doc.meta, "lof"),
                "lof",
                "ListOfFigures",
                "List of Figures",
                "Image Caption",
            ),
            (
                self.options.list_of_tables || meta_truthy(&doc.meta, "lot"),
                "lot",
                "ListOfTables",
                "List of Tables",
                "Table Caption",
            ),
        ] {
            if enabled {
                self.context.load_pending_translations();
                let title = self
                    .context
                    .state
                    .translations
                    .as_ref()
                    .and_then(|translations| translations.get(term))
                    .cloned()
                    .unwrap_or_else(|| text_from(gallery));
                let instruction = weavon_data::concat3(r#"TOC \h \z \t ""#, style, r#"" \c"#);
                fields.insert(
                    field,
                    Val::text(self.contents(&[Inline::Str(title)], gallery, &instruction, flow)?),
                );
            } else {
                fields.0.remove(field);
            }
        }
        Ok(())
    }

    fn render_template(&mut self, fields: &TemplateContext) -> Result<String> {
        let fallback;
        let template = if let Some(template) = &self.options.template {
            template
        } else {
            let source = weavon_data::default_template("docx").ok_or_else(|| {
                Error::Template(crate::cold::get(crate::cold::ERR_MISSING_TEMPLATE).into_text())
            })?;
            fallback = Template::compile("default.openxml", source, 128, &mut |path| {
                Err::<String, _>(Error::Template(
                    weavon_ast::join_text!("The template partial ", path, " is missing.")
                        .into_text(),
                ))
            })
            .map_err(|error| Error::Template(error.to_string().into_text()))?;
            &fallback
        };
        let limit = self
            .budget
            .remaining()
            .min(usize::try_from(self.context.limits.max_output_size).unwrap_or(usize::MAX));
        let work_limit = limit.saturating_mul(4);
        self.context
            .render_template_limited(template, fields, None, work_limit, limit)?
            .ok_or_else(size_error)
    }

    fn contents(
        &mut self,
        title: &[Inline],
        gallery: &str,
        instruction: &str,
        mut flow: Flow<'_>,
    ) -> Result<String> {
        let mut out = self.budget.xml();
        out.raw_cold(crate::cold::TOC_OPEN);
        out.escaped(gallery);
        out.raw_cold(crate::cold::TOC_MID);
        self.open_paragraph(&mut out, &mut flow, Some("TOCHeading"));
        self.inlines(&mut out, title, flow.run, 0)?;
        out.raw_cold(crate::cold::TOC_INSTR_OPEN);
        out.escaped(instruction);
        out.raw_cold(crate::cold::TOC_INSTR_CLOSE);
        out.into_string()
    }
}

pub(super) fn meta_truthy(meta: &Meta, key: &str) -> bool {
    match meta.0.get(key) {
        Some(MetaValue::MetaBool(value)) => *value,
        Some(MetaValue::MetaString(value)) => !value.is_empty(),
        Some(MetaValue::MetaInlines(inlines)) => !inlines.is_empty(),
        Some(MetaValue::MetaBlocks(blocks)) => !blocks.is_empty(),
        _ => false,
    }
}

pub(crate) fn core_value(value: &MetaValue, separator: &str) -> String {
    match value {
        MetaValue::MetaList(list) => {
            let mut out = String::new();
            for (index, item) in list.iter().enumerate() {
                if index > 0 {
                    out.push_str(separator);
                }
                out.push_str(&property(item));
            }
            out
        }
        value => property(value),
    }
}

pub(super) fn core(budget: &Budget, meta: &Meta, timestamp: i64) -> Result<String> {
    let mut out = budget.xml();
    out.raw_cold(crate::cold::CORE_OPEN);
    let mut field = |tag: &str, value: Option<&MetaValue>, separator: &str| {
        out.fill("<\0>", &[Arg::Raw(tag)]);
        if let Some(value) = value {
            out.escaped(&core_value(value, separator));
        }
        out.fill("</\0>", &[Arg::Raw(tag)]);
    };
    field("dc:title", meta.0.get("title"), "");
    field("dc:creator", meta.0.get("author"), "; ");
    for (name, value) in &meta.0 {
        let tag = match name.as_str() {
            "category" => "cp:category",
            "description" => "dc:description",
            "lang" => "dc:language",
            "subject" => "dc:subject",
            _ => continue,
        };
        field(tag, Some(value), "");
    }
    field("cp:keywords", meta.0.get("keywords"), ", ");
    let iso = iso_time(timestamp);
    for tag in ["created", "modified"] {
        out.fill_cold(
            crate::cold::CORE_DATE,
            &[Arg::Raw(tag), Arg::Raw(&iso), Arg::Raw(tag)],
        );
    }
    out.raw("</cp:coreProperties>");
    out.into_string()
}

pub(super) fn custom(budget: &Budget, meta: &Meta) -> Result<String> {
    let mut out = budget.xml();
    out.raw_cold(crate::cold::CUSTOM_OPEN);
    let mut fields = meta
        .0
        .iter()
        .filter(|(name, _)| {
            !weavon_ast::is_name!(
                name.as_str(),
                "title" | "author" | "category" | "description" | "lang" | "subject" | "keywords"
            )
        })
        .peekable();
    if fields.peek().is_none() {
        out.raw(" />");
        return out.into_string();
    }
    out.raw(">");
    for (index, (name, value)) in fields.enumerate() {
        out.fill_cold(
            crate::cold::CUSTOM_PROP,
            &[
                Arg::U64((index + 2) as u64),
                Arg::Esc(name),
                Arg::Esc(&property(value)),
            ],
        );
        budget.check()?;
    }
    out.raw("</Properties>");
    out.into_string()
}

fn property(value: &MetaValue) -> String {
    match value {
        MetaValue::MetaBool(true) => "True".into(),
        MetaValue::MetaBool(false) => "False".into(),
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
        _ => (stringify_meta(value)).into_string(),
    }
}

pub(super) fn iso_time(seconds: i64) -> String {
    let (year, month, day) = civil_date(seconds.div_euclid(86_400));
    weavon_data::iso_datetime(year, month, day, seconds.rem_euclid(86_400) as u64)
}

pub(super) const MIN_BODY_PART_BYTES: usize = 1 << 18;

pub(super) fn literal_with_deadline(xml: &str, context: &Context) -> Result<Doc> {
    let mut text = Doc::default();
    let mut rest = xml;
    while !rest.is_empty() {
        context.check_deadline()?;
        let newline = rest
            .bytes()
            .skip(MIN_BODY_PART_BYTES)
            .position(|byte| byte == b'\n');
        let end = newline.map_or(rest.len(), |at| MIN_BODY_PART_BYTES + at + 1);
        let (part, tail) = rest.split_at(end);
        text += literal(part);
        rest = tail;
    }
    Ok(text)
}

fn inject_bidi_on_title_block(
    rendered: &str,
    title_style_ids: &[String],
    abstract_title: Option<&str>,
    body_xml: &str,
) -> String {
    let split_at = if !body_xml.is_empty() {
        rendered.rfind(body_xml).unwrap_or(rendered.len())
    } else {
        rendered.len()
    };
    let (head, tail) = rendered.split_at(split_at);
    let mut updated = head.to_owned();
    for style_id in title_style_ids {
        let needle = weavon_data::concat3("<w:pStyle w:val=\"", style_id, "\" />");
        let mut search_from = 0;
        while let Some(rel) = updated.at(search_from..).find(&needle) {
            let tag_end = search_from + rel + needle.len();
            let Some(ppr_close_rel) = updated.at(tag_end..).find("</w:pPr>") else {
                break;
            };
            let ppr_tail = updated.at(tag_end..tag_end + ppr_close_rel);
            if !ppr_tail.contains("<w:bidi") {
                updated.insert_str(tag_end, "<w:bidi />");
                search_from = tag_end + "<w:bidi />".len();
            } else {
                search_from = tag_end;
            }
        }
    }
    if let Some(abstract_title) = abstract_title {
        let run_needle = weavon_data::concat3(
            r#"<w:r><w:t xml:space="preserve">"#,
            abstract_title,
            "</w:t></w:r>",
        );
        let run_rtl = weavon_data::concat3(
            r#"<w:r><w:rPr><w:rtl /></w:rPr><w:t xml:space="preserve">"#,
            abstract_title,
            "</w:t></w:r>",
        );
        updated = updated.replacen(&run_needle, &run_rtl, 1);
    }
    updated.push_str(tail);
    updated
}
