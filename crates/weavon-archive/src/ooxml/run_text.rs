//! The logical text of WordprocessingML and DrawingML runs, and text
//! replacements that edit only the runs that they touch.
//!
//! The scanner reads the part bytes and keeps byte ranges. It does not build
//! or write an XML tree, so each byte outside an edit stays the same.

use std::fmt;
use std::ops::Range;

use weavon_core::shared::xml_scan::{self, Attributes, Kind, Scanner};

use crate::xml::{
    Splice, SpliceError, Splices, escape_xml_text, first_invalid_xml_char,
    resolve_builtin_or_char_ref,
};
use crate::zip::crc32_bytes;

/// The XML vocabulary of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Dialect {
    /// WordprocessingML: `w:r` runs with `w:t` text, `w:tab` tabs, and `w:br`
    /// breaks. The runs in `w:del` and `w:moveFrom` are deleted text, and
    /// `w:delText` and `w:instrText` are not text.
    Word,
    /// DrawingML: `a:r` runs with `a:t` text, and `a:br` breaks between runs.
    Drawing,
}

/// The element names of a [`Dialect`].
struct Vocabulary {
    paragraph: &'static str,
    run: &'static str,
    properties: &'static str,
    text: &'static str,
    /// The elements in a run that stand for one character.
    run_symbols: &'static [(&'static str, char)],
    /// The elements between runs that stand for one character.
    paragraph_symbols: &'static [(&'static str, char)],
    /// The elements whose runs are not part of the text.
    skipped: &'static [&'static str],
    /// The text element keeps leading and trailing spaces only with
    /// `xml:space="preserve"`.
    preserve_space: bool,
}

const WORD: Vocabulary = Vocabulary {
    paragraph: "w:p",
    run: "w:r",
    properties: "w:rPr",
    text: "w:t",
    run_symbols: &[("w:tab", '\t'), ("w:br", '\n')],
    paragraph_symbols: &[],
    skipped: &["w:del", "w:moveFrom"],
    preserve_space: true,
};

const DRAWING: Vocabulary = Vocabulary {
    paragraph: "a:p",
    run: "a:r",
    properties: "a:rPr",
    text: "a:t",
    run_symbols: &[],
    paragraph_symbols: &[("a:br", '\n')],
    skipped: &[],
    preserve_space: false,
};

const XML_SPACE: [char; 4] = [' ', '\t', '\n', '\r'];

impl Dialect {
    fn vocabulary(self) -> &'static Vocabulary {
        match self {
            Dialect::Word => &WORD,
            Dialect::Drawing => &DRAWING,
        }
    }
}

/// One piece of the logical text: the content of a text element, or one tab
/// or break.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPiece {
    /// The range of the piece in [`RunText::text`].
    pub text: Range<usize>,
    /// The character data between the tags of a text element, or the whole
    /// element of a tab or a break.
    pub xml_bytes: Range<usize>,
    /// The run element that holds the piece. A DrawingML break is not in a
    /// run, and this range is the break element.
    pub run_bytes: Range<usize>,
    kind: PieceKind,
    /// Pieces with the same value are adjacent text of one paragraph.
    segment: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PieceKind {
    /// The content of a text element in run `run`. `space_fix` is the range
    /// that an edit changes to add `xml:space="preserve"`, when the element
    /// needs it and does not have it.
    Text {
        run: usize,
        space_fix: Option<Range<usize>>,
    },
    /// A tab or a break in run `run`.
    RunSymbol { run: usize },
    /// A break between runs.
    ParagraphSymbol,
}

