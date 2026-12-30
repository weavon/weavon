//! Walks the paragraphs of the body, the notes, the headers and the footers.

use std::collections::{BTreeMap, BTreeSet};

use super::style::{
    LineSpacing, ParagraphProperties, Resolved, RunProperties, Script, Styles, TextLook, Theme,
    is_on,
};
use super::xml::{Namespace, Node, NodeExt};
use crate::role::TextRole;

/// Text with one typeface, one size, one role, one look and one color.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DocxTextUse {
    /// The role.
    pub role: TextRole,
    /// The typeface as the file names it, for example `Aptos SemiBold`.
    pub typeface: String,
    /// The type size in half-points.
    pub half_points: u32,
    /// The look.
    pub look: TextLook,
    /// `black`, `white` or six hexadecimal digits.
    pub color: String,
    /// The part of the package, for example `word/document.xml`.
    pub part: String,
}

/// Paragraphs with one role and one line spacing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParagraphUse {
    /// The role.
    pub role: TextRole,
    /// The line spacing.
    pub line: LineSpacing,
    /// The largest type size of the paragraph, in half-points.
    pub half_points: u32,
    /// The part of the package.
    pub part: String,
}

/// The length of the text of one role.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextLength {
    /// Words, split at white space.
    pub words: usize,
    /// Characters, with the spaces between words.
    pub characters: usize,
    /// Paragraphs that have text.
    pub paragraphs: usize,
}

/// A part of a patent application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApplicationPart {
    /// The specification or the description.
    Specification,
    /// The claims.
    Claims,
    /// The abstract.
    Abstract,
}

impl ApplicationPart {
    /// The part that a paragraph starts, when the paragraph is only its label.
    fn of(paragraph: &str) -> Option<Self> {
        let label = paragraph.trim().trim_end_matches([':', '.']);
        if label.len() > 32 {
            return None;
        }
        match label.to_ascii_uppercase().as_str() {
            "SPECIFICATION" | "DESCRIPTION" => Some(Self::Specification),
            "CLAIMS" | "WHAT IS CLAIMED IS" | "WHAT IS CLAIMED" => Some(Self::Claims),
            "ABSTRACT" | "ABSTRACT OF THE DISCLOSURE" => Some(Self::Abstract),
            _ => None,
        }
    }
}

/// What the stories of a document have in common.
#[derive(Debug, Default)]
pub(super) struct Findings {
    pub(super) text: Vec<DocxTextUse>,
    pub(super) paragraphs: Vec<ParagraphUse>,
    pub(super) lengths: BTreeMap<TextRole, TextLength>,
    pub(super) application_parts: BTreeMap<ApplicationPart, usize>,
    pub(super) deepest_heading: u8,
    pub(super) figures: usize,
    pub(super) pictures: Vec<Picture>,
    pub(super) tables: usize,
    pub(super) footnotes: Vec<String>,
    pub(super) endnotes: Vec<String>,
    pub(super) fields: BTreeSet<String>,
    pub(super) field_links: Vec<String>,
    pub(super) has_hidden_text: bool,
    pub(super) languages: Vec<(String, usize)>,
}

/// The type of a story.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Body,
    Footnotes,
    Endnotes,
    HeaderOrFooter,
}

/// One story of the document.
#[derive(Debug, Clone, Copy)]
pub(super) struct Story<'s> {
    pub(super) kind: Kind,
    pub(super) part: &'s str,
}

/// What a header or a footer shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Shown {
    /// Whether it has text other than a page number.
    pub(super) has_text: bool,
    pub(super) has_page_number: bool,
}

pub(super) struct Walker<'s> {
    styles: &'s Styles,
    theme: &'s Theme,
    findings: &'s mut Findings,
    story: Story<'s>,
    shown: Shown,
    is_in_abstract: bool,
    /// The instructions of the open fields, and whether each one is at its result.
    open_fields: Vec<(String, bool)>,
}

struct Paragraph {
    style: Resolved,
    text: String,
    /// Whether it has a word that is not a part of a page number.
    has_own_words: bool,
    half_points: u32,
    runs: Vec<DocxTextUse>,
}

