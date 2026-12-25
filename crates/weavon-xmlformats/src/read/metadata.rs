use std::collections::BTreeMap;

use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, Inline, MetaValue, Text};

use super::{Element, Read, attr, name, words};

impl<'a> Read<'a, '_> {
    pub(super) fn meta_inlines(&mut self, key: &str, el: &'a Element, depth: usize) -> Result<()> {
        let value = self.inlines(&el.children, depth)?;
        self.meta.insert(key, MetaValue::MetaInlines(value));
        Ok(())
    }

    pub(super) fn docbook_meta(&mut self, el: &'a Element, depth: usize) -> Result<()> {
        let mut pending = vec![(el, depth)];
        let (mut el, mut depth) = (el, depth);
        while let Some(info) = el
            .elements()
            .find(|child| weavon_ast::is_name!(name(child), "info" | "articleinfo" | "bookinfo"))
        {
            self.check(depth)?;
            depth += 1;
            el = info;
            pending.push((el, depth));
        }
        let trace = self.trace.take();
        for (el, depth) in pending.into_iter().rev() {
            self.docbook_meta_fields(el, depth)?;
        }
        self.trace = trace;
        Ok(())
    }

    fn docbook_meta_fields(&mut self, el: &'a Element, depth: usize) -> Result<()> {
        for &key in &["title", "subtitle", "date", "releaseinfo"] {
            if let Some(child) = el.child_local(key) {
                self.meta_inlines(key, child, depth)?;
            }
        }
        for child in el.elements() {
            let value = match name(child) {
                "author" => self.docbook_author(child, depth)?,
                "authorgroup" => {
                    let mut authors = Vec::new();
                    for author in child.children_local("author") {
                        authors.push(self.docbook_author(author, depth)?);
                    }
                    MetaValue::MetaList(authors)
                }
                _ => continue,
            };
            self.meta.insert("author", value);
        }
        if let Some(abstract_) = el.child_local("abstract") {
            let blocks = self.blocks(&abstract_.children, 1, depth)?;
            self.meta.insert("abstract", MetaValue::MetaBlocks(blocks));
        }
        Ok(())
    }

    fn docbook_author(&mut self, el: &'a Element, depth: usize) -> Result<MetaValue> {
        let mut name = Vec::new();
        for part in el.elements() {
            let inlines = self.inlines(&part.children, depth)?;
            if !name.is_empty() && !inlines.is_empty() {
                name.push(Inline::Space);
            }
            name.extend(inlines.into_iter().map(|inline| {
                if inline == Inline::SoftBreak {
                    Inline::Space
                } else {
                    inline
                }
            }));
        }
        Ok(MetaValue::MetaInlines(name))
    }

    pub(super) fn jats_meta(&mut self, el: &'a Element, depth: usize) -> Result<()> {
        let trace = self.trace.take();
        self.jats_meta_fields(el, depth)?;
        self.trace = trace;
        Ok(())
    }

    fn jats_meta_fields(&mut self, el: &'a Element, depth: usize) -> Result<()> {
        if let Some(group) = el
            .child_local("title-group")
            .or_else(|| el.child_local("book-title-group"))
        {
            if name(el) != "book-part-meta"
                && let Some(title) = group.elements().find(|el| {
                    weavon_ast::is_name!(name(el), "article-title" | "book-title" | "title")
                })
            {
                let title = self.inlines(&title.children, depth)?;
                if !title.is_empty() {
                    self.meta.insert("title", MetaValue::MetaInlines(title));
                }
            }
            if let Some(subtitle) = group.child_local("subtitle") {
                let mut inlines = vec![
                    Inline::Str(weavon_core::shared::text_from(":")),
                    Inline::Space,
                ];
                inlines.extend(self.inlines(&subtitle.children, depth)?);
                self.meta
                    .insert("subtitle", MetaValue::MetaInlines(inlines));
            }
        }
        let mut authors = Vec::new();
        let mut institutes = Vec::new();
        for group in el.children_local("contrib-group") {
            for contrib in group
                .children_local("contrib")
                .filter(|el| attr(el, "contrib-type") == "author")
            {
                let person = contrib.child_local("name").or_else(|| {
                    contrib
                        .child_local("name-alternatives")?
                        .child_local("name")
                });
                let inlines = if let Some(person) = person {
                    words(&name_parts(
                        person,
                        &["prefix", "given-names", "surname", "suffix"],
                    ))
                } else if self.context.compat_mode().is_native()
                    && let Some(group) = contrib.child_local("collab-name").or_else(|| {
                        contrib
                            .child_local("collab-wrap")?
                            .child_local("collab-name")
                    })
                {
                    self.inlines(&group.children, depth)?
                } else {
                    Vec::new()
                };
                authors.push(MetaValue::MetaInlines(inlines));
            }
        }
        for parent in std::iter::once(el).chain(el.children_local("contrib-group")) {
            for aff in parent.children_local("aff") {
                institutes.push(MetaValue::MetaInlines(self.inlines(&aff.children, depth)?));
            }
        }
        if let Some(MetaValue::MetaInlines(last)) = authors.last_mut()
            && let Some(notes) = el.child_local("author-notes")
        {
            for note in notes.elements() {
                match name(note) {
                    "fn" => {
                        let blocks = self.blocks_skipping(&note.children, 1, depth, &["label"])?;
                        last.push(Inline::Note(blocks));
                    }
                    "corresp" => last.extend(self.inlines(&note.children, depth)?),
                    _ => {}
                }
            }
        }
        if !authors.is_empty() {
            self.meta.insert("author", MetaValue::MetaList(authors));
        }
        if !institutes.is_empty() {
            self.meta
                .insert("institute", MetaValue::MetaList(institutes));
        }
        if let Some(date) = el.child_local("pub-date") {
            let mut normalized = String::new();
            for part in date_parts(date) {
                if normalized.is_empty() {
                    weavon_data::push_u64(&mut normalized, u64::from(part));
                } else {
                    normalized.push_str(if part < 10 { "-0" } else { "-" });
                    weavon_data::push_u64(&mut normalized, u64::from(part));
                }
            }
            if !normalized.is_empty() {
                self.meta
                    .insert("date", MetaValue::MetaInlines(words(&normalized)));
            }
        }
        if let Some(abstract_) = el.child_local("abstract") {
            let blocks = self.blocks_skipping(&abstract_.children, 1, depth, &["title"])?;
            self.meta.insert("abstract", MetaValue::MetaBlocks(blocks));
        }
        if let Some(permissions) = el.child_local("permissions") {
            let mut copyright = BTreeMap::new();
            child_texts(
                permissions,
                &[
                    ("copyright-statement", "statement"),
                    ("copyright-year", "year"),
                    ("copyright-holder", "holder"),
                ],
                &mut copyright,
            );
            if !copyright.is_empty() {
                self.meta.insert("copyright", MetaValue::MetaMap(copyright));
            }
            if let Some(license) = permissions.child_local("license") {
                let mut fields = BTreeMap::new();
                if let Some(kind) = license.attr_local("license-type") {
                    put(&mut fields, "type", kind);
                }
                if let Some(link) =
                    license.child("http://www.niso.org/schemas/ali/1.0/", "license_ref")
                {
                    put(&mut fields, "link", &link.all_text());
                }
                if let Some(text) = license.child_local("license-p") {
                    put(&mut fields, "text", &text.text());
                }
                if !fields.is_empty() {
                    self.meta.insert("license", MetaValue::MetaMap(fields));
                }
            }
        }
        Ok(())
    }

    pub(super) fn references(
        &mut self,
        el: &'a Element,
        depth: usize,
        out: &mut Vec<Block>,
    ) -> Result<()> {
        let mut refs = Vec::new();
        let scoped = self.context.compat_mode().is_native() && self.reference_lists > 1;
        let mut ids = String::new();
        for reference in el.children_local("ref") {
            let id = attr(reference, "id");
            let id = id.strip_prefix("ref-").unwrap_or(id);
            if scoped && !id.is_empty() {
                if !ids.is_empty() {
                    ids.push(' ');
                }
                ids.push_str(id);
            }
            let mut map = BTreeMap::new();
            put(&mut map, "id", id);
            if let Some(citation) = reference
                .elements()
                .find(|el| matches!(name(el), "element-citation" | "nlm-citation"))
            {
                child_texts(
                    citation,
                    &[
                        ("article-title", "title"),
                        ("source", "container-title"),
                        ("volume", "volume"),
                        ("issue", "issue"),
                        ("publisher-name", "publisher"),
                        ("publisher-loc", "publisher-place"),
                        ("fpage", "page-first"),
                    ],
                    &mut map,
                );
                let typ = attr(citation, "publication-type");
                if !typ.is_empty() {
                    let csl = match typ {
                        "journal" => "article-journal",
                        "confproc" => "paper-conference",
                        "web" => "webpage",
                        other => other,
                    };
                    put(&mut map, "type", csl);
                }
                for pid in citation.children_local("pub-id") {
                    if attr(pid, "pub-id-type") == "doi" {
                        put(&mut map, "DOI", &pid.all_text());
                    }
                }
                let date = date_parts(citation);
                if !date.is_empty() {
                    let parts = date
                        .into_iter()
                        .map(|part| MetaValue::MetaString(part.to_string().into()))
                        .collect();
                    let mut issued = BTreeMap::new();
                    issued.insert(
                        weavon_core::shared::text_from("date-parts"),
                        MetaValue::MetaList(vec![MetaValue::MetaList(parts)]),
                    );
                    map.insert(
                        weavon_core::shared::text_from("issued"),
                        MetaValue::MetaMap(issued),
                    );
                }
                let mut authors = Vec::new();
                for group in citation
                    .children_local("person-group")
                    .filter(|el| matches!(attr(el, "person-group-type"), "" | "author"))
                {
                    for person in group.elements() {
                        match name(person) {
                            "collab-name" if self.context.compat_mode().is_native() => {
                                let literal = person.all_text();
                                if !literal.trim().is_empty() {
                                    let mut fields = BTreeMap::new();
                                    put(&mut fields, "literal", &literal);
                                    authors.push(MetaValue::MetaMap(fields));
                                }
                                continue;
                            }
                            "name" => {}
                            _ => continue,
                        }
                        let mut fields = BTreeMap::new();
                        child_texts(
                            person,
                            &[
                                ("surname", "family"),
                                ("given-names", "given"),
                                ("suffix", "suffix"),
                            ],
                            &mut fields,
                        );
                        authors.push(MetaValue::MetaMap(fields));
                    }
                }
                if !authors.is_empty() {
                    map.insert(
                        weavon_core::shared::text_from("author"),
                        MetaValue::MetaList(authors),
                    );
                }
            }
            refs.push(MetaValue::MetaMap(map));
        }
        let mut placeholder = Attr::new("refs", Vec::new(), Vec::new());
        if scoped {
            placeholder
                .attributes
                .push(("x_jats_refs".into(), ids.into()));
        }
        if scoped && let Some(MetaValue::MetaList(all)) = self.meta.0.get_mut("references") {
            all.extend(refs);
            placeholder.id = Default::default();
        } else {
            self.meta.insert("references", MetaValue::MetaList(refs));
        }
        if let Some(title) = el.child_local("title") {
            out.push(Block::header(
                1,
                Attr::default(),
                self.inlines(&title.children, depth)?,
            ));
            self.mark(NodeKind::Header, title);
        }
        self.mark_open(NodeKind::Div, el);
        out.push(Block::div(placeholder, Vec::new()));
        Ok(())
    }
}

pub(super) fn name_parts(el: &Element, fields: &[&str]) -> String {
    let mut out = String::new();
    for key in fields {
        if let Some(child) = el.child_local(key) {
            let value = child.all_text();
            if !value.trim().is_empty() {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&value);
            }
        }
    }
    out
}

fn put(map: &mut BTreeMap<Text, MetaValue>, key: &str, value: &str) {
    map.insert(
        weavon_core::shared::text_from(key),
        MetaValue::MetaString(weavon_core::shared::text_from(value)),
    );
}

fn child_texts(el: &Element, names: &[(&str, &str)], map: &mut BTreeMap<Text, MetaValue>) {
    for (tag, key) in names {
        if let Some(child) = el.child_local(tag) {
            put(map, key, &child.all_text());
        }
    }
}

fn date_parts(el: &Element) -> Vec<u32> {
    let mut out = Vec::new();
    for &key in &["year", "month", "day"] {
        let Some(part) = el
            .child_local(key)
            .and_then(|part| weavon_data::parse_u32(part.all_text().trim()))
        else {
            break;
        };
        out.push(part);
    }
    out
}