impl PieceKind {
    fn run(&self) -> Option<usize> {
        match self {
            PieceKind::Text { run, .. } | PieceKind::RunSymbol { run } => Some(*run),
            PieceKind::ParagraphSymbol => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Run {
    bytes: Range<usize>,
    /// The run holds only properties, text, tabs, and breaks, so an edit can
    /// delete the run when it deletes all of its text.
    removable: bool,
}

/// The logical text of the runs in a byte range of a part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunText {
    dialect: Dialect,
    text: String,
    pieces: Vec<RunPiece>,
    runs: Vec<Run>,
    scope: Range<usize>,
    checksum: u32,
}

/// An error from [`extract_run_text`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RunTextError {
    /// The scope is not a range of the part.
    Scope {
        /// The scope.
        scope: Range<usize>,
        /// The part length.
        len: usize,
    },
    /// The bytes at `offset` of the part are not UTF-8 or not well-formed XML.
    Syntax {
        /// The byte offset in the part.
        offset: usize,
        /// The fault.
        detail: &'static str,
    },
}

impl fmt::Display for RunTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunTextError::Scope { scope, len } => {
                write!(f, "the scope {scope:?} is not in a part of {len} bytes")
            }
            RunTextError::Syntax { offset, detail } => write!(f, "byte {offset}: {detail}"),
        }
    }
}

impl std::error::Error for RunTextError {}

/// An error from [`RunText::plan_replace`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ReplaceError {
    /// The text to find is empty.
    EmptyOld,
    /// The new text has a character that XML 1.0 does not allow, at this
    /// byte offset of the new text.
    InvalidChar {
        /// The byte offset in the new text.
        offset: usize,
    },
    /// The part is not the part that [`extract_run_text`] read.
    PartChanged,
    /// The text does not occur.
    NoMatch,
    /// The text occurs more than once, and the call asked for one match.
    ManyMatches {
        /// The number of matches.
        count: usize,
        /// The start of each match in [`RunText::text`].
        offsets: Vec<usize>,
    },
    /// Two edits of the plan overlap.
    Conflict(SpliceError),
}

impl fmt::Display for ReplaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReplaceError::EmptyOld => f.write_str("the text to find is empty"),
            ReplaceError::InvalidChar { offset } => write!(
                f,
                "the new text has a character that XML does not allow at byte {offset}"
            ),
            ReplaceError::PartChanged => {
                f.write_str("the part is not the part that the run text came from")
            }
            ReplaceError::NoMatch => f.write_str("the text does not occur"),
            ReplaceError::ManyMatches { count, .. } => {
                write!(f, "the text occurs {count} times, not once")
            }
            ReplaceError::Conflict(error) => write!(f, "the edits overlap: {error}"),
        }
    }
}

impl std::error::Error for ReplaceError {}

/// The edits of a text replacement.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ReplacePlan {
    /// The edits of the part. [`Splices::apply`] makes the new part.
    pub splices: Splices,
    /// The range of each replaced match in [`RunText::text`].
    pub matches: Vec<Range<usize>>,
}

/// Reads the logical text of the runs in `scope`, a byte range of `part`.
///
/// The scope must hold well-formed XML content: each element in it ends in
/// it. The logical text joins the text of the runs in document order. A tab
/// is `\t`, and a break is `\n`. A `\n` also separates the text of two
/// paragraphs. References are decoded. Text outside runs and the text of
/// skipped elements is not part of the logical text.
pub fn extract_run_text(
    part: &[u8],
    scope: Range<usize>,
    dialect: Dialect,
) -> Result<RunText, RunTextError> {
    let bytes = part.get(scope.clone()).ok_or(RunTextError::Scope {
        scope: scope.clone(),
        len: part.len(),
    })?;
    let source = std::str::from_utf8(bytes)
        .map_err(|error| syntax(scope.start + error.valid_up_to(), "the bytes are not UTF-8"))?;
    let base = scope.start;
    let mut scan = Scan::new(dialect.vocabulary());
    let mut scanner = Scanner::new(bytes);
    loop {
        let start = scanner.position();
        let token = scanner
            .read()
            .map_err(|error| syntax(base + start, error.message()))?;
        let body = source.get(token.body).unwrap_or_default();
        let (start, end) = (base + start, base + scanner.position());
        match token.kind {
            Kind::Eof => break,
            Kind::Start => scan.open(body, start, end)?,
            Kind::Empty => {
                scan.open(body, start, end)?;
                scan.close(end, end);
            }
            Kind::End => scan.end_tag(xml_scan::end_name(body), start, end)?,
            Kind::Text => scan.characters(body, start)?,
            Kind::CData => scan.push_text(body),
            Kind::Reference => scan.reference(body, start)?,
            Kind::Comment | Kind::Pi | Kind::Declaration | Kind::Doctype => {}
        }
    }
    if let Some(open) = scan.stack.last() {
        return Err(syntax(open.start, "the element does not end in the scope"));
    }
    let Scan {
        text,
        mut pieces,
        runs,
        ..
    } = scan;
    for piece in &mut pieces {
        if let Some(run) = piece.kind.run().and_then(|run| runs.get(run)) {
            piece.run_bytes = run.bytes.clone();
        }
    }
    Ok(RunText {
        dialect,
        text,
        pieces,
        runs,
        scope,
        checksum: crc32_bytes(bytes),
    })
}