impl<'s> Walker<'s> {
    pub(super) fn new(
        styles: &'s Styles,
        theme: &'s Theme,
        findings: &'s mut Findings,
        story: Story<'s>,
    ) -> Self {
        Self {
            styles,
            theme,
            findings,
            story,
            shown: Shown::default(),
            is_in_abstract: false,
            open_fields: Vec::new(),
        }
    }

    pub(super) fn run(mut self, root: &Node) -> Shown {
        self.blocks(root, None);
        self.shown
    }

    fn blocks(&mut self, node: &Node, table: Option<&Resolved>) {
        for child in visible(node) {
            match child.word() {
                "del" | "moveFrom" => {}
                "p" => self.paragraph(child, table),
                "tbl" => {
                    self.findings.tables += 1;
                    let style = child
                        .child("tblPr")
                        .and_then(|properties| properties.child("tblStyle"))
                        .and_then(|style| style.get("val"));
                    self.blocks(child, Some(&self.styles.resolve(style)));
                }
                "footnote" | "endnote"
                    if child.get("type").is_some_and(|kind| kind != "normal") => {}
                name if name.ends_with("Pr") => {}
                _ => self.blocks(child, table),
            }
        }
    }

    fn paragraph(&mut self, node: &Node, table: Option<&Resolved>) {
        let properties = node.child("pPr");
        let style = properties
            .and_then(|properties| properties.child("pStyle"))
            .and_then(|style| style.get("val"));
        let style = self.styles.paragraph(style);
        let layout =
            self.styles
                .paragraph_properties(table, &style, ParagraphProperties::read(properties));
        let mut paragraph = Paragraph {
            style,
            text: String::new(),
            has_own_words: false,
            half_points: 0,
            runs: Vec::new(),
        };
        self.inline(node, table, &mut paragraph);
        if paragraph.text.trim().is_empty() {
            return;
        }
        let part = ApplicationPart::of(&paragraph.text).filter(|_| self.story.kind == Kind::Body);
        if let Some(part) = part {
            *self.findings.application_parts.entry(part).or_default() += 1;
        }
        let level = layout.heading_level().unwrap_or_default();
        if self.story.kind == Kind::Body {
            self.findings.deepest_heading = self.findings.deepest_heading.max(level);
            if part.is_some() || level > 0 {
                self.is_in_abstract = part == Some(ApplicationPart::Abstract);
            }
        }
        let role = self.role(
            &paragraph.style,
            table.is_some(),
            part.is_some() || level > 0,
        );
        let words = paragraph.text.split_whitespace().count();
        let length = self.findings.lengths.entry(role).or_default();
        length.words += words;
        length.characters += paragraph.text.trim().chars().count();
        length.paragraphs += 1;
        let para = ParagraphUse {
            role,
            line: layout.line(),
            half_points: paragraph.half_points,
            part: self.story.part.to_owned(),
        };
        if !self.findings.paragraphs.contains(&para) {
            self.findings.paragraphs.push(para);
        }
        for run in paragraph.runs {
            let item = DocxTextUse { role, ..run };
            if !self.findings.text.contains(&item) {
                self.findings.text.push(item);
            }
        }
        self.shown.has_text |= paragraph.has_own_words;
    }

    fn role(&self, style: &Resolved, is_in_table: bool, is_heading: bool) -> TextRole {
        match self.story.kind {
            Kind::Footnotes => TextRole::Footnote,
            Kind::Endnotes => TextRole::Endnote,
            Kind::HeaderOrFooter => TextRole::HeaderOrFooter,
            Kind::Body if is_in_table => TextRole::Table,
            Kind::Body => match style.role {
                Some(role) => role,
                None if is_heading => TextRole::Heading,
                None if self.is_in_abstract => TextRole::Abstract,
                None => TextRole::Body,
            },
        }
    }

    fn inline(&mut self, node: &Node, table: Option<&Resolved>, paragraph: &mut Paragraph) {
        for child in visible(node) {
            match child.word() {
                "r" => self.text_run(child, table, paragraph),
                // Deleted text and the old place of moved text are not in the document.
                "del" | "moveFrom" => {}
                "fldSimple" => {
                    let instruction = child.get("instr").unwrap_or_default();
                    self.open_fields.push((instruction.to_owned(), true));
                    self.inline(child, table, paragraph);
                    self.field_mark("end");
                }
                name if name.ends_with("Pr") => {}
                _ => self.inline(child, table, paragraph),
            }
        }
    }

