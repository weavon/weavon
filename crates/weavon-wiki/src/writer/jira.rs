//! The Jira writer. It turns the document into Jira blocks and then prints
//! them, because the text of a block depends on the blocks around it.

use crate::CrateResult as Result;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::{Attr, Block, Inline, MathType, QuoteType, Table};
use weavon_core::shared::stringify;
use weavon_core::{FormatId, LogMessage, WrapOption};

use super::Writer;
use super::tables::{expand, table_rows};

enum JiraBlock {
    /// A paragraph or raw Jira text. `lines` tells whether a paragraph has a
    /// line break of its own.
    Para {
        text: String,
        lines: bool,
    },
    /// A heading, a rule or a code block.
    Fixed(String),
    List(char, Vec<Vec<Self>>),
    Table(Vec<JiraRow>),
    Quote(Vec<Self>),
    Panel(String, Vec<Self>),
}

struct JiraRow {
    heading: bool,
    cells: Vec<Vec<JiraBlock>>,
}

enum Token {
    Word(String),
    Special(char),
    Space,
    LineBreak,
    /// Text between two marks.
    Styled(char, String),
    /// A link, an image, code or a macro.
    Object(String),
}

impl Writer<'_> {
    pub(super) fn jira(&mut self, blocks: &[Block], depth: usize) -> Result<String> {
        let blocks = self.jira_blocks(blocks, depth)?;
        let mut out = String::new();
        self.print(&mut out, &blocks, None)?;
        Ok(out)
    }

    pub(super) fn jira_inlines(&mut self, items: &[Inline], depth: usize) -> Result<String> {
        let mut tokens = Vec::new();
        self.tokens(items, depth, &mut tokens)?;
        Ok(print_tokens(&tokens))
    }

    fn jira_blocks(&mut self, blocks: &[Block], depth: usize) -> Result<Vec<JiraBlock>> {
        self.depth(depth)?;
        let mut out = Vec::new();
        for block in blocks {
            self.jira_block(block, depth, &mut out)?;
        }
        Ok(out)
    }

    fn jira_block(&mut self, block: &Block, depth: usize, out: &mut Vec<JiraBlock>) -> Result<()> {
        let result = match block {
            Block::Plain(items) | Block::Para(items) => {
                let mut tokens = Vec::new();
                self.tokens(items, depth, &mut tokens)?;
                paragraph(&tokens)
            }
            Block::LineBlock(lines) => {
                let mut tokens = Vec::new();
                for (index, line) in lines.iter().enumerate() {
                    if index > 0 {
                        tokens.push(Token::LineBreak);
                    }
                    self.tokens(line, depth, &mut tokens)?;
                }
                paragraph(&tokens)
            }
            Block::RawBlock(b) if b.0.0 == FormatId::Jira => JiraBlock::Para {
                text: b.1.to_string(),
                lines: false,
            },
            Block::RawBlock(_) => return Ok(()),
            Block::Header(b) => {
                let (level, attr, items) = &**b;
                JiraBlock::Fixed(weavon_data::concat4(
                    &weavon_data::wrap_i64("h", *level, ". {anchor:"),
                    &attr.id,
                    "}",
                    &self.jira_inlines(items, depth)?,
                ))
            }
            Block::HorizontalRule => JiraBlock::Fixed("----".into()),
            Block::CodeBlock(b) => {
                let (attr, code) = &**b;
                let text = match attr.classes.first() {
                    Some(lang) => weavon_data::concat5("{code:", lang, "}\n", code, "\n{code}"),
                    None => weavon_data::concat3("{noformat}\n", code, "{noformat}"),
                };
                out.extend(with_anchor(&attr.id, vec![JiraBlock::Fixed(text)]));
                return Ok(());
            }
            Block::BlockQuote(blocks) => JiraBlock::Quote(self.jira_blocks(blocks, depth + 1)?),
            Block::BulletList(items) => self.jira_list('*', items, depth + 1)?,
            Block::OrderedList(b) => self.jira_list('#', &b.1, depth + 1)?,
            Block::DefinitionList(terms) => {
                self.depth(depth + 1)?;
                let mut items = Vec::with_capacity(terms.len());
                for (term, definitions) in terms {
                    let term = self.jira_inlines(term, depth + 1)?;
                    let mut item = vec![paragraph(&[Token::Styled('*', term)])];
                    for definition in definitions {
                        item.append(&mut self.jira_blocks(definition, depth + 1)?);
                    }
                    items.push(item);
                }
                JiraBlock::List('*', items)
            }
            Block::Table(table) => self.jira_table(table, depth + 1)?,
            Block::Div(b) => {
                out.append(&mut self.container(&b.0, &b.1, depth + 1)?);
                return Ok(());
            }
            Block::Figure(b) => {
                out.append(&mut self.container(&b.0, &b.2, depth + 1)?);
                return Ok(());
            }
        };
        out.push(result);
        Ok(())
    }

    /// The blocks of a div or a figure. Pandoc writes no panel in a panel.
    fn container(&mut self, attr: &Attr, blocks: &[Block], depth: usize) -> Result<Vec<JiraBlock>> {
        let outer = self.jira_in_panel;
        let panel = !outer && (attr.has_class("panel") || !attr.attributes.is_empty());
        self.jira_in_panel |= panel;
        let blocks = self.jira_blocks(blocks, depth);
        self.jira_in_panel = outer;
        let blocks = with_anchor(&attr.id, blocks?);
        Ok(if panel {
            vec![JiraBlock::Panel(panel_args(attr), blocks)]
        } else {
            blocks
        })
    }

    fn jira_list(&mut self, marker: char, items: &[Vec<Block>], depth: usize) -> Result<JiraBlock> {
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            out.push(self.jira_blocks(item, depth)?);
        }
        Ok(JiraBlock::List(marker, out))
    }

    fn jira_table(&mut self, table: &Table, depth: usize) -> Result<JiraBlock> {
        self.depth(depth)?;
        let (mut heading, rows) = table_rows(table);
        let cells = expand(self, &rows, table.col_specs.len(), &mut |writer, cell| {
            writer.jira_blocks(&cell.content, depth)
        })?;
        let rows = cells
            .into_iter()
            .map(|cells| JiraRow {
                heading: std::mem::take(&mut heading),
                cells,
            })
            .collect();
        Ok(JiraBlock::Table(rows))
    }

    /// Prints blocks on lines of their own. `markers` holds the list markers
    /// of the item or the table cell that has the blocks. Jira text outside
    /// lists and cells has a blank line after a paragraph, a list or a table.
    fn print(&self, out: &mut String, blocks: &[JiraBlock], markers: Option<&str>) -> Result<()> {
        for (index, block) in blocks.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            match block {
                JiraBlock::Para { text, .. } => {
                    out.push_str(text);
                    if markers.is_none() {
                        out.push('\n');
                    }
                }
                JiraBlock::Fixed(text) => out.push_str(text),
                JiraBlock::List(marker, items) => {
                    let mut item_markers = String::from(markers.unwrap_or_default());
                    item_markers.push(*marker);
                    for (index, item) in items.iter().enumerate() {
                        if index > 0 {
                            out.push('\n');
                        }
                        if !matches!(item.first(), Some(JiraBlock::List(..))) {
                            weavon_data::push2(out, &item_markers, " ");
                        }
                        self.print(out, item, Some(&item_markers))?;
                    }
                    if markers.is_none() {
                        out.push('\n');
                    }
                }
                JiraBlock::Table(rows) => {
                    for JiraRow { heading, cells } in rows {
                        let mark = if *heading { "||" } else { "|" };
                        for cell in cells {
                            weavon_data::push2(out, mark, " ");
                            self.print(out, cell, Some(markers.unwrap_or_default()))?;
                            out.push(' ');
                        }
                        // Pandoc writes a row with no cells as a heading.
                        out.push_str(if cells.is_empty() { " ||" } else { mark });
                        out.push('\n');
                    }
                }
                JiraBlock::Quote(blocks) => {
                    if let [JiraBlock::Para { text, lines: false }] = blocks.as_slice() {
                        weavon_data::push2(out, "bq. ", text);
                    } else {
                        out.push_str("{quote}\n");
                        self.print(out, blocks, markers)?;
                        out.push_str("{quote}");
                    }
                }
                JiraBlock::Panel(args, blocks) => {
                    weavon_data::push3(out, "{panel", args, "}\n");
                    self.print(out, blocks, markers)?;
                    out.push_str("{panel}");
                }
            }
            self.output_size(out.len())?;
        }
        Ok(())
    }

    fn tokens(&mut self, items: &[Inline], depth: usize, out: &mut Vec<Token>) -> Result<()> {
        self.depth(depth)?;
        for item in items {
            match item {
                Inline::Str(text) => text_tokens(text, out),
                Inline::Space => out.push(Token::Space),
                Inline::SoftBreak if self.options.wrap_text == WrapOption::WrapPreserve => {
                    out.push(Token::LineBreak);
                }
                Inline::SoftBreak => out.push(Token::Space),
                Inline::LineBreak => out.push(Token::LineBreak),
                Inline::Emph(items) => self.styled('_', items, depth, out)?,
                Inline::Strong(items) | Inline::SmallCaps(items) => {
                    self.styled('*', items, depth, out)?;
                }
                Inline::Underline(items) => self.styled('+', items, depth, out)?,
                Inline::Strikeout(items) => self.styled('-', items, depth, out)?,
                Inline::Superscript(items) => self.styled('^', items, depth, out)?,
                Inline::Subscript(items) => self.styled('~', items, depth, out)?,
                Inline::Cite(b) => self.tokens(&b.1, depth + 1, out)?,
                Inline::Quoted(kind, items) => {
                    let mark = match kind {
                        QuoteType::DoubleQuote => "\"",
                        QuoteType::SingleQuote => "'",
                    };
                    out.push(Token::Word(mark.into()));
                    self.tokens(items, depth + 1, out)?;
                    out.push(Token::Word(mark.into()));
                }
                Inline::Code(b) => {
                    let mut code = Vec::new();
                    text_tokens(&b.1, &mut code);
                    let code = print_tokens(&code);
                    out.push(Token::Object(weavon_data::concat3("{{", &code, "}}")));
                }
                Inline::Math(kind, tex) => self.math_tokens(*kind, tex, depth, out)?,
                Inline::RawInline(b) if b.0.0 == FormatId::Jira => {
                    out.push(Token::Word(b.1.to_string()));
                }
                Inline::RawInline(_) => {}
                Inline::Link(b) => {
                    let mut label = Vec::new();
                    self.tokens(&b.1, depth + 1, &mut label)?;
                    out.push(Token::Object(link(
                        &b.0,
                        &stringify(&b.1),
                        &label,
                        &b.2.url,
                    )));
                }
                Inline::Image(b) => out.push(Token::Object(image(&b.0, &b.1, &b.2))),
                Inline::Note(blocks) => {
                    // A note inside a note has a number, but Pandoc does not
                    // write its text.
                    let count = self.notes.len();
                    let note = self.jira(blocks, depth + 1)?;
                    self.notes.truncate(count);
                    self.notes.push(note);
                    let number = self.notes.len() as u64;
                    out.push(Token::Word(weavon_data::wrap_u64("[", number, "]")));
                }
                Inline::Span(b) => {
                    let (attr, items) = &**b;
                    let color = attr.get("color");
                    let mut inner = Vec::new();
                    if !attr.id.is_empty() {
                        inner.push(Token::Object(anchor(&attr.id)));
                    }
                    self.tokens(items, depth + 1, &mut inner)?;
                    match color {
                        Some(color) => out.push(Token::Object(weavon_data::concat5(
                            "{color:",
                            color,
                            "}",
                            &print_tokens(&inner),
                            "{color}",
                        ))),
                        None => out.append(&mut inner),
                    }
                }
            }
        }
        Ok(())
    }

    fn styled(
        &mut self,
        mark: char,
        items: &[Inline],
        depth: usize,
        out: &mut Vec<Token>,
    ) -> Result<()> {
        let text = self.jira_inlines(items, depth + 1)?;
        self.output_size(text.len())?;
        out.push(Token::Styled(mark, text));
        Ok(())
    }

    fn math_tokens(
        &mut self,
        kind: MathType,
        tex: &str,
        depth: usize,
        out: &mut Vec<Token>,
    ) -> Result<()> {
        let display = kind == MathType::DisplayMath;
        if display {
            out.push(Token::LineBreak);
        }
        let remaining = self.depth_limit.saturating_sub(depth);
        match weavon_math::to_inlines(kind, tex, remaining) {
            Ok(inlines) => self.tokens(&inlines, depth, out)?,
            Err(error) => {
                self.messages.push(LogMessage::CouldNotConvertTexMath(
                    weavon_core::shared::text_from(tex),
                    error.detail(tex).into(),
                ));
                let delim = if display { "$$" } else { "$" };
                let escaped = escape_math(tex);
                out.push(Token::Word(weavon_data::concat3(delim, &escaped, delim)));
            }
        }
        if display {
            out.push(Token::LineBreak);
        }
        Ok(())
    }
}