fn syntax(offset: usize, detail: &'static str) -> RunTextError {
    RunTextError::Syntax { offset, detail }
}

/// What an open element is to the scan.
enum Role {
    Run(usize),
    Text {
        run: usize,
        content: usize,
        space_fix: Option<Range<usize>>,
        text_start: usize,
    },
    Symbol {
        ch: char,
        run: Option<usize>,
    },
    Paragraph,
    Skipped,
    Other,
}

struct Open<'s> {
    name: &'s str,
    start: usize,
    role: Role,
}

struct Scan<'s> {
    vocabulary: &'static Vocabulary,
    text: String,
    pieces: Vec<RunPiece>,
    runs: Vec<Run>,
    stack: Vec<Open<'s>>,
    /// The number of open skipped elements.
    skipped: usize,
    segment: usize,
    /// The segment of the last piece.
    text_segment: Option<usize>,
}

impl<'s> Scan<'s> {
    fn new(vocabulary: &'static Vocabulary) -> Self {
        Self {
            vocabulary,
            text: String::new(),
            pieces: Vec::new(),
            runs: Vec::new(),
            stack: Vec::new(),
            skipped: 0,
            segment: 0,
            text_segment: None,
        }
    }

    /// Returns the start of a new piece in the text. A piece in a new segment
    /// starts after a `\n`.
    fn start_piece(&mut self) -> usize {
        if self.text_segment != Some(self.segment) {
            if self.text_segment.is_some() {
                self.text.push('\n');
            }
            self.text_segment = Some(self.segment);
        }
        self.text.len()
    }

    fn in_text(&self) -> bool {
        matches!(
            self.stack.last(),
            Some(Open {
                role: Role::Text { .. },
                ..
            })
        )
    }

    /// Starts the element of the start tag `body` at `start..end`.
    fn open(&mut self, body: &'s str, start: usize, end: usize) -> Result<(), RunTextError> {
        let words = self.vocabulary;
        let (name, _) = xml_scan::split_name(body);
        let parent_run = match self.stack.last() {
            Some(Open {
                role: Role::Run(run),
                ..
            }) => Some(*run),
            _ => None,
        };
        let parent_paragraph = matches!(
            self.stack.last(),
            Some(Open {
                role: Role::Paragraph,
                ..
            })
        );
        let run_symbol = symbol(words.run_symbols, name);
        if self.skipped == 0
            && let Some(run) = parent_run.and_then(|run| self.runs.get_mut(run))
            && !(name == words.properties || name == words.text || run_symbol.is_some())
        {
            run.removable = false;
        }
        let role = if words.skipped.contains(&name) {
            self.skipped += 1;
            Role::Skipped
        } else if self.skipped > 0 {
            Role::Other
        } else if name == words.paragraph {
            self.segment += 1;
            Role::Paragraph
        } else if name == words.run {
            self.runs.push(Run {
                bytes: start..start,
                removable: true,
            });
            Role::Run(self.runs.len() - 1)
        } else if let Some(run) = parent_run {
            if name == words.text {
                Role::Text {
                    run,
                    content: end,
                    space_fix: self.space_fix(body, name, start)?,
                    text_start: self.start_piece(),
                }
            } else if let Some(ch) = run_symbol {
                Role::Symbol { ch, run: Some(run) }
            } else {
                Role::Other
            }
        } else if let Some(ch) = symbol(words.paragraph_symbols, name)
            && parent_paragraph
        {
            Role::Symbol { ch, run: None }
        } else {
            Role::Other
        };
        self.stack.push(Open { name, start, role });
        Ok(())
    }