    fn text_run(&mut self, node: &Node, table: Option<&Resolved>, paragraph: &mut Paragraph) {
        let properties = node.child("rPr");
        let style = properties
            .and_then(|properties| properties.child("rStyle"))
            .and_then(|style| style.get("val"));
        let own = RunProperties::read(properties, self.theme);
        let run = self.styles.run(table, &paragraph.style, style, own);
        let is_complex = properties.is_some_and(|properties| {
            ["rtl", "cs"]
                .iter()
                .any(|name| properties.child(name).is_some_and(is_on))
        });
        let before = paragraph.text.len();
        self.run_content(node, table, paragraph, &run);
        let text = paragraph.text.get(before..).unwrap_or_default();
        if run.is_hidden() && !text.is_empty() {
            self.findings.has_hidden_text = true;
            paragraph.text.truncate(before);
            return;
        }
        if text.trim().is_empty() {
            return;
        }
        let is_page_number = self.open_fields.iter().any(|(instruction, _)| {
            matches!(field_name(instruction).as_str(), "PAGE" | "NUMPAGES")
        });
        paragraph.has_own_words |= !is_page_number
            && text
                .split(|c: char| !c.is_alphanumeric())
                .any(|word| !matches!(word.to_lowercase().as_str(), "" | "page" | "of"));
        if let Some(language) = run.language() {
            let words = text.split_whitespace().count();
            if let Some((_, count)) = self
                .findings
                .languages
                .iter_mut()
                .find(|(lang, _)| lang == language)
            {
                *count += words;
            } else {
                self.findings.languages.push((language.to_owned(), words));
            }
        }
        paragraph.half_points = paragraph.half_points.max(run.half_points());
        for script in [
            Script::Ascii,
            Script::HighAnsi,
            Script::EastAsia,
            Script::Complex,
        ] {
            let has_script = text.chars().filter(|c| !c.is_whitespace()).any(|c| {
                (if is_complex {
                    Script::Complex
                } else {
                    Script::of(c)
                }) == script
            });
            if has_script {
                paragraph
                    .runs
                    .push(self.text_use(run.typeface(script), &run));
            }
        }
    }

    fn text_use(&self, typeface: &str, run: &RunProperties) -> DocxTextUse {
        DocxTextUse {
            role: TextRole::Body,
            typeface: typeface.to_owned(),
            half_points: run.half_points(),
            look: run.look(),
            color: run.color(),
            part: self.story.part.to_owned(),
        }
    }

    fn run_content(
        &mut self,
        node: &Node,
        table: Option<&Resolved>,
        paragraph: &mut Paragraph,
        run: &RunProperties,
    ) {
        for child in visible(node) {
            match child.word() {
                "t" => paragraph.text.push_str(&child.text()),
                "tab" | "br" | "cr" => paragraph.text.push(' '),
                "noBreakHyphen" => paragraph.text.push('-'),
                "sym" => {
                    paragraph.text.push('\u{fffd}');
                    if let Some(typeface) = child.get("font") {
                        paragraph.runs.push(self.text_use(typeface, run));
                    }
                }
                "pgNum" => self.shown.has_page_number = true,
                "fldChar" => self.field_mark(child.get("fldCharType").unwrap_or_default()),
                "instrText" => {
                    if let Some((instruction, false)) = self.open_fields.last_mut() {
                        instruction.push_str(&child.text());
                    }
                }
                "footnoteReference" => {
                    let id = child.get("id").unwrap_or_default();
                    if !self
                        .findings
                        .footnotes
                        .iter()
                        .any(|existing| existing == id)
                    {
                        self.findings.footnotes.push(id.to_owned());
                    }
                }
                "endnoteReference" => {
                    let id = child.get("id").unwrap_or_default();
                    if !self.findings.endnotes.iter().any(|existing| existing == id) {
                        self.findings.endnotes.push(id.to_owned());
                    }
                }
                "drawing" | "pict" | "object" => {
                    self.findings.figures += 1;
                    if let Some(picture) = picture(child) {
                        self.findings.pictures.push(picture);
                    }
                    self.text_boxes(child, table);
                }
                _ if child.ns() == Namespace::Compatibility => {
                    self.run_content(child, table, paragraph, run);
                }
                _ => {}
            }
        }
    }