fn paragraph(tokens: &[Token]) -> JiraBlock {
    JiraBlock::Para {
        text: print_tokens(tokens),
        lines: tokens.iter().any(|token| matches!(token, Token::LineBreak)),
    }
}

fn anchor(id: &str) -> String {
    weavon_data::concat3("{anchor:", id, "}")
}

fn with_anchor(id: &str, mut blocks: Vec<JiraBlock>) -> Vec<JiraBlock> {
    if id.is_empty() {
        return blocks;
    }
    let anchor = anchor(id);
    if let Some(JiraBlock::Para { text, .. }) = blocks.first_mut() {
        text.insert_str(0, &anchor);
    } else {
        blocks.insert_at(
            0,
            JiraBlock::Para {
                text: anchor,
                lines: false,
            },
        );
    }
    blocks
}

fn panel_args(attr: &Attr) -> String {
    if attr.attributes.is_empty() {
        return String::new();
    }
    let args: Vec<_> = (attr.attributes.iter())
        .map(|(key, value)| weavon_data::concat3(key, "=", value))
        .collect();
    weavon_data::concat2(":", &args.join("|"))
}

fn link(attr: &Attr, plain: &str, label: &[Token], url: &str) -> String {
    let same = plain == url || url.strip_prefix("mailto:") == Some(plain);
    let label = if same { &[] } else { label };
    // Raw Jira text without a character still gets a separator.
    let separator = if label.is_empty() { "" } else { "|" };
    let label = print_tokens(label);
    if attr.has_class("attachment") {
        return weavon_data::concat5("[", &label, "^", url, "]");
    }
    if let Some(card) = ["smart-card", "smart-link"]
        .into_iter()
        .find(|card| attr.has_class(card))
    {
        return weavon_data::concat_slices(&["[", &label, "|", url, "|", card, "]"]);
    }
    let user = attr.has_class("user-account") && !url.starts_with('~');
    let tilde = if user { "~" } else { "" };
    weavon_data::concat_slices(&["[", &label, separator, tilde, url, "]"])
}