    /// Returns the range that an edit changes to add `xml:space="preserve"`
    /// to the start tag `body` at `start`, or `None` when the tag does not
    /// need it.
    fn space_fix(
        &self,
        body: &str,
        name: &str,
        start: usize,
    ) -> Result<Option<Range<usize>>, RunTextError> {
        if !self.vocabulary.preserve_space {
            return Ok(None);
        }
        let body_start = start + 1;
        let mut attributes = Attributes::new(body, name.len());
        loop {
            let attribute = attributes
                .read()
                .map_err(|error| syntax(body_start + error.at, "the attribute is not valid"))?;
            let Some(attribute) = attribute else {
                let at = body_start + name.len();
                return Ok(Some(at..at));
            };
            if attribute.name != "xml:space" {
                continue;
            }
            if attribute.value == "preserve" {
                return Ok(None);
            }
            let after_name = attribute.at + attribute.name.len();
            let quote = body
                .get(after_name..)
                .and_then(|rest| rest.find(['"', '\'']))
                .unwrap_or_default();
            let value = body_start + after_name + quote + 1;
            return Ok(Some(value..value + attribute.value.len()));
        }
    }

    fn end_tag(&mut self, name: &str, start: usize, end: usize) -> Result<(), RunTextError> {
        match self.stack.last() {
            Some(open) if open.name == name => {
                self.close(start, end);
                Ok(())
            }
            Some(_) => Err(syntax(start, "the end tag does not match the start tag")),
            None => Err(syntax(start, "the end tag has no start tag in the scope")),
        }
    }

    /// Ends the open element. Its end tag is at `tag_start..end`.
    fn close(&mut self, tag_start: usize, end: usize) {
        let Some(open) = self.stack.pop() else {
            return;
        };
        let segment = self.segment;
        match open.role {
            Role::Run(run) => {
                if let Some(run) = self.runs.get_mut(run) {
                    run.bytes = open.start..end;
                }
            }
            Role::Paragraph => self.segment += 1,
            Role::Skipped => self.skipped = self.skipped.saturating_sub(1),
            Role::Text {
                run,
                content,
                space_fix,
                text_start,
            } => {
                if self.text.len() > text_start {
                    self.pieces.push(RunPiece {
                        text: text_start..self.text.len(),
                        xml_bytes: content..tag_start,
                        run_bytes: open.start..end,
                        kind: PieceKind::Text { run, space_fix },
                        segment,
                    });
                }
            }
            Role::Symbol { ch, run } => {
                let text_start = self.start_piece();
                self.text.push(ch);
                self.pieces.push(RunPiece {
                    text: text_start..self.text.len(),
                    xml_bytes: open.start..end,
                    run_bytes: open.start..end,
                    kind: run.map_or(PieceKind::ParagraphSymbol, |run| PieceKind::RunSymbol {
                        run,
                    }),
                    segment,
                });
            }
            Role::Other => {}
        }
    }

    fn characters(&mut self, body: &str, start: usize) -> Result<(), RunTextError> {
        if !self.in_text() {
            return Ok(());
        }
        if let Some(at) = body.find('&') {
            return Err(syntax(start + at, "the & does not start a reference"));
        }
        self.text.push_str(body);
        Ok(())
    }

    fn push_text(&mut self, body: &str) {
        if self.in_text() {
            self.text.push_str(body);
        }
    }

    fn reference(&mut self, name: &str, start: usize) -> Result<(), RunTextError> {
        if !self.in_text() {
            return Ok(());
        }
        match resolve_builtin_or_char_ref(name) {
            Some(Ok(text)) => {
                self.text.push_str(&text);
                Ok(())
            }
            _ => Err(syntax(
                start,
                "the reference is not a predefined entity or a character reference",
            )),
        }
    }
}

fn symbol(symbols: &[(&str, char)], name: &str) -> Option<char> {
    symbols
        .iter()
        .find(|(symbol, _)| *symbol == name)
        .map(|&(_, ch)| ch)
}

/// The part of a piece that one match replaces. The new text goes in at the
/// first piece of the match.
#[derive(Debug, Clone)]
struct Cut {
    range: Range<usize>,
    insert: bool,
}

impl RunText {
    /// Returns the logical text. A `\n` separates the text of two paragraphs.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the pieces of the logical text in document order.
    pub fn pieces(&self) -> &[RunPiece] {
        &self.pieces
    }

