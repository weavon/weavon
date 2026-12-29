//! Writes the body, the headers, the footers, the notes and the comments.

use super::format::{self, ListMark};
use super::package::{Package, Part, PartKind, PartWriter, Relationships, word_type};
use super::{EmitError, EmitOptions, MAX_DEPTH, fonts, ids, numbering, settings, styles};
use crate::model::{
    Baseline, Block, BreakKind, Field, HeaderSet, Inline, LineSpacing, LinkTarget, ListRef,
    NoteKind, ParaProps, Paragraph, Run, RunProps, SceneDoc, SectionProps, Space, StyleId,
    StyleKind,
};
use crate::units::{HalfPoints, Twips};
use crate::xml_write::{Attr, XmlWriter};

pub(super) const WORD: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The names that the text parts use.
const NAMESPACES: [(&str, &str); 8] = [
    ("xmlns:w", WORD),
    (
        "xmlns:r",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    (
        "xmlns:m",
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
    ),
    (
        "xmlns:wp",
        "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
    ),
    (
        "xmlns:a",
        "http://schemas.openxmlformats.org/drawingml/2006/main",
    ),
    (
        "xmlns:pic",
        "http://schemas.openxmlformats.org/drawingml/2006/picture",
    ),
    (
        "xmlns:mc",
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
    ),
    (
        "xmlns:w14",
        "http://schemas.microsoft.com/office/word/2010/wordml",
    ),
];

/// Writes the parts of one file.
#[derive(Debug)]
pub(super) struct Emitter<'a> {
    pub(super) scene: &'a SceneDoc,
    options: &'a EmitOptions,
    package: Package,
    paragraph_ids: Option<ids::ParaIds>,
    /// The number of pictures so far, for `wp:docPr/@id`.
    pub(super) pictures: u32,
    pub(super) media: Vec<(usize, &'a crate::Media)>,
    anchors: Vec<(&'a str, String)>,
    bookmarks: Vec<&'a str>,
    commented: Vec<u32>,
    /// The index of the note of each footnote mark and each endnote mark.
    footnotes: Vec<usize>,
    endnotes: Vec<usize>,
    /// The headers and footers so far, with the names of their parts.
    headers: Vec<(PartKind, &'a [Block], Option<Twips>, String)>,
    link_style: Option<&'a StyleId>,
}

/// Where a list of blocks is.
#[derive(Clone, Copy)]
pub(super) struct Place {
    /// The width for a table with columns of equal width.
    pub(super) width: Twips,
    pub(super) depth: u32,
}

impl Place {
    pub(super) fn deeper(self) -> Result<Self, EmitError> {
        if self.depth >= MAX_DEPTH {
            return Err(EmitError::NestedTooDeep { limit: MAX_DEPTH });
        }
        Ok(Self {
            depth: self.depth + 1,
            ..self
        })
    }
}

/// The mark at the start of a note or a comment.
#[derive(Clone, Copy)]
struct Mark {
    element: &'static str,
    style: &'static str,
}

impl<'a> Emitter<'a> {
    pub(super) fn new(scene: &'a SceneDoc, options: &'a EmitOptions) -> Self {
        Self {
            scene,
            options,
            package: Package::default(),
            paragraph_ids: options.paragraph_ids.then(|| ids::ParaIds::new(scene)),
            pictures: 0,
            media: Vec::new(),
            anchors: ids::bookmarks(scene),
            bookmarks: Vec::new(),
            commented: Vec::new(),
            footnotes: Vec::new(),
            endnotes: Vec::new(),
            headers: Vec::new(),
            link_style: character_style(scene, "hyperlink"),
        }
    }

    pub(super) fn package(mut self) -> Result<Package, EmitError> {
        const DOCUMENT: &str = "word/document.xml";
        let (scene, options) = (self.scene, self.options);
        let mut document = self.part(PartKind::Document);
        document.xml.start("w:body", &[]);
        self.sections(&mut document)?;
        document.xml.end();

        let mut parts = vec![
            ("styles", styles::part(scene, options)?),
            ("settings", settings::part(scene, options)?),
            ("fontTable", fonts::part(scene, options)?),
        ];
        parts.extend(numbering::part(scene, options)?.map(|bytes| ("numbering", bytes)));
        for (kind, bytes) in parts {
            let file = format!("{kind}.xml");
            document.relationships.add(kind, &file, false);
            self.package.push(Part {
                name: format!("word/{file}"),
                content_type: word_type(kind),
                bytes,
            });
        }
        if let Some(theme) = &scene.theme {
            if theme.as_bytes().len() > options.max_part_bytes {
                return Err(EmitError::PartTooLarge {
                    part: "word/theme/theme1.xml".into(),
                });
            }
            document
                .relationships
                .add("theme", "theme/theme1.xml", false);
            self.package.push(Part {
                name: "word/theme/theme1.xml".to_owned(),
                content_type: "application/vnd.openxmlformats-officedocument.theme+xml".to_owned(),
                bytes: theme.as_bytes().to_vec(),
            });
        }
        self.notes(&mut document, NoteKind::Footnote)?;
        self.notes(&mut document, NoteKind::Endnote)?;
        self.comments(&mut document)?;
        for &(at, media) in &self.media {
            self.package.push(Part {
                name: format!("word/{}", media_name(at, media.format.extension())),
                content_type: media.format.content_type().to_owned(),
                bytes: media.bytes.clone(),
            });
        }
        self.finish(document, DOCUMENT)?;
        self.package
            .document_first(DOCUMENT, options.max_part_bytes)?;
        Ok(self.package)
    }

    fn part(&self, kind: PartKind) -> PartWriter {
        let mut xml = XmlWriter::new(self.options.max_part_bytes);
        let [root, _] = kind.names();
        xml.open_tag(root);
        for &(name, uri) in &NAMESPACES {
            xml.attr(name, Attr::Str(uri));
        }
        xml.attr("mc:Ignorable", Attr::Str("w14"));
        xml.close_start(root);
        PartWriter {
            xml,
            relationships: Relationships::default(),
            kind,
        }
    }

    fn finish(&mut self, part: PartWriter, name: &str) -> Result<(), EmitError> {
        let [_, content_type] = part.kind.names();
        self.package.push(Part {
            name: name.to_owned(),
            content_type: word_type(content_type),
            bytes: super::finish(part.xml, name)?,
        });
        if let Some(relationships) = part.relationships.part(name, self.options.max_part_bytes)? {
            self.package.push(relationships);
        }
        Ok(())
    }

    fn sections(&mut self, part: &mut PartWriter) -> Result<(), EmitError> {
        let Some((last, before)) = self.scene.sections.split_last() else {
            let props = SectionProps::default();
            self.empty_paragraph(part, None);
            super::section::properties(&mut part.xml, &props, &[]);
            return Ok(());
        };
        for section in before {
            let references = self.references(part, &section.props)?;
            let end = Some((&section.props, references.as_slice()));
            self.blocks(part, &section.blocks, place(&section.props), end)?;
        }
        self.blocks(part, &last.blocks, place(&last.props), None)?;
        let references = self.references(part, &last.props)?;
        super::section::properties(&mut part.xml, &last.props, &references);
        Ok(())
    }

    /// Writes the headers and footers of a section, and returns the references to
    /// them.
    fn references(
        &mut self,
        document: &mut PartWriter,
        props: &'a SectionProps,
    ) -> Result<Vec<Reference>, EmitError> {
        let mut references = Vec::new();
        let mut each = |kind, set: &'a HeaderSet| -> Result<(), EmitError> {
            for (page, blocks) in set.each() {
                if let Some(blocks) = blocks {
                    let target = self.header(kind, blocks, place(props))?;
                    let [_, relation] = kind.names();
                    let id = document.relationships.add(relation, &target, false);
                    references.push(Reference { kind, page, id });
                }
            }
            Ok(())
        };
        each(PartKind::Header, &props.headers)?;
        each(PartKind::Footer, &props.footers)?;
        Ok(references)
    }

    /// The file name of a header or a footer. Equal ones have one part.
    fn header(
        &mut self,
        kind: PartKind,
        blocks: &'a [Block],
        place: Place,
    ) -> Result<String, EmitError> {
        let width = blocks
            .iter()
            .any(|block| matches!(block, Block::Table(_)))
            .then_some(place.width);
        if let Some((_, _, _, name)) = self.headers.iter().find(|(old_kind, old, old_width, _)| {
            *old_kind == kind && *old_width == width && *old == blocks
        }) {
            return Ok(name.clone());
        }
        let number = self.headers.iter().filter(|entry| entry.0 == kind).count() + 1;
        let [_, prefix] = kind.names();
        let name = format!("{prefix}{number}.xml");
        self.headers.push((kind, blocks, width, name.clone()));
        let mut part = self.part(kind);
        self.blocks(&mut part, blocks, place, None)?;
        self.finish(part, &format!("word/{name}"))?;
        Ok(name)
    }

    fn notes(&mut self, document: &mut PartWriter, kind: NoteKind) -> Result<(), EmitError> {
        let (part_kind, element, mark, marks) = match kind {
            NoteKind::Footnote => (
                PartKind::Footnotes,
                "w:footnote",
                Mark {
                    element: "w:footnoteRef",
                    style: "footnote reference",
                },
                std::mem::take(&mut self.footnotes),
            ),
            NoteKind::Endnote => (
                PartKind::Endnotes,
                "w:endnote",
                Mark {
                    element: "w:endnoteRef",
                    style: "endnote reference",
                },
                std::mem::take(&mut self.endnotes),
            ),
        };
        if marks.is_empty() {
            return Ok(());
        }
        let mut part = self.part(part_kind);
        for (id, kind, line) in [
            (-1_i64, "separator", "w:separator"),
            (0_i64, "continuationSeparator", "w:continuationSeparator"),
        ] {
            part.xml.start(
                element,
                &[("w:type", Attr::Str(kind)), ("w:id", Attr::Int(id))],
            );
            self.paragraph_start(&mut part, None);
            part.xml.start("w:pPr", &[]);
            format::paragraph(&mut part.xml, None, None, &flat(LineSpacing::SINGLE));
            part.xml.end();
            part.xml.start("w:r", &[]);
            part.xml.empty(line, &[]);
            part.xml.end();
            part.xml.end();
            part.xml.end();
        }
        let props = SectionProps::default();
        let props = self
            .scene
            .sections
            .last()
            .map_or(&props, |last| &last.props);
        for (at, note) in marks.iter().enumerate() {
            if let Some(note) = self.scene.notes.get(*note) {
                part.xml
                    .start(element, &[("w:id", Attr::Uint((at + 1) as u64))]);
                self.marked(&mut part, &note.blocks, place(props), mark)?;
                part.xml.end();
            }
        }
        let [_, relation] = part_kind.names();
        let file = format!("{relation}.xml");
        document.relationships.add(relation, &file, false);
        self.finish(part, &format!("word/{file}"))
    }

    /// Writes the comments. A document with no comments gets no part, because the
    /// patent office of the United States refuses a file that has one.
    fn comments(&mut self, document: &mut PartWriter) -> Result<(), EmitError> {
        if self.scene.comments.is_empty() {
            return Ok(());
        }
        let mut part = self.part(PartKind::Comments);
        let mark = Mark {
            element: "w:annotationRef",
            style: "annotation reference",
        };
        let props = SectionProps::default();
        for (id, comment) in self.scene.comments.iter().enumerate() {
            let initials = comment.initials.as_deref().unwrap_or_default();
            let date = comment
                .date
                .as_deref()
                .filter(|date| ids::is_date_time(date));
            part.xml.open_tag("w:comment");
            part.xml.attr("w:id", Attr::Uint(id as u64));
            part.xml.attr("w:author", Attr::Str(&comment.author));
            if let Some(date) = date {
                part.xml.attr("w:date", Attr::Str(date));
            }
            part.xml.attr("w:initials", Attr::Str(initials));
            part.xml.close_start("w:comment");
            self.marked(&mut part, &comment.blocks, place(&props), mark)?;
            part.xml.end();
        }
        document
            .relationships
            .add("comments", "comments.xml", false);
        self.finish(part, "word/comments.xml")
    }

    /// Writes blocks whose first paragraph starts with a mark.
    fn marked(
        &mut self,
        part: &mut PartWriter,
        blocks: &'a [Block],
        place: Place,
        mark: Mark,
    ) -> Result<(), EmitError> {
        if let Some((Block::Paragraph(first), rest)) = blocks.split_first() {
            self.paragraph(part, first, place, None, Some(mark))?;
            if !rest.is_empty() {
                self.blocks(part, rest, place, None)?;
            }
            return Ok(());
        }
        self.paragraph_start(part, None);
        self.mark(part, mark);
        part.xml.end();
        self.blocks(part, blocks, place, None)
    }

    fn mark(&self, part: &mut PartWriter, mark: Mark) {
        let style = character_style(self.scene, mark.style);
        run_element(&mut part.xml, style, &mark_props(style), |xml| {
            xml.empty(mark.element, &[]);
        });
        run_element(&mut part.xml, None, &RunProps::default(), |xml| {
            text_element(xml, " ");
        });
    }

    /// Writes blocks. The last element is always a paragraph, as Word asks for,
    /// and two tables always have one between them, because Word joins tables
    /// that touch.
    pub(super) fn blocks(
        &mut self,
        part: &mut PartWriter,
        blocks: &'a [Block],
        place: Place,
        section_end: Option<(&SectionProps, &[Reference])>,
    ) -> Result<(), EmitError> {
        let Some((last, before)) = blocks.split_last() else {
            self.empty_paragraph(part, section_end);
            return Ok(());
        };
        let mut after_table = false;
        for block in before.iter().chain([last]) {
            match block {
                Block::Paragraph(paragraph) => {
                    let end = section_end.filter(|_| std::ptr::eq(block, last));
                    self.paragraph(part, paragraph, place, end, None)?;
                    after_table = false;
                }
                Block::Table(table) => {
                    if after_table {
                        self.empty_paragraph(part, None);
                    }
                    after_table = self.table(part, table, place)? || after_table;
                }
            }
        }
        if matches!(last, Block::Table(_)) {
            self.empty_paragraph(part, section_end);
        }
        Ok(())
    }

    /// Writes a paragraph with no text that is one point high.
    fn empty_paragraph(
        &mut self,
        part: &mut PartWriter,
        section_end: Option<(&SectionProps, &[Reference])>,
    ) {
        self.paragraph_start(part, None);
        part.xml.start("w:pPr", &[]);
        let line = LineSpacing::Exact(Twips::new(20));
        format::paragraph(&mut part.xml, None, None, &flat(line));
        part.xml.start("w:rPr", &[]);
        let size = RunProps::default().with_size(HalfPoints::MIN);
        format::run(&mut part.xml, None, &size);
        part.xml.end();
        if let Some((props, references)) = section_end {
            super::section::properties(&mut part.xml, props, references);
        }
        part.xml.end();
        part.xml.end();
    }

    fn paragraph_start(&mut self, part: &mut PartWriter, own: Option<crate::units::ParaId>) {
        match &mut self.paragraph_ids {
            Some(ids) => {
                let id = ids.take(own);
                part.xml.start("w:p", &[("w14:paraId", Attr::para_id(id))]);
            }
            None => part.xml.start("w:p", &[]),
        }
    }

    fn paragraph(
        &mut self,
        part: &mut PartWriter,
        paragraph: &'a Paragraph,
        place: Place,
        section_end: Option<(&SectionProps, &[Reference])>,
        mark: Option<Mark>,
    ) -> Result<(), EmitError> {
        self.paragraph_start(part, paragraph.id);
        let style = self
            .scene
            .styles
            .paragraph_style(paragraph.style.as_ref(), paragraph.role)
            .filter(|style| !style.default)
            .map(|style| &style.id);
        let list = paragraph.list.and_then(|list| list_mark(self.scene, list));
        part.xml.group("w:pPr", |xml| {
            format::paragraph(xml, style, list, &paragraph.props);
            if let Some((props, references)) = section_end {
                super::section::properties(xml, props, references);
            }
        });
        if let Some(mark) = mark {
            self.mark(part, mark);
        }
        self.inlines(part, &paragraph.content, place, false)?;
        part.xml.end();
        Ok(())
    }

    fn inlines(
        &mut self,
        part: &mut PartWriter,
        content: &'a [Inline],
        place: Place,
        in_link: bool,
    ) -> Result<(), EmitError> {
        for inline in content {
            let link_style = self.link_style.filter(|_| in_link);
            match inline {
                Inline::Run(run) => write_run(&mut part.xml, run, link_style),
                Inline::Break(kind) => run_element(
                    &mut part.xml,
                    None,
                    &RunProps::default(),
                    |xml| match kind {
                        BreakKind::Line => xml.empty("w:br", &[]),
                        BreakKind::Page => xml.empty("w:br", &[("w:type", Attr::Str("page"))]),
                        BreakKind::Column => xml.empty("w:br", &[("w:type", Attr::Str("column"))]),
                    },
                ),
                Inline::Field(field) => write_field(&mut part.xml, field, link_style),
                Inline::Link { target, content } => {
                    self.link(part, target, content, place.deeper()?, in_link)?;
                }
                Inline::Bookmark { name, content } => {
                    let id = self.bookmarks.len() as u64;
                    let is_new = !self.bookmarks.contains(&name.as_str());
                    let anchor = if is_new {
                        self.anchors
                            .iter()
                            .find(|(key, _)| *key == name.as_str())
                            .map(|(_, val)| val.as_str())
                    } else {
                        None
                    };
                    if let Some(anchor) = anchor {
                        self.bookmarks.push(name.as_str());
                        part.xml.empty(
                            "w:bookmarkStart",
                            &[("w:id", Attr::Uint(id)), ("w:name", Attr::Str(anchor))],
                        );
                    }
                    let emitted = anchor.is_some();
                    self.inlines(part, content, place.deeper()?, in_link)?;
                    if emitted {
                        part.xml.empty("w:bookmarkEnd", &[("w:id", Attr::Uint(id))]);
                    }
                }
                Inline::Picture(picture) => self.picture(part, picture),
                Inline::Note(note) => self.note(part, *note),
                Inline::Commented { comment, content } => {
                    let place = place.deeper()?;
                    let in_text = matches!(
                        part.kind,
                        PartKind::Document | PartKind::Footnotes | PartKind::Endnotes
                    );
                    let known = in_text
                        && self.scene.comments.get(*comment as usize).is_some()
                        && !self.commented.contains(comment);
                    if known {
                        self.commented.push(*comment);
                        part.xml.empty(
                            "w:commentRangeStart",
                            &[("w:id", Attr::Uint(u64::from(*comment)))],
                        );
                    }
                    self.inlines(part, content, place, in_link)?;
                    if known {
                        part.xml.empty(
                            "w:commentRangeEnd",
                            &[("w:id", Attr::Uint(u64::from(*comment)))],
                        );
                        let style = character_style(self.scene, "annotation reference");
                        run_element(&mut part.xml, style, &RunProps::default(), |xml| {
                            xml.empty(
                                "w:commentReference",
                                &[("w:id", Attr::Uint(u64::from(*comment)))],
                            );
                        });
                    }
                }
                Inline::Math(math) => part.xml.raw(math),
            }
        }
        Ok(())
    }

    fn link(
        &mut self,
        part: &mut PartWriter,
        target: &LinkTarget,
        content: &'a [Inline],
        place: Place,
        in_link: bool,
    ) -> Result<(), EmitError> {
        let target = (!in_link).then_some(target);
        match target {
            Some(LinkTarget::Url(address)) if !address.trim().is_empty() => {
                let id = part
                    .relationships
                    .add("hyperlink", &ids::uri(address), true);
                part.xml.start(
                    "w:hyperlink",
                    &[("r:id", Attr::Str(&id)), ("w:history", Attr::Uint(1))],
                );
            }
            Some(LinkTarget::Bookmark(name)) => {
                let Some((_, anchor)) = self.anchors.iter().find(|(k, _)| *k == name.as_str())
                else {
                    return self.inlines(part, content, place, in_link);
                };
                part.xml.start(
                    "w:hyperlink",
                    &[
                        ("w:anchor", Attr::Str(anchor)),
                        ("w:history", Attr::Uint(1)),
                    ],
                );
            }
            _ => return self.inlines(part, content, place, in_link),
        }
        self.inlines(part, content, place, true)?;
        part.xml.end();
        Ok(())
    }

    /// Writes the mark of a note. Each mark gets its own copy of the note, because
    /// Word has one mark for each note.
    fn note(&mut self, part: &mut PartWriter, note: u32) {
        let index = note as usize;
        let Some(note) = self.scene.notes.get(index) else {
            return;
        };
        if part.kind != PartKind::Document {
            return;
        }
        let (marks, element, style) = match note.kind {
            NoteKind::Footnote => (
                &mut self.footnotes,
                "w:footnoteReference",
                "footnote reference",
            ),
            NoteKind::Endnote => (
                &mut self.endnotes,
                "w:endnoteReference",
                "endnote reference",
            ),
        };
        marks.push(index);
        let id = marks.len() as u64;
        let style = character_style(self.scene, style);
        run_element(&mut part.xml, style, &mark_props(style), |xml| {
            xml.empty(element, &[("w:id", Attr::Uint(id))]);
        });
    }
}

/// A reference of a section to a header or a footer.
#[derive(Debug)]
pub(super) struct Reference {
    pub(super) kind: PartKind,
    pub(super) page: &'static str,
    pub(super) id: String,
}

fn place(props: &SectionProps) -> Place {
    Place {
        width: props.text_width(),
        depth: 0,
    }
}

/// The name of an image below `word/`.
pub(super) fn media_name(index: usize, extension: &str) -> String {
    format!("media/image{}.{extension}", index + 1)
}

/// No space above and below.
fn flat(line: LineSpacing) -> ParaProps {
    ParaProps {
        space_before: Some(Space::Twips(Twips::MIN)),
        space_after: Some(Space::Twips(Twips::MIN)),
        line: Some(line),
        ..ParaProps::default()
    }
}

/// The direct format of the mark of a note, which is superscript also when the
/// document has no style for it.
fn mark_props(style: Option<&StyleId>) -> RunProps {
    RunProps {
        baseline: style.is_none().then_some(Baseline::Superscript),
        ..RunProps::default()
    }
}

/// The character style with a name.
fn character_style<'a>(scene: &'a SceneDoc, name: &str) -> Option<&'a StyleId> {
    let styles = scene.styles.styles.iter();
    let mut found = styles.filter(|style| {
        style.kind.same(&StyleKind::Character) && style.name.eq_ignore_ascii_case(name)
    });
    found.next().map(|style| &style.id)
}

