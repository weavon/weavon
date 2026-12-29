use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Inline, MetaValue, OrderedMap, Pandoc};

use super::{Tape, Write, is_letter, meta_items};
use weavon_core::shared::stringify_meta;
use weavon_templates::{Context, Val};

pub(super) const fn is_paragraph(block: &Block) -> bool {
    matches!(block, Block::Plain(_) | Block::Para(_))
}

pub(super) fn xml_id(id: &str) -> String {
    let mut output = String::new();
    for (index, ch) in id.chars().enumerate() {
        let letter = is_letter(ch);
        let continuation = ch.is_ascii_digit()
            || matches!(ch, '.' | '-' | '\u{00B7}' | '\u{0300}'..='\u{036F}' | '\u{203F}'..='\u{2040}');
        let valid = letter || ch == '_' || index > 0 && continuation;
        if valid {
            output.push(ch);
        } else {
            output.push('U');
            weavon_data::push_hex(&mut output, u64::from(u32::from(ch)), 4, true);
        }
    }
    output
}

pub(super) fn credit_roles(vars: &mut Context) {
    let Some(authors) = vars.0.get_mut("author") else {
        return;
    };
    for author in items(authors) {
        let Val::Map(author) = author else { continue };
        let Some(roles) = author.0.get_mut("roles") else {
            continue;
        };
        for role in items(roles) {
            let Val::Map(role) = role else { continue };
            if role.get("credit-name").is_some() {
                continue;
            }
            let Some(Val::Simple(credit)) = role.get("credit") else {
                continue;
            };
            let name = credit_name(&credit.render(None));
            role.insert("credit-name", Val::text(name));
        }
    }
}

fn items(value: &mut Val) -> &mut [Val] {
    match value {
        Val::List(items) => items,
        other => std::slice::from_mut(other),
    }
}

fn credit_name(slug: &str) -> &'static str {
    weavon_data::cold::lookup(weavon_data::cold::JATS_CREDIT, slug).unwrap_or("")
}

pub(super) fn date_parts(value: &MetaValue) -> Option<Vec<String>> {
    let parts = match value {
        MetaValue::MetaMap(date) => {
            if let Some(MetaValue::MetaList(dates)) = date.get("date-parts") {
                let MetaValue::MetaList(parts) = dates.first()? else {
                    return None;
                };
                parts
                    .iter()
                    .take(3)
                    .map(|v| stringify_meta(v).into_string())
                    .collect()
            } else {
                return date_parts(date.get("raw").or_else(|| date.get("literal"))?);
            }
        }
        other => stringify_meta(other)
            .trim()
            .split('-')
            .map(str::to_owned)
            .collect::<Vec<_>>(),
    };
    let (year, rest) = parts.split_first()?;
    if rest.len() > 2 || year.is_empty() || !year.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let month = rest
        .first()
        .map(|month| weavon_data::parse_usize(month).filter(|n| (1..=12).contains(n)));
    let day = rest
        .get(1)
        .map(|day| weavon_data::parse_usize(day).filter(|n| (1..=31).contains(n)));
    if matches!(month, Some(None)) || matches!(day, Some(None)) {
        return None;
    }
    Some(
        std::iter::once(year.clone())
            .chain(month.into_iter().chain(day).flatten().map(|n| {
                let mut buf = String::with_capacity(2);
                if n < 10 {
                    buf.push('0');
                }
                weavon_data::push_u64(&mut buf, n as u64);
                buf
            }))
            .collect(),
    )
}

