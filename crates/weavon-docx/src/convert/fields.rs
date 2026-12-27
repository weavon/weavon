use std::sync::Arc;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

use crate::Result;
use weavon_ast::json::{JsonWriter, parse_value};
use weavon_ast::{Attr, Citation, Inline, MetaValue, OrderedMap, Text};
use weavon_core::Error;

use super::Converter;
use super::formatting::tokenize_text_preserving_edges;
use super::join::Parts;
use super::runs::{LinkCoalesce, RawInline, strip_hyperlink_underline};
use crate::csl;

pub(super) fn has_any_field(items: &[RawInline]) -> bool {
    items.iter().any(|item| match item {
        RawInline::FldBegin
        | RawInline::FldSeparate
        | RawInline::FldEnd
        | RawInline::FldInstr(_) => true,
        RawInline::Tracked { items, .. }
        | RawInline::Link { items, .. }
        | RawInline::Dir { items, .. }
        | RawInline::Group(items) => has_any_field(items),
        _ => false,
    })
}

pub(super) fn has_whole_fields(items: &[RawInline]) -> bool {
    let mut open = 0usize;
    for item in items {
        match item {
            RawInline::FldBegin => open += 1,
            RawInline::FldSeparate | RawInline::FldInstr(_) if open == 0 => return false,
            RawInline::FldEnd => match open.checked_sub(1) {
                Some(left) => open = left,
                None => return false,
            },
            _ => {}
        }
    }
    open == 0
}

#[cold]
#[inline(never)]
fn field_depth_error(max_depth: usize) -> weavon_core::error::BoxError {
    Error::Parse(
        weavon_data::wrap_u64(
            crate::cold::get(crate::cold::ERR_FIELD_DEPTH),
            max_depth as u64,
            " levels",
        )
        .into_text(),
    )
    .into()
}

impl<'a, 'b> Converter<'a, 'b> {
    pub(super) fn resolve_fields(
        &mut self,
        items: Vec<RawInline>,
    ) -> Result<(Vec<RawInline>, SeqInfo)> {
        let mut seq = SeqInfo::default();
        if !has_any_field(&items) {
            return Ok((items, seq));
        }
        let resolved = self.resolve_fields_inner(items, &mut seq, 0)?;
        Ok((resolved, seq))
    }