fn image(attr: &Attr, alt: &[Inline], target: &weavon_ast::Target) -> String {
    if attr.has_class("thumbnail") {
        return weavon_data::concat3("!", &target.url, "|thumbnail!");
    }
    let mut args = Vec::new();
    if !target.title.is_empty() {
        args.push(weavon_data::concat2("title=", &target.title));
    }
    let alt = stringify(alt);
    if !alt.is_empty() {
        args.push(weavon_data::concat2("alt=", &alt));
    }
    args.extend((attr.attributes.iter()).map(|(key, value)| weavon_data::concat3(key, "=", value)));
    let separator = if args.is_empty() { "" } else { "|" };
    weavon_data::concat5("!", &target.url, separator, &args.join(", "), "!")
}

/// The emoticons that Pandoc escapes.
const FACES: [&str; 23] = [
    ":P",
    ":D",
    ":)",
    ":(",
    ";)",
    "(/)",
    "(x)",
    "(y)",
    "(n)",
    "(i)",
    "(off)",
    "(on)",
    "(!)",
    "(?)",
    "(+)",
    "(-)",
    "(*)",
    "(*r)",
    "(*g)",
    "(*b)",
    "(*y)",
    "(flag)",
    "(flagoff)",
];

fn is_special(ch: char) -> bool {
    "!&(*+-:;?[\\]^_{|}~".contains(ch)
}

