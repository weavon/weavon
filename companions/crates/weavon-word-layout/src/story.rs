use super::*;
use crate::{
    anchors::Drawing,
    breaker::Line,
    fields::is_live,
    notes::Notes,
    replay_driver::Book,
    shaping::{Break, Builder, Content, Host, Live, Object},
    style_cascade::{Alignment, Face, Para, Styles},
    xml::{El, Parts},
};
use alloc::{boxed::Box, collections::BTreeMap, string::ToString};
use core::ops::Range;
use weavon_office_layout_rules::{
    fields::Instruction,
    tabs_lists::{LabelAlignment, TabKind},
    units::Twips,
};

/// Text or an object of the document that the layout leaves out.
///
/// A layout that leaves something out has the freshness `pending` in its RFC 13 record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedContent {
    /// The local name of the element, such as `txbxContent` or `pict`.
    pub element: String,
    /// The number of these elements.
    pub count: u64,
    /// The number of characters of text in them.
    pub characters: u64,
}
/// Elements that show something also when they hold no text.
const OBJECTS: [&str; 5] = ["pict", "object", "altChunk", "subDoc", "contentPart"];

pub(crate) enum Block<'a> {
    Paragraph(Box<Paragraph<'a>>),
    Table(Box<Table<'a>>),
    /// The end of a section.
    Section,
}
/// A field and the place in the paragraph where its result ends.
pub(crate) struct Field<'a> {
    pub at: usize,
    pub instruction: Instruction,
    pub cached: String,
    /// The face of a `PAGE` result, which a header measures again for each page.
    pub page_face: Option<Box<Face<'a>>>,
}
pub(crate) struct Anchor {
    pub at: usize,
    pub id: i64,
    pub drawing: Drawing,
}
pub(crate) struct Paragraph<'a> {
    pub para: Para<'a>,
    pub content: Content,
    /// The line box of the paragraph mark.
    pub mark: LineBox,
    /// Whether the mark adds to the height of a last line that has text.
    pub mark_counts: bool,
    pub anchors: BoundedVec<Anchor>,
    pub bookmarks: BoundedVec<(usize, &'a str)>,
    /// The places of the footnote references and the indexes of their notes.
    pub notes: BoundedVec<(usize, usize)>,
    pub fields: BoundedVec<Field<'a>>,
    /// The text without the list label, for a table of contents.
    pub heading: String,
    pub number: String,
}
impl Paragraph<'_> {
    /// The items of a line in a list that is in the order of the text. The end of the text
    /// belongs to the last line.
    pub fn span<T>(&self, line: &Line, items: &[T], at: impl Fn(&T) -> usize) -> Range<usize> {
        let tokens = &self.content.tokens;
        let before = |token: usize| {
            let place = tokens[token].start;
            items.partition_point(|item| at(item) < place)
        };
        let start = if line.start == 0 {
            0
        } else {
            before(line.start)
        };
        let end = if line.end >= tokens.len() {
            items.len()
        } else {
            before(line.end)
        };
        start..end
    }
    /// The places and the indexes of the notes that a line refers to.
    pub fn notes_of(&self, line: &Line) -> &[(usize, usize)] {
        &self.notes[self.span(line, &self.notes, |note| note.0)]
    }
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Merge {
    #[default]
    None,
    /// The first cell of a merged cell, with the number of its rows.
    First(usize),
    Continued,
}
pub(crate) struct Cell<'a> {
    pub props: El<'a>,
    pub span: usize,
    pub merge: Merge,
    pub blocks: BoundedVec<Block<'a>>,
    pub paint: Digest32,
}
pub(crate) struct Row<'a> {
    pub props: El<'a>,
    pub skipped: usize,
    pub cells: BoundedVec<Cell<'a>>,
}
pub(crate) struct Table<'a> {
    /// The table properties of the style chain and of the table itself, the strongest one last.
    pub props: BoundedVec<El<'a>>,
    pub grid: BoundedVec<Twips>,
    pub rows: BoundedVec<Row<'a>>,
    pub paint: Digest32,
}