    fn resolve_fields_inner(
        &mut self,
        items: Vec<RawInline>,
        seq: &mut SeqInfo,
        field_depth: usize,
    ) -> Result<Vec<RawInline>> {
        let max_depth = self.context.limits.max_nesting_depth;
        if field_depth > max_depth {
            return Err(field_depth_error(max_depth));
        }
        let mut out: Vec<RawInline> = Vec::with_capacity(items.len());
        let mut stack: Vec<ActiveFieldSlot> = Vec::new();
        let native = self.context.compat_mode().is_native();

        for item in items {
            match item {
                RawInline::FldBegin => {
                    if field_depth + stack.len() >= max_depth {
                        return Err(field_depth_error(max_depth));
                    }
                    stack.push(ActiveFieldSlot {
                        instr: String::new(),
                        in_result: false,
                        result: Vec::new(),
                        too_large: false,
                    });
                }
                RawInline::FldSeparate => {
                    if let Some(top) = stack.last_mut() {
                        top.in_result = true;
                    }
                }
                RawInline::FldInstr(text) => {
                    // Native mode keeps no instruction larger than the
                    // largest citation instruction, so that a very large
                    // field cannot use much memory. Such a field keeps its
                    // result.
                    if let Some(top) = stack.last_mut()
                        && !top.in_result
                        && !top.too_large
                    {
                        if native
                            && top.instr.len().saturating_add(text.len())
                                > csl::MAX_INSTRUCTION_BYTES
                        {
                            top.too_large = true;
                        } else {
                            top.instr.push_str(&text);
                        }
                    }
                }
                RawInline::FldEnd => {
                    if let Some(field) = stack.pop() {
                        let names_link = names_link(&field.instr);
                        let produced = if field.too_large {
                            field.result
                        } else {
                            self.finish_field(field.instr, field.result, seq)?
                        };
                        let is_link =
                            names_link && matches!(produced[..], [RawInline::Link { .. }]);
                        let produced = if native || is_link {
                            produced
                        } else {
                            vec![RawInline::Group(produced)]
                        };
                        if let Some(parent) = stack.last_mut() {
                            if parent.in_result {
                                parent.result.extend(produced);
                            }
                        } else {
                            out.extend(produced);
                        }
                    } else {
                        // Closing a field that started in an earlier paragraph (e.g. ZOTERO_BIBL).
                        seq.is_bibl_end = true;
                    }
                }
                RawInline::Tracked { class, info, items } => {
                    let inner =
                        self.resolve_fields_inner(items, seq, field_depth + stack.len() + 1)?;
                    let wrapped = RawInline::Tracked {
                        class,
                        info,
                        items: inner,
                    };
                    push_field_item(&mut stack, &mut out, wrapped);
                }
                RawInline::Group(items) => {
                    let inner =
                        self.resolve_fields_inner(items, seq, field_depth + stack.len() + 1)?;
                    push_field_item(&mut stack, &mut out, RawInline::Group(inner));
                }
                RawInline::Link {
                    target,
                    title,
                    items,
                    ..
                } => {
                    let inner =
                        self.resolve_fields_inner(items, seq, field_depth + stack.len() + 1)?;
                    let wrapped = RawInline::Link {
                        target,
                        title,
                        items: inner,
                        coalesce: LinkCoalesce::Off,
                    };
                    push_field_item(&mut stack, &mut out, wrapped);
                }
                RawInline::Dir { dir, items } => {
                    let inner =
                        self.resolve_fields_inner(items, seq, field_depth + stack.len() + 1)?;
                    push_field_item(&mut stack, &mut out, RawInline::Dir { dir, items: inner });
                }
                other => {
                    push_field_item(&mut stack, &mut out, other);
                }
            }
        }
        for field in stack {
            let upper = field.instr.trim().to_ascii_uppercase();
            if self.citations_enabled()
                && (upper.starts_with("ADDIN ZOTERO_BIBL")
                    || upper.starts_with("ADDIN MENDELEY BIBLIOGRAPHY")
                    || upper.contains("CSL_BIBLIOGRAPHY"))
            {
                seq.is_bibl_start = true;
            } else {
                out.extend(field.result);
            }
        }
        Ok(out)
    }