    /// Plans the replacement of `old` with `new` in the logical text of
    /// `part`, the part that [`extract_run_text`] read.
    ///
    /// A match can cross run boundaries but not paragraph boundaries. With
    /// `all` false, `old` must occur exactly once. The new text goes into the
    /// first piece of each match, so it takes the formatting of that run. The
    /// plan removes the rest of the match from the other pieces, and deletes
    /// each run that it leaves with no text when the run has only properties,
    /// text, tabs, and breaks. Each byte outside the edited runs stays the
    /// same.
    pub fn plan_replace(
        &self,
        part: &[u8],
        old: &str,
        new: &str,
        all: bool,
    ) -> Result<ReplacePlan, ReplaceError> {
        if old.is_empty() {
            return Err(ReplaceError::EmptyOld);
        }
        if let Some((offset, _)) = first_invalid_xml_char(new) {
            return Err(ReplaceError::InvalidChar { offset });
        }
        if part.get(self.scope.clone()).map(crc32_bytes) != Some(self.checksum) {
            return Err(ReplaceError::PartChanged);
        }
        let matches = self.find(old);
        match matches.len() {
            0 => return Err(ReplaceError::NoMatch),
            1 => {}
            count if !all => {
                return Err(ReplaceError::ManyMatches {
                    count,
                    offsets: matches.iter().map(|found| found.start).collect(),
                });
            }
            _ => {}
        }
        let splices = self
            .splices(part, &matches, new)
            .map_err(ReplaceError::Conflict)?;
        Ok(ReplacePlan { splices, matches })
    }

    fn find(&self, old: &str) -> Vec<Range<usize>> {
        self.pieces
            .chunk_by(|a, b| a.segment == b.segment)
            .flat_map(|segment| {
                let start = segment.first().map_or(0, |piece| piece.text.start);
                let end = segment.last().map_or(0, |piece| piece.text.end);
                let text = self.text.get(start..end).unwrap_or_default();
                text.match_indices(old)
                    .map(move |(at, _)| start + at..start + at + old.len())
            })
            .collect()
    }

    fn splices(
        &self,
        part: &[u8],
        matches: &[Range<usize>],
        new: &str,
    ) -> Result<Splices, SpliceError> {
        let mut cuts: Vec<Vec<Cut>> = vec![Vec::new(); self.pieces.len()];
        for found in matches {
            let first = self
                .pieces
                .partition_point(|piece| piece.text.end <= found.start);
            let touched = self.pieces.iter().zip(&mut cuts).skip(first);
            for (idx, (piece, cuts)) in touched.enumerate() {
                if piece.text.start >= found.end {
                    break;
                }
                cuts.push(Cut {
                    range: found.start.max(piece.text.start)..found.end.min(piece.text.end),
                    insert: idx == 0 && !new.is_empty(),
                });
            }
        }
        let mut emptied: Vec<Option<bool>> = vec![None; self.runs.len()];
        for (piece, cuts) in self.pieces.iter().zip(&cuts) {
            let cut: usize = cuts.iter().map(|cut| cut.range.len()).sum();
            let gone = cut == piece.text.len() && !cuts.iter().any(|cut| cut.insert);
            if let Some(slot) = piece.kind.run().and_then(|run| emptied.get_mut(run)) {
                *slot = Some(slot.unwrap_or(true) && gone);
            }
        }
        let deleted: Vec<bool> = self
            .runs
            .iter()
            .zip(&emptied)
            .map(|(run, emptied)| run.removable && *emptied == Some(true))
            .collect();

        let words = self.dialect.vocabulary();
        let mut splices = Splices::new(part.len());
        for (run, _) in self
            .runs
            .iter()
            .zip(&deleted)
            .filter(|(_, deleted)| **deleted)
        {
            splices.push(Splice {
                range: run.bytes.clone(),
                bytes: Vec::new(),
            })?;
        }
        for (piece, cuts) in self.pieces.iter().zip(&cuts) {
            let in_deleted_run = piece
                .kind
                .run()
                .is_some_and(|run| deleted.get(run) == Some(&true));
            if cuts.is_empty() || in_deleted_run {
                continue;
            }
            let insert = if cuts.iter().any(|cut| cut.insert) {
                new
            } else {
                ""
            };
            let element = match &piece.kind {
                PieceKind::Text { space_fix, .. } => {
                    self.text_splices(part, piece, cuts, new, space_fix.as_ref(), &mut splices)?;
                    continue;
                }
                PieceKind::RunSymbol { .. } if !insert.is_empty() => self.text_element(insert),
                PieceKind::ParagraphSymbol if !insert.is_empty() => {
                    format!(
                        "<{run}>{}</{run}>",
                        self.text_element(insert),
                        run = words.run
                    )
                }
                PieceKind::RunSymbol { .. } | PieceKind::ParagraphSymbol => String::new(),
            };
            splices.push(Splice {
                range: piece.xml_bytes.clone(),
                bytes: element.into_bytes(),
            })?;
        }
        Ok(splices)
    }