fn text_tokens(text: &str, out: &mut Vec<Token>) {
    let text = text.trim_end_matches(' ');
    let mut word = String::new();
    let mut at = 0;
    while let Some(ch) = weavon_core::shared::str_from(text, at).chars().next() {
        let rest = weavon_core::shared::str_from(text, at);
        let face = FACES.iter().find(|face| {
            rest.strip_prefix(**face)
                .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
        });
        if let Some(face) = face {
            weavon_data::push2(&mut word, "\\", face);
            at += face.len();
            continue;
        }
        at += ch.len_utf8();
        let token = match ch {
            ' ' => {
                at += rest.len() - rest.trim_start_matches(' ').len() - 1;
                Token::Space
            }
            _ if is_special(ch) => Token::Special(ch),
            _ => {
                word.push(ch);
                continue;
            }
        };
        if !word.is_empty() {
            out.push(Token::Word(std::mem::take(&mut word)));
        }
        out.push(token);
    }
    if !word.is_empty() {
        out.push(Token::Word(word));
    }
}

/// Prints tokens with the escapes of
/// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->. Text next to a word
/// gets its marks in braces. Styled text, and the word that it takes, do not
/// count as the token before the next one.
fn print_tokens(tokens: &[Token]) -> String {
    let mut out = String::new();
    let mut before = None;
    let mut tokens = tokens.iter().peekable();
    while let Some(token) = tokens.next() {
        let next = tokens.peek().copied();
        let mut used = false;
        match token {
            Token::Word(text) | Token::Object(text) => out.push_str(text),
            Token::Space => out.push(' '),
            Token::LineBreak => out.push('\n'),
            Token::Special(ch) => print_special(*ch, before, next, &mut out),
            Token::Styled(mark, text) => {
                let word = match next {
                    Some(Token::Word(word)) if word.starts_with(char::is_alphanumeric) => {
                        Some(word)
                    }
                    _ => None,
                };
                let after_word = matches!(before, Some(Token::Word(_)));
                if after_word || word.is_some() {
                    for part in ["{", mark.encode_utf8(&mut [0; 4]), "}", text, "{"] {
                        out.push_str(part);
                    }
                    out.push(*mark);
                    out.push('}');
                } else {
                    out.push(*mark);
                    out.push_str(text);
                    out.push(*mark);
                }
                if !after_word && let Some(word) = word {
                    out.push_str(word);
                    tokens.next();
                }
                used = true;
            }
        }
        before = (!used).then_some(token);
    }
    out
}