    fn finish_field(
        &mut self,
        instr: String,
        mut result: Vec<RawInline>,
        seq: &mut SeqInfo,
    ) -> Result<Vec<RawInline>> {
        let trimmed = instr.trim();
        let upper = trimmed.to_ascii_uppercase();
        let native = self.context.compat_mode().is_native();

        // Native mode keeps each `REF`, `PAGEREF` and `SEQ` field as a
        // `word-field` span with its instruction, so that the DOCX writer
        // can write the live field again.
        if (self.shadow.is_some() || native)
            && matches!(
                upper.split_whitespace().next(),
                Some("SEQ" | "REF" | "PAGEREF")
            )
        {
            seq.has_any |= upper.starts_with("SEQ ");
            let mut display = if let Some(anchor) = parse_ref_instr(trimmed)
                && !upper.starts_with("SEQ ")
            {
                self.has_hash_links = true;
                vec![RawInline::Link {
                    target: weavon_data::concat2("#", &anchor).into_text(),
                    title: Text::default(),
                    items: result,
                    coalesce: LinkCoalesce::Off,
                }]
            } else {
                result
            };
            let content = self.render_raw_inlines(&mut display)?;
            return Ok(vec![self.preserve_field(trimmed, content, false)]);
        }

        if upper.starts_with("SEQ ") {
            seq.has_any = true;
            return Ok(result);
        }

        if upper.starts_with("XE ") {
            let args = split_field_args(trimmed.at(3..).trim());
            if let Some(entry) = args.first() {
                return Ok(vec![RawInline::Inline(Inline::span(
                    Attr::new(
                        "",
                        vec!["indexref".into_text()],
                        vec![("entry".into_text(), entry.clone())],
                    ),
                    Vec::new(),
                ))]);
            }
            return Ok(Vec::new());
        }

        if upper.starts_with("HYPERLINK ") {
            if let Some((target, title)) = parse_hyperlink_instr(trimmed) {
                if target.starts_with('#') {
                    self.has_hash_links = true;
                }
                let stripped = strip_hyperlink_underline(result);
                return Ok(vec![RawInline::Link {
                    target,
                    title,
                    items: stripped,
                    coalesce: LinkCoalesce::Off,
                }]);
            }
            return Ok(result);
        }

        if (upper.starts_with("PAGEREF ") || upper.starts_with("REF "))
            && let Some(anchor) = parse_ref_instr(trimmed)
        {
            self.has_hash_links = true;
            let mut target = Text::default();
            target.push('#');
            target.push_str(&anchor);
            return Ok(vec![RawInline::Link {
                target,
                title: Text::default(),
                items: result,
                coalesce: LinkCoalesce::Off,
            }]);
        }

        // Native mode reads Zotero and Mendeley citations also without the
        // `citations` extension, with the rules of `csl::Rules::Native`.
        let rules = if native {
            csl::Rules::Native
        } else {
            csl::Rules::Pandoc
        };
        if upper.starts_with("ADDIN ") {
            if self.citations_enabled()
                && (upper.starts_with("ADDIN ZOTERO_BIBL")
                    || upper.starts_with("ADDIN MENDELEY BIBLIOGRAPHY")
                    || upper.contains("CSL_BIBLIOGRAPHY"))
            {
                return Ok(Vec::new());
            }
            if (self.citations_enabled() || native || self.shadow.is_some())
                && let Some(cite) = self.parse_csl_citation(trimmed, &mut result, rules)?
            {
                return Ok(vec![if self.shadow.is_some() {
                    self.preserve_field(trimmed, cite, true)
                } else {
                    RawInline::Joined(cite)
                }]);
            }
        }

        Ok(result)
    }

    fn preserve_field(&mut self, instruction: &str, content: Parts, zotero: bool) -> RawInline {
        let joiner = self.joiner();
        let Some(shadow) = &mut self.shadow else {
            let attr = Attr::new(
                "",
                vec!["word-field".into_text()],
                vec![("instruction".into_text(), instruction.into_text())],
            );
            return RawInline::Joined(joiner.wrap(Inline::span(attr, Vec::new()), content));
        };
        let (prefix, count) = if zotero {
            ("zotero", shadow.citation_count())
        } else {
            ("field", shadow.live_field_count())
        };
        let key = weavon_ast::join_text!(prefix, "-", count + 1);
        let field = key.as_str().into_text();
        if zotero {
            shadow.insert_citation(field, Arc::from(instruction));
        } else {
            shadow.insert_live_field(field, Arc::from(instruction));
        }
        let attr = crate::shadow::field_attr(&key, instruction);
        RawInline::Joined(joiner.wrap(Inline::span(attr, Vec::new()), content))
    }