/// The mark of a list item, when the list has a definition with levels.
pub(super) fn list_mark(scene: &SceneDoc, item: ListRef) -> Option<ListMark> {
    let index = item.list.0 as usize;
    let levels = numbering::levels(scene, scene.lists.get(index)?)?;
    let last = u8::try_from(levels.len() - 1).unwrap_or(u8::MAX);
    Some(ListMark {
        level: crate::units::ListLevel::new(item.level.get().min(last)),
        number: index + 1,
    })
}

fn run_element(
    xml: &mut XmlWriter,
    style: Option<&StyleId>,
    props: &RunProps,
    content: impl FnOnce(&mut XmlWriter),
) {
    xml.start("w:r", &[]);
    xml.group("w:rPr", |xml| format::run(xml, style, props));
    content(xml);
    xml.end();
}

#[inline(never)]
pub(super) fn write_run(xml: &mut XmlWriter, run: &Run, style: Option<&StyleId>) {
    if run.text.is_empty() {
        return;
    }
    run_element(xml, run.style.as_ref().or(style), &run.props, |xml| {
        let mut rest = run.text.as_str();
        while let Some(at) = rest.find(['\t', '\n', '\r']) {
            let (before, tail) = rest.split_at(at);
            text_element(xml, before);
            rest = match tail.strip_prefix('\t') {
                Some(after) => {
                    xml.empty("w:tab", &[]);
                    after
                }
                None => {
                    xml.empty("w:br", &[]);
                    let after = tail.strip_prefix("\r\n");
                    after.unwrap_or_else(|| tail.get(1..).unwrap_or_default())
                }
            };
        }
        text_element(xml, rest);
    });
}

fn text_element(xml: &mut XmlWriter, text: &str) {
    if !text.is_empty() {
        xml.start("w:t", &[("xml:space", Attr::Str("preserve"))]);
        xml.text(text);
        xml.end();
    }
}

#[inline(never)]
fn write_field(xml: &mut XmlWriter, field: &Field, style: Option<&StyleId>) {
    let props = field.result.first().map(|run| run.props.clone());
    let props = props.unwrap_or_default();
    field_step(xml, &props, "begin");
    run_element(xml, None, &props, |xml| {
        xml.start("w:instrText", &[("xml:space", Attr::Str("preserve"))]);
        xml.text(&format!(" {} ", field.instruction.trim()));
        xml.end();
    });
    field_step(xml, &props, "separate");
    for run in &field.result {
        write_run(xml, run, style);
    }
    field_step(xml, &props, "end");
}

fn field_step(xml: &mut XmlWriter, props: &RunProps, step: &str) {
    run_element(xml, None, props, |xml| {
        xml.empty("w:fldChar", &[("w:fldCharType", Attr::Str(step))]);
    });
}