impl Write<'_> {
    pub(super) fn jats_blocks(
        &mut self,
        blocks: &[Block],
        level: usize,
        bare: fn(&Block) -> bool,
    ) -> Result<()> {
        let start = self.out.mark();
        for block in blocks {
            let bare = bare(block) || self.demote_headers && matches!(block, Block::Header(_));
            line!(
                self,
                start,
                if bare {
                    self.block(block, level)
                } else {
                    container!(
                        self,
                        "p",
                        " specific-use=\"wrapper\"",
                        self.block(block, level)
                    )
                }
            )?;
        }
        Ok(())
    }

    pub(super) fn jats_item(
        &mut self,
        blocks: &[Block],
        level: usize,
        bare: fn(&Block) -> bool,
    ) -> Result<()> {
        let saved = std::mem::replace(&mut self.demote_headers, true);
        self.jats_blocks(blocks, level, bare)?;
        self.demote_headers = saved;
        Ok(())
    }

    pub(super) fn jats_section(
        &mut self,
        a: &Attr,
        unnumbered: bool,
        title: &[Inline],
        children: &[Block],
        nesting: usize,
    ) -> Result<()> {
        // Pandoc gives the title of a section that has only references to the list.
        let only_references = nesting == 0
            && children.iter().any(|block| matches!(block, Block::Div(_)))
            && children.iter().all(can_be_empty);
        let mut parts = None;
        if only_references {
            self.out.begin();
            self.title("title", title)?;
            let title = self.out.end();
            let refs = self.refs.len();
            self.out.begin();
            self.blocks(children, nesting + 1)?;
            let body = self.out.end();
            if body.is_empty()
                && let Some(heading) = self.refs.get_mut(refs)
            {
                *heading = title;
                return Ok(());
            }
            parts = Some((title, body));
        }
        self.open_container("sec", &self.id(&a.id));
        if self.opts.number_sections
            && !unnumbered
            && let Some(number) = a.get("number")
        {
            self.element("label", "", number);
            self.out.cr();
        }
        if let Some((title, body)) = parts {
            self.out.append(&title);
            self.out.cr();
            self.out.append(&body);
        } else {
            self.title("title", title)?;
            self.out.cr();
            self.blocks(children, nesting + 1)?;
        }
        self.close_container("sec");
        Ok(())
    }

    pub(super) fn jats_references(&mut self, children: &[Block], level: usize) -> Result<()> {
        let mut entries = Vec::new();
        let mut heading = None;
        // Element citations list the cited references in the
        // order of the metadata, whatever the div holds.
        let bibliography = std::mem::take(&mut self.bibliography);
        for (id, fields) in &bibliography {
            self.out.begin();
            let id = self.id(&weavon_data::concat2("ref-", id));
            self.open_container("ref", &id);
            self.citation(fields);
            self.close_container("ref");
            entries.push(self.out.end());
        }
        for reference in children {
            match reference {
                Block::Div(b) if bibliography.is_empty() => {
                    let (a, blocks) = &**b;
                    self.out.begin();
                    self.open_container("ref", &self.id(&a.id));
                    self.open("mixed-citation", "");
                    self.caption(blocks)?;
                    self.close("mixed-citation");
                    self.close_container("ref");
                    entries.push(self.out.end());
                }
                Block::Header(b) => {
                    let (_, _, inlines) = &**b;
                    self.out.begin();
                    self.open("title", "");
                    self.inlines(inlines)?;
                    self.close("title");
                    heading = Some(self.out.end());
                }
                _ => {}
            }
        }
        self.bibliography = bibliography;
        if level > 1 {
            entries.splice(..0, heading);
            self.tapes("ref-list", &entries);
        } else {
            self.refs.push(heading.unwrap_or_else(|| {
                let mut title = Tape::default();
                title.text("<title></title>");
                title
            }));
            self.refs.extend(entries);
        }
        Ok(())
    }

    pub(super) fn jats_div(&mut self, a: &Attr, children: &[Block], level: usize) -> Result<()> {
        let tag = if children
            .iter()
            .all(|block| matches!(block, Block::Plain(_)))
        {
            "p"
        } else {
            "boxed-text"
        };
        let attrs = self.id(&a.id) + &self.language(a);
        container!(self, tag, &attrs, self.blocks(children, level))
    }

    fn citation_field(&mut self, reference: &Fields, key: &str, tag: &str) {
        if let Some(value) = reference.get(key) {
            self.element(tag, "", &stringify_meta(value));
            self.out.cr();
        }
    }

    fn citation(&mut self, reference: &Fields) {
        let kind = reference.get("type").map(stringify_meta);
        let attrs = kind
            .as_ref()
            .map_or_else(String::new, |kind| self.attr("publication-type", kind));
        self.open_container("element-citation", &attrs);
        self.citation_names(reference, "author");
        let titles = if kind.is_some_and(|kind| kind == "book") {
            [("title", "source"), ("collection-title", "series")]
        } else {
            [("title", "article-title"), ("container-title", "source")]
        };
        for (key, tag) in titles {
            self.citation_field(reference, key, tag);
        }
        self.citation_names(reference, "editor");
        self.citation_field(reference, "publisher", "publisher-name");
        self.citation_field(reference, "publisher-place", "publisher-loc");
        if let Some(date) = reference.get("issued").and_then(date_parts) {
            self.citation_date(&date);
            self.out.cr();
        }
        if let Some(date) = reference.get("accessed").and_then(date_parts) {
            self.open("date-in-citation", " content-type=\"access-date\"");
            self.citation_date(&date);
            self.close("date-in-citation");
            self.out.cr();
        }
        self.citation_field(reference, "volume", "volume");
        self.citation_field(reference, "issue", "issue");
        for (key, kind) in [("DOI", "doi"), ("PMID", "pmid"), ("PMCID", "pmcid")] {
            if let Some(value) = reference.get(key).or_else(|| reference.get(kind)) {
                let attrs = self.attr("pub-id-type", kind);
                self.element("pub-id", &attrs, &stringify_meta(value));
                self.out.cr();
            }
        }
        if let Some(page) = reference.get("page") {
            let page = stringify_meta(page);
            let (first, last) = page.split_once(['-', '–', '—']).unwrap_or((&page, ""));
            self.element("fpage", "", first.trim());
            if !last.is_empty() {
                self.out.cr();
                self.element("lpage", "", last.trim());
            }
        } else {
            self.citation_field(reference, "page-first", "fpage");
        }
        self.close_container("element-citation");
    }

    fn citation_date(&mut self, parts: &[String]) {
        let attrs = self.attr("iso-8601-date", &parts.join("-"));
        for (index, (tag, value)) in "year month day".split(' ').zip(parts).enumerate() {
            self.element(tag, if index == 0 { &attrs } else { "" }, value);
        }
    }

    fn citation_names(&mut self, reference: &Fields, key: &str) {
        let Some(names) = reference.get(key) else {
            return;
        };
        let attrs = self.attr("person-group-type", key);
        self.open_container("person-group", &attrs);
        for author in meta_items(names) {
            self.citation_name(author);
            self.out.cr();
        }
        self.close_container("person-group");
        self.out.cr();
    }

    fn citation_name(&mut self, author: &MetaValue) {
        let MetaValue::MetaMap(author) = author else {
            return self.element("string-name", "", &stringify_meta(author));
        };
        if let Some(value) = author.get("literal") {
            let name = stringify_meta(value);
            if name == "others" {
                self.out.text("<etal/>");
            } else {
                self.element("string-name", "", &name);
            }
            return;
        }
        self.open("name", "");
        const PARTS: &str = "surname:non-dropping-particle family|given-names:given dropping-particle|suffix:suffix";
        for group in PARTS.split('|') {
            let Some((tag, keys)) = group.split_once(':') else {
                continue;
            };
            let mut joined = String::new();
            for key in keys.split(' ') {
                if let Some(value) = author.get(key) {
                    let value = stringify_meta(value);
                    if !value.is_empty() {
                        if !joined.is_empty() {
                            joined.push(' ');
                        }
                        joined.push_str(&value);
                    }
                }
            }
            if !joined.is_empty() {
                self.element(tag, "", &joined);
            }
        }
        self.close("name");
    }
}