    /// Parses a Zotero or Mendeley citation field into a `Cite` with the
    /// visible field result as its content. Returns `None`, so that the
    /// result stays as plain text, when the field is not a citation or its
    /// JSON is not valid.
    fn parse_csl_citation(
        &mut self,
        instr: &str,
        result: &mut Vec<RawInline>,
        rules: csl::Rules,
    ) -> Result<Option<Parts>> {
        let max_depth = self.context.limits.max_nesting_depth;
        let Some(items) = csl::parse(instr, max_depth, rules) else {
            return Ok(None);
        };
        let mut citations = Vec::with_capacity(items.len());
        for item in items {
            if let Some(data) = &item.item_data {
                self.add_reference(&item.id, data, &item.uris);
            } else if matches!(rules, csl::Rules::Native)
                && item.uris.iter().any(|uri| !uri.starts_with(csl::LOCAL_URI))
            {
                self.add_uris_only_reference(&item.id, &item.uris);
            }
            let prefix = item
                .prefix
                .as_deref()
                .map(tokenize_text_preserving_edges)
                .unwrap_or_default();
            let suffix = match rules {
                csl::Rules::Pandoc => pandoc_suffix(&item),
                csl::Rules::Native => native_suffix(&item),
            };
            citations.push(Citation {
                id: item.id,
                prefix,
                suffix,
                mode: item.mode,
                note_num: 0,
                hash: 0,
            });
        }
        let display = self.render_raw_inlines(result)?;
        let cite = Inline::cite(citations, Vec::new());
        Ok(Some(self.joiner().wrap(cite, display)))
    }

    /// Adds the `itemData` reference of a citation item to the `references`
    /// metadata. Pandoc keys each reference by the `id` of the item. The
    /// Zotero `uris` of the item (native mode only) go in the reference, so
    /// that the DOCX writer can write them again.
    fn add_reference(&mut self, id: &str, data: &str, uris: &[String]) {
        let max_depth = self.context.limits.max_nesting_depth;
        let Ok(tape) = parse_value(data, max_depth) else {
            return;
        };
        let mut writer = JsonWriter::new();
        writer.array(|w| {
            w.item(|w| {
                w.object(|w| {
                    w.field_str("id", id);
                    for (key, value) in tape.root().entries() {
                        if key != "id" {
                            w.field(key, |w| {
                                w.value(value);
                            });
                        }
                    }
                });
            });
        });
        if let Ok(refs) =
            weavon_citeproc::csljson::read_references(&writer.into_string(), max_depth)
        {
            for r in refs {
                let mut meta = weavon_citeproc::csljson::reference_to_meta(&r);
                if let MetaValue::MetaMap(map) = &mut meta
                    && !uris.is_empty()
                {
                    map.insert(
                        csl::URIS_KEY.into_text(),
                        MetaValue::MetaList(
                            uris.iter()
                                .map(|uri| MetaValue::MetaString(uri.as_str().into_text()))
                                .collect(),
                        ),
                    );
                }
                let id = text_from(&r.id);
                if let Some(&slot) = self.reference_index.get(id.as_str()) {
                    if let Some((_, existing)) = self.references.get_mut(slot) {
                        *existing = meta;
                    }
                } else {
                    let slot = self.references.len();
                    self.reference_index.insert(id.clone(), slot);
                    self.references.push((id, meta));
                }
            }
        }
    }

    /// Preserves a citation item's Zotero `uris` in native mode even when
    /// `itemData` is absent, so live re-export keeps the original Zotero URI.
    fn add_uris_only_reference(&mut self, id: &str, uris: &[String]) {
        if self.reference_index.contains_key(id) {
            return;
        }
        let mut map = OrderedMap::new();
        map.insert("id".into_text(), MetaValue::MetaString(id.into_text()));
        map.insert(
            csl::URIS_KEY.into_text(),
            MetaValue::MetaList(
                uris.iter()
                    .map(|uri| MetaValue::MetaString(uri.as_str().into_text()))
                    .collect(),
            ),
        );
        let key = text_from(id);
        let slot = self.references.len();
        self.reference_index.insert(key.clone(), slot);
        self.references.push((key, MetaValue::MetaMap(map)));
    }
}

/// The suffix of a citation item as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> makes it: a comma, the
/// label, the locator and a space before the `suffix` text, for example
/// `, page 42 ` for the locator `42` with the label `page`.
fn pandoc_suffix(item: &csl::Item) -> Vec<Inline> {
    let mut text = String::new();
    if let Some(locator) = &item.locator {
        text.push_str(", ");
        if let Some(label) = &item.label {
            text.push_str(label);
            text.push(' ');
        }
        text.push_str(locator);
        text.push(' ');
    }
    if let Some(suffix) = &item.suffix {
        text.push_str(suffix);
    }
    tokenize_text_preserving_edges(&text)
}