    fn text_boxes(&mut self, node: &Node, table: Option<&Resolved>) {
        for child in visible(node) {
            if child.word() == "txbxContent" {
                self.blocks(child, table);
            } else {
                self.text_boxes(child, table);
            }
        }
    }

    fn field_mark(&mut self, kind: &str) {
        match kind {
            "begin" => self.open_fields.push((String::new(), false)),
            "separate" => {
                if let Some((_, is_at_result)) = self.open_fields.last_mut() {
                    *is_at_result = true;
                }
            }
            "end" => {
                if let Some((instruction, _)) = self.open_fields.pop() {
                    self.field(&instruction);
                }
            }
            _ => {}
        }
    }

    fn field(&mut self, instruction: &str) {
        let name = field_name(instruction);
        if name.is_empty() {
            return;
        }
        self.shown.has_page_number |= name == "PAGE";
        let mut words = instruction.split_whitespace().skip(1);
        if name == "HYPERLINK"
            && let Some(target) = words.next().filter(|word| !word.starts_with('\\'))
        {
            self.findings
                .field_links
                .push(target.trim_matches('"').to_owned());
        }
        self.findings.fields.insert(name);
    }
}

#[derive(Debug)]
pub(super) struct Picture {
    pub(super) id: String,
    pub(super) extent: (u32, u32),
    pub(super) visible: (f64, f64),
}

fn picture(node: &Node) -> Option<Picture> {
    let mut crop = None;
    let mut extent = None;
    let mut image = None;
    let mut ambiguous = false;
    node.walk(&mut |child| match (child.ns(), child.local()) {
        (Namespace::WordDrawing, "extent") => {
            let size = |key| {
                child
                    .attribute(Namespace::None, key)?
                    .parse::<u32>()
                    .ok()
                    .filter(|n| *n > 0)
            };
            ambiguous |= extent.is_some();
            extent = size("cx").zip(size("cy"));
        }
        (Namespace::Drawing, "blip") => {
            ambiguous |= image.is_some();
            image = child
                .attribute(Namespace::Relationship, "embed")
                .map(str::to_owned);
        }
        (Namespace::Drawing, "srcRect") => {
            let read_side = |key| child.attribute(Namespace::None, key).map(str::to_owned);
            ambiguous |= crop
                .replace([
                    read_side("l"),
                    read_side("r"),
                    read_side("t"),
                    read_side("b"),
                ])
                .is_some();
        }
        _ => {}
    });
    if ambiguous {
        return None;
    }
    let fraction = |index: usize| {
        let Some(value) = crop.as_ref().and_then(|sides| sides[index].as_deref()) else {
            return Some(0.0);
        };
        match value.strip_suffix('%') {
            Some(number) => Some(number.parse::<f64>().ok()? / 100.0),
            None => Some(f64::from(value.parse::<i32>().ok()?) / 100_000.0),
        }
    };
    let visible = (
        1.0 - fraction(0)? - fraction(1)?,
        1.0 - fraction(2)? - fraction(3)?,
    );
    if ![visible.0, visible.1]
        .iter()
        .all(|n| n.is_finite() && *n > 0.0)
    {
        return None;
    }
    Some(Picture {
        id: image?,
        extent: extent?,
        visible,
    })
}

fn field_name(instruction: &str) -> String {
    let name = instruction.split_whitespace().next().unwrap_or_default();
    if name.starts_with('=') {
        "FORMULA".to_owned()
    } else {
        name.to_ascii_uppercase()
    }
}

/// The children that a current version of Word shows. An alternate content element has a new
/// drawing and an old rendering of it, and only one of them counts.
fn visible(node: &Node) -> impl Iterator<Item = &Node> {
    let has_choice = node.ns() == Namespace::Compatibility
        && node.local() == "AlternateContent"
        && node.nodes().any(|child| child.local() == "Choice");
    let mut selected = false;
    node.nodes().filter(move |child| {
        if !has_choice {
            return true;
        }
        if selected || child.local() != "Choice" {
            return false;
        }
        selected = true;
        true
    })
}