    /// Adds the edits of the text piece `piece` for `cuts`.
    fn text_splices(
        &self,
        part: &[u8],
        piece: &RunPiece,
        cuts: &[Cut],
        new: &str,
        space_fix: Option<&Range<usize>>,
        splices: &mut Splices,
    ) -> Result<(), SpliceError> {
        let mut edited = String::new();
        let mut kept = piece.text.start;
        for cut in cuts {
            edited.push_str(self.text.get(kept..cut.range.start).unwrap_or_default());
            if cut.insert {
                edited.push_str(new);
            }
            kept = cut.range.end;
        }
        edited.push_str(self.text.get(kept..piece.text.end).unwrap_or_default());

        let content = part.get(piece.xml_bytes.clone()).unwrap_or_default();
        if content.contains(&b'<') {
            splices.push(Splice {
                range: piece.xml_bytes.clone(),
                bytes: escape(&edited),
            })?;
        } else {
            for cut in cuts {
                let at = |logical: usize| {
                    piece.xml_bytes.start + xml_offset(content, logical - piece.text.start)
                };
                splices.push(Splice {
                    range: at(cut.range.start)..at(cut.range.end),
                    bytes: if cut.insert { escape(new) } else { Vec::new() },
                })?;
            }
        }
        if let Some(fix) = space_fix
            && (edited.starts_with(XML_SPACE) || edited.ends_with(XML_SPACE))
        {
            let bytes = if fix.is_empty() {
                &b" xml:space=\"preserve\""[..]
            } else {
                b"preserve"
            };
            splices.push(Splice {
                range: fix.clone(),
                bytes: bytes.to_vec(),
            })?;
        }
        Ok(())
    }

    /// Returns a text element with the text `text`.
    fn text_element(&self, text: &str) -> String {
        let words = self.dialect.vocabulary();
        let space =
            if words.preserve_space && (text.starts_with(XML_SPACE) || text.ends_with(XML_SPACE)) {
                " xml:space=\"preserve\""
            } else {
                ""
            };
        let mut element = format!("<{}{space}>", words.text);
        escape_xml_text(text, &mut element);
        element.push_str(&format!("</{}>", words.text));
        element
    }
}

fn escape(text: &str) -> Vec<u8> {
    let mut out = String::with_capacity(text.len());
    escape_xml_text(text, &mut out);
    out.into_bytes()
}

/// Returns the byte offset in the character data `content` of the logical
/// offset `logical`. Each reference in `content` is one character of the
/// logical text, and each other byte is one byte.
fn xml_offset(content: &[u8], logical: usize) -> usize {
    let (mut xml, mut text) = (0, 0);
    while text < logical {
        let Some(rest) = content.get(xml..).filter(|rest| !rest.is_empty()) else {
            break;
        };
        let reference = rest.strip_prefix(b"&").and_then(|after| {
            let len = after.iter().position(|&b| b == b';')?;
            let name = std::str::from_utf8(after.get(..len)?).ok()?;
            let decoded = resolve_builtin_or_char_ref(name)?.ok()?;
            Some((len + 2, decoded.len()))
        });
        let (xml_len, text_len) = reference.unwrap_or((1, 1));
        xml += xml_len;
        text += text_len;
    }
    xml
}

#[cfg(test)]
mod tests;