/// The suffix of a citation item in native mode: the locator with the short
/// label that Pandoc Markdown uses, then the `suffix` text as it is. For
/// example, the locator `42-45` with the label `page` and the suffix
/// `, and more` give `, pp. 42-45, and more`. The DOCX writer splits this
/// text into the same values again.
fn native_suffix(item: &csl::Item) -> Vec<Inline> {
    let mut text = String::new();
    if let Some(locator) = item
        .locator
        .as_deref()
        .filter(|locator| !locator.is_empty())
    {
        text.push_str(", ");
        if let Some(label) = item.label.as_deref().filter(|label| !label.is_empty()) {
            text.push_str(csl::short_label(label, locator));
            text.push(' ');
        }
        text.push_str(locator);
    }
    if let Some(suffix) = &item.suffix {
        text.push_str(suffix);
    }
    tokenize_text_preserving_edges(&text)
}

#[derive(Default)]
pub(super) struct SeqInfo {
    pub(super) has_any: bool,
    pub(super) is_bibl_start: bool,
    pub(super) is_bibl_end: bool,
}

struct ActiveFieldSlot {
    instr: String,
    in_result: bool,
    result: Vec<RawInline>,
    /// Native mode: the instruction is larger than
    /// [`csl::MAX_INSTRUCTION_BYTES`], so `instr` has only its start.
    too_large: bool,
}

fn push_field_item(stack: &mut [ActiveFieldSlot], out: &mut Vec<RawInline>, item: RawInline) {
    if let Some(top) = stack.last_mut() {
        if top.in_result {
            top.result.push(item);
        }
    } else {
        out.push(item);
    }
}

/// Returns `true` for the field of a caption label: `SEQ Table` or
/// `SEQ Figure`. Pandoc keeps the label of another sequence, for example
/// `SEQ Figur`.
pub(super) fn is_caption_label(instr: &str) -> bool {
    let mut words = instr.split_whitespace();
    words
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("SEQ"))
        && matches!(words.next(), Some("Table" | "Figure"))
}

fn names_link(instr: &str) -> bool {
    let name = instr.split_whitespace().next().unwrap_or_default();
    let links = ["HYPERLINK", "REF", "PAGEREF"];
    links.iter().any(|link| name.eq_ignore_ascii_case(link))
}

fn parse_hyperlink_instr(instr: &str) -> Option<(Text, Text)> {
    let rest = instr.trim().at(9..).trim();
    let tokens = split_field_args(rest);
    let mut url: Option<Text> = None;
    let mut anchor: Option<Text> = None;
    let mut tooltip: Option<Text> = None;
    let mut i = 0usize;
    while i < tokens.len() {
        match tokens[i].as_str() {
            "\\l" => {
                if let Some(a) = tokens.get(i + 1) {
                    anchor = Some(a.clone());
                    i += 2;
                    continue;
                }
            }
            "\\o" => {
                if let Some(t) = tokens.get(i + 1) {
                    tooltip = Some(t.clone());
                    i += 2;
                    continue;
                }
            }
            s if s.starts_with('\\') => {
                i += 1;
                continue;
            }
            other => {
                if url.is_none() {
                    url = Some(text_from(other));
                }
            }
        }
        i += 1;
    }
    let target = match (url, anchor) {
        (Some(mut u), Some(a)) => {
            u.push('#');
            u.push_str(&a);
            u
        }
        (Some(u), None) => u,
        (None, Some(a)) => {
            let mut out = Text::default();
            out.push('#');
            out.push_str(&a);
            out
        }
        (None, None) => return None,
    };
    Some((target, tooltip.unwrap_or_default()))
}