/// A field whose end has not come yet.
struct Open {
    code: String,
    /// Whether the result has started.
    result: bool,
    start: usize,
    cached: String,
    /// Whether the field began in this paragraph.
    here: bool,
}
impl Open {
    fn new(code: String, result: bool, start: usize) -> Self {
        Self {
            result,
            code,
            start,
            cached: String::new(),
            here: true,
        }
    }
}
/// The inline content of a paragraph while the walker reads it.
struct Inline<'a> {
    builder: Builder<'a>,
    face: Face<'a>,
    align: Option<Alignment>,
    /// An equation on a line of its own came last.
    displayed: bool,
    trailing_empty: bool,
    anchors: BoundedVec<Anchor>,
    bookmarks: BoundedVec<(usize, &'a str)>,
    notes: BoundedVec<(usize, usize)>,
    fields: BoundedVec<Field<'a>>,
}
/// Reads every story of the document: the body, cells, notes, headers and footers.
pub(crate) struct Walker<'a, 's> {
    pub parts: &'a Parts<'a>,
    pub styles: Styles<'a>,
    pub host: Host<'s>,
    pub port: &'s mut dyn DrawingMlPort,
    pub notes: Notes<'a>,
    gaps: BTreeMap<&'a str, (u64, u64)>,
    part: &'a str,
    /// Whether the walker reads the body outside its tables.
    body: bool,
    /// The note whose text the walker reads.
    note: Option<usize>,
    open: BoundedVec<Open>,
    bookmarks: BoundedVec<&'a str>,
}
impl<'a, 's> Walker<'a, 's> {
    pub fn new(
        parts: &'a Parts<'a>,
        host: Host<'s>,
        port: &'s mut dyn DrawingMlPort,
        sections: Vec<El<'a>>,
        f: &mut Fuel,
    ) -> Result<Self> {
        Ok(Self {
            parts,
            styles: Styles::new(parts, f)?,
            host,
            port,
            notes: Notes::new(parts, sections, f)?,
            gaps: BTreeMap::new(),
            part: parts.main,
            body: true,
            note: None,
            open: BoundedVec::new(),
            bookmarks: BoundedVec::new(),
        })
    }
    /// Reads the whole document.
    pub fn read(mut self, f: &mut Fuel) -> Result<(Book<'a>, Host<'s>)> {
        let parts = self.parts;
        let root = parts.get(parts.main);
        if root.name() != "document" || !root.is_word() {
            return Err(WordLayoutError::Invalid("document root"));
        }
        let body = root.child("body");
        if !body.is_word() {
            return Err(WordLayoutError::Invalid("document body"));
        }
        let mut blocks = BoundedVec::new();
        self.blocks(body, "", &mut blocks, f)?;
        let mut headers = BTreeMap::new();
        for at in 0..self.notes.sections.len() {
            for link in self.notes.sections[at].children() {
                f.step(1)?;
                if !matches!(link.name(), "headerReference" | "footerReference") {
                    continue;
                }
                let target = link.attr("id").and_then(|id| parts.target(parts.main, id));
                if let Some(path) = target
                    && !headers.contains_key(path)
                {
                    f.reserve(128)?;
                    headers.insert(path, self.story(parts.get(path), path, None, f)?);
                }
            }
        }
        let separator = self.notes.separator;
        let separator = self.story(separator, parts.path("footnotes"), None, f)?;
        let book = Book {
            body: blocks,
            separator,
            headers,
            gaps: self.gaps(),
            notes: self.notes,
        };
        Ok((book, self.host))
    }
    fn gaps(&self) -> Vec<SkippedContent> {
        let gap = |(name, &(count, characters)): (&&str, &(u64, u64))| SkippedContent {
            element: name.to_string(),
            count,
            characters,
        };
        self.gaps.iter().map(gap).collect()
    }
    fn skip(&mut self, e: El<'a>, f: &mut Fuel) -> Result<()> {
        let mut characters = 0;
        for t in e.subtree() {
            f.step(1)?;
            if t.name() == "t" {
                let text = t.text();
                f.step(text.len())?;
                characters += text.chars().count() as u64;
            }
        }
        if characters > 0 || OBJECTS.contains(&e.name()) {
            self.gap(e.name(), characters, f)?;
        }
        Ok(())
    }
    fn gap(&mut self, name: &'a str, characters: u64, f: &mut Fuel) -> Result<()> {
        f.reserve(256)?;
        let gap = self.gaps.entry(name).or_default();
        gap.0 += 1;
        gap.1 += characters;
        Ok(())
    }
    /// Reads a story that has its own part and its own fields.
    pub fn story(
        &mut self,
        root: El<'a>,
        part: &'a str,
        note: Option<usize>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<Block<'a>>> {
        let open = core::mem::take(&mut self.open);
        let part = core::mem::replace(&mut self.part, part);
        let note = core::mem::replace(&mut self.note, note);
        let body = core::mem::replace(&mut self.body, false);
        let mut blocks = BoundedVec::new();
        self.blocks(root, "", &mut blocks, f)?;
        self.open = open;
        self.part = part;
        self.note = note;
        self.body = body;
        Ok(blocks)
    }
    pub fn blocks(
        &mut self,
        parent: El<'a>,
        table: &'a str,
        out: &mut BoundedVec<Block<'a>>,
        f: &mut Fuel,
    ) -> Result<()> {
        nested(f, |f| {
            for e in parent.children() {
                f.step(1)?;
                if out.len() >= 1_000_000 {
                    return Err(WordLayoutError::Invalid("block count"));
                }
                match e.name() {
                    "p" if e.is_word() => {
                        let p = self.paragraph(e, table, f)?;
                        f.reserve(core::mem::size_of::<Paragraph<'_>>())?;
                        out.push(Block::Paragraph(Box::new(p)), f)?;
                        if self.body && e.child("pPr").child("sectPr").present() {
                            out.push(Block::Section, f)?;
                            self.notes.next_section();
                        }
                    }
                    "oMath" | "oMathPara" if e.is_math() => {
                        let p = self.paragraph(e, table, f)?;
                        f.reserve(core::mem::size_of::<Paragraph<'_>>())?;
                        out.push(Block::Paragraph(Box::new(p)), f)?;
                    }
                    "tbl" if e.is_word() => {
                        let t = self.table(e, f)?;
                        f.reserve(core::mem::size_of::<Table<'_>>())?;
                        out.push(Block::Table(Box::new(t)), f)?;
                    }
                    "AlternateContent" => self.blocks(e.alternate(f)?, table, out, f)?,
                    "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => {
                        self.blocks(e, table, out, f)?
                    }
                    "bookmarkStart" => {
                        if let Some(name) = e.attr("name") {
                            self.bookmarks.push(name, f)?;
                        }
                    }
                    "del" | "moveFrom" | "sectPr" => {}
                    _ => self.skip(e, f)?,
                }
            }
            Ok(())
        })
    }
    pub fn paragraph(&mut self, e: El<'a>, table: &'a str, f: &mut Fuel) -> Result<Paragraph<'a>> {
        let (mut para, face, mark) = self.styles.paragraph(e.child("pPr"), table, f)?;
        let mut line = Inline {
            builder: Builder::default(),
            face,
            align: None,
            displayed: false,
            trailing_empty: false,
            anchors: BoundedVec::new(),
            bookmarks: BoundedVec::new(),
            notes: BoundedVec::new(),
            fields: BoundedVec::new(),
        };
        while let Some(name) = self.bookmarks.pop() {
            line.bookmarks.push((0, name), f)?;
        }
        let mut number = String::new();
        if let Some(label) = self.styles.label(&para, mark, f)? {
            line.builder.text(&label.text, label.face, f)?;
            line.builder.mark_label(label.align);
            line.builder.text(label.suffix, label.face, f)?;
            number = label.text;
        } else {
            line.builder.mark_label(LabelAlignment::Left);
        }
        let text = line.builder.position();
        if e.is_math() {
            self.equation(&mut line, e, f)?;
        } else {
            self.inline(&mut line, e, f)?;
        }
        for open in self.open.iter_mut() {
            if open.result {
                open.cached += &line.builder.plain_text(open.start, f)?;
                open.cached.push('\n');
            }
            open.start = 0;
            open.here = false;
        }
        if let Some(align) = line.align {
            para.align = align;
        }
        let heading = line.builder.plain_text(text, f)?;
        let own_line = match line.builder.ends_with_break() {
            Some(Break::Page) => self.host.compat.split_mark,
            Some(Break::Line | Break::Column) => true,
            None => false,
        };
        if own_line {
            line.builder.mark(mark, f)?;
        }
        let content = line.builder.finish(&para, &mut self.host, f)?;
        Ok(Paragraph {
            mark: self.host.bounds(&mark.style(' ', false), f)?,
            mark_counts: para.explicit_mark || line.trailing_empty,
            content,
            para,
            anchors: line.anchors,
            bookmarks: line.bookmarks,
            notes: line.notes,
            fields: line.fields,
            heading,
            number,
        })
    }
    /// Whether the text here belongs to a field code and does not show.
    fn in_code(&self) -> bool {
        self.open.iter().any(|open| !open.result)
    }
    fn inline(&mut self, line: &mut Inline<'a>, parent: El<'a>, f: &mut Fuel) -> Result<()> {
        nested(f, |f| {
            for e in parent.children() {
                f.step(1)?;
                match e.name() {
                    "r" if e.is_word() => self.run(line, e, f)?,
                    "bookmarkStart" => {
                        if let Some(name) = e.attr("name") {
                            line.bookmarks.push((line.builder.position(), name), f)?;
                        }
                    }
                    "oMath" | "oMathPara" if e.is_math() => self.equation(line, e, f)?,
                    "fldSimple" => {
                        let code = e.attr("instr").unwrap_or("");
                        reserve(f, code.len() + 1, 2)?;
                        let start = line.builder.position();
                        self.open
                            .push(Open::new(code.to_string(), true, start), f)?;
                        self.inline(line, e, f)?;
                        self.end_field(line, line.face, f)?;
                    }
                    "dir" | "bdo" => {
                        let right = e.val() == Some("rtl");
                        let control = match (e.name(), right) {
                            ("dir", false) => "\u{202a}",
                            ("dir", true) => "\u{202b}",
                            (_, false) => "\u{202d}",
                            (_, true) => "\u{202e}",
                        };
                        line.builder.text(control, line.face, f)?;
                        self.inline(line, e, f)?;
                        line.builder.text("\u{202c}", line.face, f)?;
                    }
                    "AlternateContent" => self.inline(line, e.alternate(f)?, f)?,
                    "p" | "ins" | "moveTo" | "hyperlink" | "sdt" | "sdtContent" | "smartTag"
                    | "customXml" => self.inline(line, e, f)?,
                    "del" | "moveFrom" => {}
                    _ => self.skip(e, f)?,
                }
            }
            Ok(())
        })
    }
    fn text(
        &mut self,
        line: &mut Inline<'a>,
        text: &str,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        if self.in_code() {
            if let Some(open) = self.open.last_mut().filter(|open| open.result) {
                reserve(f, text.len(), 2)?;
                open.cached.push_str(text);
            }
            return Ok(());
        }
        self.leave_display(line, face, f)?;
        line.builder.text(text, face, f)
    }
    fn leave_display(&mut self, line: &mut Inline<'a>, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        if core::mem::take(&mut line.displayed) {
            line.builder.hard(Break::Line, face, f)?;
        }
        Ok(())
    }
    fn run(&mut self, line: &mut Inline<'a>, run: El<'a>, f: &mut Fuel) -> Result<()> {
        let face = self.styles.run(line.face, run.child("rPr"), f)?;
        let start = line.builder.position();
        self.run_content(line, run, face, f)?;
        if !face.hidden {
            line.trailing_empty = line.builder.position() == start;
        }
        Ok(())
    }
    fn run_content(
        &mut self,
        line: &mut Inline<'a>,
        run: El<'a>,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        nested(f, |f| {
            for e in run.children() {
                f.step(1)?;
                match e.name() {
                    "fldChar" => match e.attr("fldCharType") {
                        Some("begin") => {
                            let start = line.builder.position();
                            self.open.push(Open::new(String::new(), false, start), f)?;
                        }
                        Some("separate") => {
                            if let Some(open) = self.open.last_mut() {
                                open.result = true;
                                open.start = line.builder.position();
                                open.here = true;
                            }
                        }
                        _ => self.end_field(line, face, f)?,
                    },
                    "instrText" => {
                        if let Some(open) = self.open.last_mut().filter(|open| !open.result) {
                            let text = e.text();
                            reserve(f, text.len(), 2)?;
                            open.code.push_str(&text);
                        }
                    }
                    "AlternateContent" => self.run_content(line, e.alternate(f)?, face, f)?,
                    _ if face.hidden => {}
                    "t" => self.text(line, &e.text(), face, f)?,
                    "tab" => self.text(line, "\t", face, f)?,
                    "noBreakHyphen" => self.text(line, "\u{2011}", face, f)?,
                    "softHyphen" => self.text(line, "\u{ad}", face, f)?,
                    "sym" => {
                        let code = u32::from_str_radix(e.attr("char").unwrap_or(""), 16);
                        if let Some(c) = code.ok().and_then(char::from_u32) {
                            let font = e.attr("font");
                            let face = font.map_or(face, |font| face.with_font(font));
                            self.text(line, c.encode_utf8(&mut [0; 4]), face, f)?;
                        }
                    }
                    "ruby" => {
                        self.inline(line, e.child("rubyBase"), f)?;
                        self.skip(e.child("rt"), f)?;
                    }
                    _ if self.in_code() => {}
                    "br" | "cr" => {
                        let kind = match e.attr("type") {
                            Some("page") => Break::Page,
                            Some("column") => Break::Column,
                            _ => Break::Line,
                        };
                        line.displayed = false;
                        line.builder.hard(kind, face, f)?;
                    }
                    "ptab" => {
                        let kind = match e.attr("alignment") {
                            Some("center") => TabKind::Center,
                            Some("right") => TabKind::Right,
                            _ => TabKind::Left,
                        };
                        let indented = e.attr("relativeTo") == Some("indent");
                        line.builder.place(kind, indented, face, f)?;
                    }
                    "pgNum" => {
                        let start = line.builder.position();
                        self.open.push(Open::new("PAGE".into(), true, start), f)?;
                        self.end_field(line, face, f)?;
                    }
                    "drawing" => self.drawing(line, e, face, f)?,
                    "footnoteReference" | "endnoteReference" => self.reference(line, e, face, f)?,
                    "footnoteRef" | "endnoteRef" => {
                        if let Some(note) = self.note {
                            self.note_label(line, note, face, f)?;
                        }
                    }
                    _ => self.skip(e, f)?,
                }
            }
            Ok(())
        })
    }
    fn end_field(&mut self, line: &mut Inline<'a>, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        let Some(mut open) = self.open.pop() else {
            return Ok(());
        };
        if self.in_code() {
            if let Some(outer) = self.open.last_mut() {
                let quote = if open.cached.contains(' ') { "\"" } else { "" };
                reserve(f, open.cached.len() + 2, 2)?;
                for part in [quote, &open.cached, quote] {
                    outer.code.push_str(part);
                }
            }
            return Ok(());
        }
        f.step(open.code.len() + 1)?;
        reserve(f, open.code.len() + 1, 64)?;
        let instruction = Instruction::parse(&open.code).unwrap_or_default();
        let start = open.start;
        let live = is_live(&instruction.name);
        let cut = if live && open.here {
            line.builder.cut(if open.result {
                start
            } else {
                line.builder.position()
            })
        } else {
            None
        };
        let mut page_face = None;
        if let Some((text, own)) = cut {
            let face = own.unwrap_or(face);
            let shown = if text.is_empty() { "1" } else { &text };
            let mut object = label(&mut self.host, shown, face, f)?;
            object.kind = AtomKind::Field;
            object.live = Some(Live::Field(line.fields.len()));
            let first = shown.chars().next().unwrap_or('1');
            self.leave_display(line, face, f)?;
            line.builder.object(object, first, face, f)?;
            if instruction.name == "PAGE" {
                f.reserve(core::mem::size_of::<Face<'_>>())?;
                page_face = Some(Box::new(face));
            }
            open.cached = text;
        } else if open.result {
            open.cached += &line.builder.plain_text(start, f)?;
        }
        let at = line.builder.position().saturating_sub(1);
        for inner in line
            .fields
            .iter_mut()
            .rev()
            .take_while(|inner| inner.at > at)
        {
            f.step(1)?;
            inner.at = at;
        }
        let field = Field {
            at,
            instruction,
            cached: open.cached,
            page_face,
        };
        line.fields.push(field, f).map_err(WordLayoutError::Budget)
    }
    fn note_label(
        &mut self,
        line: &mut Inline<'a>,
        note: usize,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        let text = &self.notes.items[note].label;
        let Some(first) = text.chars().next() else {
            return Ok(());
        };
        let text = text.clone();
        let mut object = label(&mut self.host, &text, face, f)?;
        object.live = Some(Live::Note(note));
        line.builder.object(object, first, face, f)
    }
    fn reference(
        &mut self,
        line: &mut Inline<'a>,
        e: El<'a>,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        let end = e.name() == "endnoteReference";
        let Some(body) = self.notes.find(end, e.num("id", 0)) else {
            return self.gap(e.name(), 0, f);
        };
        if self.part != self.parts.main {
            return self.skip(body, f);
        }
        let custom = e.flag("customMarkFollows", false);
        let note = self.notes.count(end, custom, f)?;
        self.note_label(line, note, face, f)?;
        let at = line.builder.position().saturating_sub(1);
        if !end {
            line.notes.push((at, note), f)?;
        }
        let part = self.parts.path(if end { "endnotes" } else { "footnotes" });
        let blocks = self.story(body, part, Some(note), f)?;
        self.notes.items[note].blocks = blocks;
        Ok(())
    }
    fn equation(&mut self, line: &mut Inline<'a>, e: El<'a>, f: &mut Fuel) -> Result<()> {
        if self.in_code() {
            return Ok(());
        }
        let displayed = e.name() == "oMathPara";
        if displayed && line.builder.position() > 0 || line.displayed {
            line.builder.hard(Break::Line, line.face, f)?;
        }
        if displayed {
            line.align = Some(match e.child("oMathParaPr").child("jc").val() {
                Some("left") => Alignment::Start,
                Some("right") => Alignment::End,
                _ => Alignment::Center,
            });
        }
        line.displayed = displayed;
        let size = Sp(sp(line.face.size()));
        let shape = omml::equation(e, size, &mut self.host, f)?;
        f.step(e.raw().len())?;
        let object = Object {
            kind: AtomKind::Math,
            text: e.content(f)?,
            width: shape.width_sp.0,
            bounds: LineBox {
                above: pts(shape.ascent_sp.0),
                below: pts(shape.descent_sp.0),
            },
            paint: Sha256::digest(e.raw().as_bytes()),
            live: None,
        };
        line.builder.object(object, '\u{fffc}', line.face, f)
    }
    fn drawing(
        &mut self,
        line: &mut Inline<'a>,
        e: El<'a>,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        let mut characters = 0;
        let mut boxes = 0;
        for inner in e.subtree() {
            f.step(1)?;
            if inner.name() == "txbxContent" {
                boxes += 1;
            } else if inner.name() == "t" && inner.is_word() {
                characters += inner.text().chars().count() as u64;
            }
        }
        if boxes > 0 {
            self.gap("txbxContent", characters, f)?;
        }
        for item in e.children() {
            f.step(1)?;
            if !matches!(item.name(), "anchor" | "inline") {
                continue;
            }
            let drawing = Drawing::read(item, self.parts, self.part, self.port, f)?;
            if item.name() == "anchor" {
                let anchor = Anchor {
                    at: line.builder.position(),
                    id: item.child("docPr").num("id", 0),
                    drawing,
                };
                line.anchors.push(anchor, f)?;
                continue;
            }
            let (width, height) = drawing.size();
            let object = Object {
                kind: AtomKind::Drawing,
                text: String::new(),
                width,
                bounds: LineBox {
                    above: pts(height),
                    below: 0.,
                },
                paint: drawing.paint,
                live: None,
            };
            self.leave_display(line, face, f)?;
            line.builder.object(object, '\u{fffc}', face, f)?;
        }
        Ok(())
    }
    fn table(&mut self, e: El<'a>, f: &mut Fuel) -> Result<Table<'a>> {
        let own = e.child("tblPr");
        let style = own.child("tblStyle").val().unwrap_or(self.styles.table);
        let mut props = self.styles.table_props(style, f)?;
        props.push(own, f)?;
        let mut grid = BoundedVec::new();
        for column in e.child("tblGrid").children() {
            f.step(1)?;
            if column.name() == "gridCol" {
                grid.push(Twips(column.twips("w").unwrap_or(0)), f)?;
            }
        }
        if grid.len() > 63 {
            return Err(WordLayoutError::Invalid("table columns"));
        }
        let mut rows = BoundedVec::new();
        let body = core::mem::replace(&mut self.body, false);
        self.rows(e, style, &mut rows, f)?;
        self.body = body;
        self.merge(&mut rows, f)?;
        f.step(e.raw().len())?;
        Ok(Table {
            props,
            grid,
            rows,
            paint: Sha256::digest(e.raw().as_bytes()),
        })
    }
    fn rows(
        &mut self,
        parent: El<'a>,
        style: &'a str,
        out: &mut BoundedVec<Row<'a>>,
        f: &mut Fuel,
    ) -> Result<()> {
        nested(f, |f| {
            for e in parent.children() {
                f.step(1)?;
                match e.name() {
                    "tr" if e.child("trPr").child("del").present() => {}
                    "tr" => {
                        let props = e.child("trPr");
                        let skipped = props.child("gridBefore").num("val", 0).max(0) as usize;
                        let mut cells = BoundedVec::new();
                        self.cells(e, style, &mut cells, f)?;
                        let columns = cells
                            .iter()
                            .fold(skipped, |n, c: &Cell<'_>| n.saturating_add(c.span));
                        if columns > 63 {
                            return Err(WordLayoutError::Invalid("table columns"));
                        }
                        let row = Row {
                            props,
                            skipped,
                            cells,
                        };
                        out.push(row, f)?;
                    }
                    "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => {
                        self.rows(e, style, out, f)?
                    }
                    "AlternateContent" => self.rows(e.alternate(f)?, style, out, f)?,
                    "del" | "moveFrom" => {}
                    _ => self.skip(e, f)?,
                }
            }
            Ok(())
        })
    }
    fn cells(
        &mut self,
        parent: El<'a>,
        style: &'a str,
        out: &mut BoundedVec<Cell<'a>>,
        f: &mut Fuel,
    ) -> Result<()> {
        nested(f, |f| {
            for e in parent.children() {
                f.step(1)?;
                match e.name() {
                    "tc" => {
                        let props = e.child("tcPr");
                        let mut blocks = BoundedVec::new();
                        self.blocks(e, style, &mut blocks, f)?;
                        f.step(e.raw().len())?;
                        let merge = props.child("vMerge");
                        let cell = Cell {
                            props,
                            span: props.child("gridSpan").num("val", 1).max(1) as usize,
                            merge: match merge.val() {
                                Some("restart") => Merge::First(1),
                                _ if merge.present() => Merge::Continued,
                                _ => Merge::None,
                            },
                            blocks,
                            paint: Sha256::digest(e.raw().as_bytes()),
                        };
                        out.push(cell, f)?;
                    }
                    "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => {
                        self.cells(e, style, out, f)?
                    }
                    "AlternateContent" => self.cells(e.alternate(f)?, style, out, f)?,
                    "del" | "moveFrom" => {}
                    _ => self.skip(e, f)?,
                }
            }
            Ok(())
        })
    }
    /// Counts the rows of each merged cell. A cell that continues nothing stands alone.
    fn merge(&mut self, rows: &mut [Row<'a>], f: &mut Fuel) -> Result<()> {
        let mut above: [Option<(usize, usize)>; 64] = [None; 64];
        for at in 0..rows.len() {
            let mut column = rows[at].skipped;
            let mut next = [None; 64];
            for i in 0..rows[at].cells.len() {
                f.step(1)?;
                let cell = &mut rows[at].cells[i];
                let here = column;
                column += cell.span;
                match (cell.merge, above[here]) {
                    (Merge::First(_), _) => next[here] = Some((at, i)),
                    (Merge::Continued, Some((row, first))) => {
                        let hidden = characters(&cell.blocks);
                        next[here] = above[here];
                        if let Merge::First(count) = &mut rows[row].cells[first].merge {
                            *count += 1;
                        }
                        if hidden > 0 {
                            self.gap("vMerge", hidden, f)?;
                        }
                    }
                    (Merge::Continued, None) => cell.merge = Merge::None,
                    (Merge::None, _) => {}
                }
            }
            above = next;
        }
        Ok(())
    }
}
/// Measures a short text as one object.
fn label(host: &mut Host<'_>, text: &str, face: Face<'_>, f: &mut Fuel) -> Result<Object> {
    let mut builder = Builder::default();
    builder.text(text, face, f)?;
    let content = builder.finish(&Para::default(), host, f)?;
    let mut paint = Sha256::new();
    let mut bounds = None;
    let mut width = 0i64;
    for token in &content.tokens {
        f.step(1)?;
        paint.update(token.paint.as_bytes());
        let own = content.metrics[token.metrics].0;
        bounds = Some(bounds.map_or(own, |all: LineBox| all.union(own)));
        width = width.saturating_add(token.width);
    }
    Ok(Object {
        kind: AtomKind::Text,
        text: content.text,
        width: width.min(MAX_LENGTH),
        bounds: bounds.unwrap_or_default(),
        paint: paint.finalize(),
        live: None,
    })
}