fn print_special(ch: char, before: Option<&Token>, next: Option<&Token>, out: &mut String) {
    let plain = matches!(
        (before, next),
        (Some(Token::Word(_)), Some(Token::Word(_)))
            | (Some(Token::Space | Token::LineBreak), Some(Token::Space))
    );
    // `text_tokens` finds the faces of one item. A face can also be in two.
    let face = matches!(ch, ':' | ';')
        && matches!(next, Some(Token::Word(word)) if matches!(word.as_str(), "D" | "P" | ")"));
    let cite = ch == '?' && matches!(next, Some(Token::Special('?')));
    if ch == '\\' && !plain {
        out.push_str("&bsol;");
        return;
    }
    if matches!(ch, '{' | '}') || !plain && (face || cite || !matches!(ch, ':' | ';' | '?')) {
        out.push('\\');
    }
    out.push(ch);
}

fn escape_math(tex: &str) -> String {
    let mut out = String::new();
    for (index, ch) in tex.char_indices() {
        let rest = weavon_core::shared::str_from(tex, index);
        let previous = weavon_core::shared::str_to(tex, index).chars().next_back();
        let follows_escape =
            previous.is_some_and(|c| c.is_whitespace() || matches!(c, '{' | '}' | '('));
        if ch == '\\' && (follows_escape || previous == Some('\\') || rest.starts_with("\\\\")) {
            out.push_str("&bsol;");
            continue;
        }
        let mark = matches!(ch, '_' | '+' | '-' | '^' | '*' | '~' | '!' | '&' | '|');
        let emoticon = [
            "()", "(x)", "(X)", "(/)", "(y)", "(n)", "(i)", "(a)", "(-)", "(+)", "(!)", "(?)",
            ":P", ":D", ":)", ":(", ";)",
        ]
        .iter()
        .any(|face| rest.starts_with(face));
        let next = weavon_core::shared::str_from(rest, ch.len_utf8())
            .chars()
            .next();
        if matches!(ch, '{' | '}' | '[')
            || ch == ']' && !previous.is_some_and(char::is_whitespace)
            || mark
                && (follows_escape && !next.is_some_and(char::is_whitespace)
                    || previous.is_some_and(|c| "_+-^*~!&|".contains(c))
                    || next.is_some_and(|c| "_+-^*~!&|{}".contains(c)))
            || emoticon
        {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}