fn parse_ref_instr(instr: &str) -> Option<Text> {
    let rest = instr.split_once(char::is_whitespace)?.1.trim();
    let tokens = split_field_args(rest);
    // Only emit a Link when the `\h` (create hyperlink) switch is present.
    if !tokens.iter().any(|t| t == "\\h") {
        return None;
    }
    tokens
        .into_iter()
        .find(|t| !t.is_empty() && !t.starts_with('\\'))
}

fn split_field_args(s: &str) -> Vec<Text> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&ch) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if ch == '"' {
            chars.next();
            let mut arg = Text::default();
            while let Some(c) = chars.next() {
                if c == '"' {
                    break;
                }
                if c == '\\'
                    && let Some(&next) = chars.peek()
                    && (next == '"' || next == '\\')
                {
                    arg.push(next);
                    chars.next();
                    continue;
                }
                arg.push(c);
            }
            out.push(arg);
        } else {
            let mut arg = Text::default();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                arg.push(c);
                chars.next();
            }
            out.push(arg);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use weavon_archive::zip::ArchiveWriter;
    use weavon_ast::MetaValue;
    use weavon_core::{CompatMode, Context, Extension, Reader, ReaderOptions};

    #[test]
    fn zotero_references_sort_by_id_overwrite_duplicates_and_keep_uris_only() {
        let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
        let cite = |json: &str| {
            format!(
                concat!(
                    r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
                    r#"<w:r><w:instrText xml:space="preserve"> ADDIN ZOTERO_ITEM CSL_CITATION {json} </w:instrText></w:r>"#,
                    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                    r#"<w:r><w:t>x</w:t></w:r>"#,
                    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
                ),
                json = json
            )
        };
        let body = [
            cite(
                r#"{"citationItems":[{"id":"k2","itemData":{"id":"k2","type":"book","title":"First"}}]}"#,
            ),
            cite(
                r#"{"citationItems":[{"id":"k1","uris":["http://zotero.org/items/k1"]}]}"#,
            ),
            cite(
                r#"{"citationItems":[{"id":"k2","itemData":{"id":"k2","type":"book","title":"Updated"}}]}"#,
            ),
            cite(
                r#"{"citationItems":[{"id":"k2","uris":["http://zotero.org/items/ignored"]}]}"#,
            ),
        ]
        .concat();
        let mut zip = ArchiveWriter::new();
        zip.write_deflated(
            "[Content_Types].xml",
            br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        )
        .unwrap();
        zip.write_deflated(
            "_rels/.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        )
        .unwrap();
        zip.write_deflated(
            "word/document.xml",
            format!(
                r#"<?xml version="1.0"?><w:document {ns}><w:body>{body}</w:body></w:document>"#
            )
            .as_bytes(),
        )
        .unwrap();
        let bytes = zip.finish().unwrap();

        let mut opts = ReaderOptions::default();
        opts.extensions.enable(Extension::Citations);
        let mut ctx = Context::pure().with_compat(CompatMode::Native);
        let Some(Reader::Binary(reader)) = crate::reader("docx") else {
            panic!("missing docx reader");
        };
        let doc = reader.read(&bytes, &opts, &mut ctx).unwrap();
        let Some(MetaValue::MetaList(refs)) = doc.meta.0.get("references") else {
            panic!("expected references metadata, got {:?}", doc.meta);
        };
        let ids: Vec<&str> = refs
            .iter()
            .map(|entry| match entry {
                MetaValue::MetaMap(map) => match map.get("id") {
                    Some(MetaValue::MetaString(id)) => id.as_str(),
                    other => panic!("unexpected id {other:?}"),
                },
                other => panic!("unexpected reference {other:?}"),
            })
            .collect();
        assert_eq!(ids, ["k1", "k2"]);
        let MetaValue::MetaMap(k2) = &refs[1] else {
            panic!("expected map for k2");
        };
        assert_eq!(
            k2.get("title"),
            Some(&MetaValue::MetaInlines(vec![weavon_ast::Inline::Str(
                "Updated".into()
            )]))
        );
    }
}