/// Measures the `PAGE` fields of a header or a footer again for the number of its page.
pub(crate) fn set_page(
    host: &mut Host<'_>,
    blocks: &mut [Block<'_>],
    number: &str,
    f: &mut Fuel,
) -> Result<()> {
    for block in blocks {
        f.step(1)?;
        match block {
            Block::Paragraph(p) => {
                for i in 0..p.content.tokens.len() {
                    f.step(1)?;
                    let crate::shaping::Show::Object(at) = p.content.tokens[i].show else {
                        continue;
                    };
                    let Some(Live::Field(field)) = p.content.objects[at].live else {
                        continue;
                    };
                    if let Some(face) = &p.fields[field].page_face {
                        let object = label(host, number, **face, f)?;
                        let old = &mut p.content.objects[at];
                        (old.width, old.paint) = (object.width, object.paint);
                        let token = &mut p.content.tokens[i];
                        (token.width, token.paint) = (object.width, object.paint);
                    }
                }
            }
            Block::Table(table) => {
                for row in table.rows.iter_mut() {
                    for cell in row.cells.iter_mut() {
                        set_page(host, &mut cell.blocks, number, f)?;
                    }
                }
            }
            Block::Section => {}
        }
    }
    Ok(())
}
/// The number of characters of text in blocks that do not show.
fn characters(blocks: &[Block<'_>]) -> u64 {
    let mut count = 0;
    for block in blocks {
        count += match block {
            Block::Paragraph(p) => p.heading.chars().count() as u64,
            Block::Table(table) => {
                let cells = table.rows.iter().flat_map(|row| row.cells.iter());
                cells.map(|cell| characters(&cell.blocks)).sum()
            }
            Block::Section => 0,
        };
    }
    count
}