fn can_be_empty(block: &Block) -> bool {
    match block {
        Block::Div(b) => {
            !(b.0.has_class("section") && matches!(b.1.first(), Some(Block::Header(_))))
        }
        Block::HorizontalRule
        | Block::RawBlock(_)
        | Block::OrderedList(_)
        | Block::BulletList(_) => true,
        _ => false,
    }
}

pub(super) type Fields = OrderedMap<MetaValue>;

/// Returns the cited references with their identifiers, in metadata order.
pub(super) fn reference_index(doc: &Pandoc) -> Vec<(weavon_ast::Text, &Fields)> {
    let Some(MetaValue::MetaList(references)) = doc.meta.get("references") else {
        return Vec::new();
    };
    let mut cited: Vec<weavon_ast::Text> = Vec::new();
    weavon_ast::walk::query_inlines(doc, |inline| {
        if let Inline::Cite(b) = inline {
            let (citations, _) = &**b;
            for citation in citations {
                if !cited.contains(&citation.id) {
                    cited.push(citation.id.clone());
                }
            }
        }
    });
    let has_star = cited.iter().any(|c| c == "*");
    references
        .iter()
        .filter_map(|reference| {
            let MetaValue::MetaMap(fields) = reference else {
                return None;
            };
            let id = stringify_meta(fields.get("id")?);
            (has_star || cited.contains(&id)).then_some((id, fields))
        })
        .collect()
}
