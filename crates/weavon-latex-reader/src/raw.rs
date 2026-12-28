//! Raw TeX in the text of another format, as the Markdown reader of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> reads it: the extent of a command or an environment, the
//! commands that make a raw block, and the macros of `latex_macros`. The
//! rules were found with Pandoc as a black box.

use weavon_core::shared::is_haskell_alpha;
mod graphicspath;

pub use graphicspath::{
    RawUse, graphicspath_folders, graphicspath_folders_by_use, graphicspath_folders_within,
};

use std::time::Instant;

use weavon_ast::Text;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::IntoText;
use weavon_core::{CancelToken, Context, Extension, Extensions, Limits};

use crate::parse::translations::caption_term;
use crate::parse::{self, Cold, MacroState, R, new_parser};

/// The longest text that one call reads. A longer raw TeX text is no raw TeX.
const MAX_RAW_LENGTH: usize = 1 << 20;

/// How Pandoc reads a command of raw TeX in Markdown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommandClass {
    /// Only a block: it ends a paragraph, also in the middle of a line
    /// (`\section`, `\item`).
    Block,
    /// A block at the start of a block, and inline content in a paragraph
    /// (`\newpage`).
    BlockOrInline,
    /// Inline content of the LaTeX reader (`\emph`), never a block.
    Inline,
    /// A command that the LaTeX reader does not know: a block when it ends
    /// its line at the start of a block.
    Unknown,
}

/// The kind of a raw TeX text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawKind {
    /// A command with its arguments.
    Command(CommandClass),
    /// A macro definition, such as `\newcommand`.
    Definition,
    /// `\begin{name}` to `\end{name}`. A math environment stays inline in
    /// a paragraph.
    Environment {
        /// The environment is a math environment, such as `align`.
        math: bool,
    },
}

/// A raw TeX text at the start of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawTex {
    /// The number of bytes of the text that the raw TeX uses.
    pub len: usize,
    /// The raw TeX: the first `len` bytes of the text.
    pub text: Text,
    /// The kind of the raw TeX.
    pub kind: RawKind,
}

/// Returns the class of the command `name` (without the backslash). A
/// `\rule` and a `\centerline` can also be inline content: their arguments
/// decide, so the [`RawKind`] of the raw TeX gives the class of one use.
pub fn command_class(name: &str) -> CommandClass {
    if parse::is_block_only(name)
        || matches!(
            name,
            "titleformat" | "write" | "par" | "rule" | "centerline"
        )
    {
        CommandClass::Block
    } else if weavon_ast::is_name!(
        name,
        "newpage"
            | "clearpage"
            | "cleardoublepage"
            | "pagebreak"
            | "vspace"
            | "bigskip"
            | "medskip"
            | "smallskip"
    ) {
        CommandClass::BlockOrInline
    } else if !parse::is_unknown_command(name) || matches!(name, "noindent" | "ifstrequal" | "hl") {
        CommandClass::Inline
    } else {
        CommandClass::Unknown
    }
}

/// Reads the raw TeX at the start of `text`, which starts with a backslash
/// and a letter: a command with its arguments, a definition or an
/// environment. Returns `None` when Pandoc reads the text as text: an
/// environment without its end, `\end`, or an argument group without its
/// closing brace.
pub fn raw_tex_inline(text: &str) -> Option<RawTex> {
    raw_tex_inline_until(text, &mut || true)
}

/// Does the work of [`raw_tex_inline`] and calls `can_read` at the start of
/// each argument group and option, and again while it reads a long one.
/// Returns `None` when `can_read` returns `false`.
pub fn raw_tex_inline_until(text: &str, can_read: &mut dyn FnMut() -> bool) -> Option<RawTex> {
    raw_tex_inline_reading(text, false, can_read)
}

/// Does the work of [`raw_tex_inline_until`], and an option of the command
/// can span a blank line. The Markdown reader needs this form, because
/// Pandoc reads the option of a raw TeX command in Markdown on to a `]` in
/// a later paragraph.
pub fn raw_tex_inline_across_blank_lines_until(
    text: &str,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<RawTex> {
    raw_tex_inline_reading(text, true, can_read)
}

fn raw_tex_inline_reading(
    text: &str,
    option_blank_lines: bool,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<RawTex> {
    let mut stopped = false;
    let mut can_read = || {
        stopped = stopped || !can_read();
        !stopped
    };
    let raw = raw_tex_with_letters(
        bounded(text),
        false,
        false,
        option_blank_lines,
        &mut can_read,
    );
    raw.filter(|_| !stopped)
}

fn raw_tex_with_letters(
    text: &str,
    at_letter: bool,
    in_block: bool,
    option_blank_lines: bool,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<RawTex> {
    let name = control_word(text, at_letter)?;
    let mut scan = Scan::new(text, 1 + name.len(), can_read);
    scan.at_letter = at_letter;
    scan.option_blank_lines = option_blank_lines;
    let kind = match name {
        "begin" => return environment(text),
        "end" => return None,
        _ if parse::is_definition(name) => {
            scan.definition(name)?;
            RawKind::Definition
        }
        _ => {
            let mut class = command_class(name);
            scan.spaces();
            scan.star();
            scan.overlays();
            match name {
                "titleformat" => scan.title_format()?,
                "parbox" => scan.parbox()?,
                "write" => scan.write_stream()?,
                "graphicspath" => scan.graphicspath()?,
                "centerline" => {
                    scan.required_arguments(1)?;
                    class = CommandClass::BlockOrInline;
                }
                "rule" if in_block || scan.rule_is_block() => scan.required_arguments(2)?,
                "rule" => {
                    scan.rule_inline()?;
                    class = CommandClass::BlockOrInline;
                }
                "expandafter" if scan.group_is_open() => return None,
                "par" => {
                    scan.spaces();
                    scan.options_with_spaces();
                }
                _ if class == CommandClass::Inline => scan.known_arguments(name)?,
                _ => {
                    let require_first_group = class == CommandClass::Block
                        && !weavon_ast::is_name!(
                            name,
                            "item"
                                | "maketitle"
                                | "bibliographystyle"
                                | "usepackage"
                                | "listoffigures"
                                | "listoftables"
                                | "raggedright"
                                | "include"
                                | "ExplSyntaxOn"
                                | "ExplSyntaxOff"
                        );
                    scan.unknown_arguments(require_first_group)?;
                }
            }
            RawKind::Command(class)
        }
    };
    Some(RawTex {
        len: scan.pos,
        text: scan.out,
        kind,
    })
}

/// Reads the raw TeX block of commands at the start of `text`, the lines of
/// a paragraph. The commands are separated by spaces and single line ends.
/// The block ends at the end of a line, or before text on a line. A command
/// of class `Unknown` with text after it on its line is no part of the block.
/// Returns the number of bytes that the block uses and its text, without
/// white space at the ends.
pub fn raw_tex_block(text: &str) -> Option<(usize, Text)> {
    raw_tex_block_until(text, &mut || true)
}

/// Does the work of [`raw_tex_block`] and calls `can_read` before each
/// command and as [`raw_tex_inline_until`] does. Returns `None` when `can_read`
/// returns `false`.
pub fn raw_tex_block_until(
    text: &str,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<(usize, Text)> {
    let mut stopped = false;
    let mut can_read = || {
        stopped = stopped || !can_read();
        !stopped
    };
    let text = bounded(text);
    let mut pos = 0;
    // The end of the last command in `text`, and the length of `out` there.
    let mut end = 0;
    let mut kept = 0;
    let mut out = Text::default();
    // The last `end` and `kept` where text can follow the block on its line.
    let mut settled = None;
    let mut needs_line_end = false;
    let mut at_letter = false;
    loop {
        if !can_read() {
            return None;
        }
        let rest = text.get(pos..)?;
        let scanned = raw_tex_with_letters(rest, at_letter, true, false, &mut can_read);
        let (len, raw, block) = match scanned {
            Some(RawTex {
                len,
                text,
                kind: RawKind::Command(class),
            }) if class != CommandClass::Inline => (len, text, class != CommandClass::Unknown),
            Some(RawTex {
                len,
                text,
                kind: RawKind::Definition,
            }) => (len, text, true),
            // Pandoc reads a control symbol such as `\1` as a part of the block
            // only after a command of class `Unknown` on the same line.
            None if needs_line_end && command_name(rest).is_none() => {
                let Some(symbol) = rest
                    .chars()
                    .nth(1)
                    .filter(|c| !c.is_whitespace() && *c != '\\')
                else {
                    break;
                };
                let len = 1 + symbol.len_utf8();
                (len, rest.get(..len)?.into_text(), false)
            }
            _ => break,
        };
        match control_word(rest, at_letter) {
            Some("makeatletter") => at_letter = true,
            Some("makeatother") => at_letter = false,
            _ => {}
        }
        let source = rest.get(..len)?;
        end = pos + source.trim_end_matches([' ', '\t']).len();
        out.push_str(&raw);
        kept = out.trim_end_matches([' ', '\t']).len();
        pos += len;
        needs_line_end |= !block;
        if !needs_line_end {
            settled = Some((end, kept));
        }
        // The gap to the next command: spaces and at most one line end.
        let after = text.get(pos..)?;
        let mut gap = after.len() - after.trim_start_matches([' ', '\t']).len();
        if after.get(gap..)?.starts_with('\n') {
            settled = Some((end, kept));
            needs_line_end = false;
            gap += 1;
            let next = after.get(gap..)?;
            gap += next.len() - next.trim_start_matches([' ', '\t']).len();
        } else if needs_line_end && gap > 0 {
            break;
        }
        if !after.get(gap..)?.starts_with('\\') {
            break;
        }
        out.push_str(after.get(..gap)?);
        pos += gap;
    }
    if stopped || out.is_empty() {
        return None;
    }
    out.truncate(kept);
    let line_rest = text.get(end..)?.split('\n').next().unwrap_or("");
    if !line_rest.trim_matches([' ', '\t']).is_empty() {
        let (end, kept) = settled?;
        out.truncate(kept);
        return Some((end, out));
    }
    Some((end, out))
}

/// Returns the name of the control word at the start of `text`.
fn command_name(text: &str) -> Option<&str> {
    control_word(text, false)
}

fn control_word(text: &str, at_letter: bool) -> Option<&str> {
    let rest = text.strip_prefix('\\')?;
    let len = rest
        .find(|c: char| !(is_haskell_alpha(c) || at_letter && c == '@'))
        .unwrap_or(rest.len());
    rest.get(..len).filter(|name| !name.is_empty())
}

fn bounded(text: &str) -> &str {
    if text.len() <= MAX_RAW_LENGTH {
        return text;
    }
    let mut end = MAX_RAW_LENGTH;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.at(..end)
}

/// `\begin{name}` to the first `\end{name}` after it.
fn environment(text: &str) -> Option<RawTex> {
    let rest = text.strip_prefix("\\begin{")?;
    let close = rest.find('}')?;
    let name = rest.get(..close)?;
    if name.is_empty() || name.contains(['\n', '{', '\\']) {
        return None;
    }
    let body_start = "\\begin{".len() + close + 1;
    let end_marker = weavon_ast::join_text!("\\end{", name, "}");
    let end = text.get(body_start..)?.find(&end_marker)? + body_start + end_marker.len();
    Some(RawTex {
        len: end,
        text: text.get(..end)?.into_text(),
        kind: RawKind::Environment {
            math: parse::is_inline_environment(name),
        },
    })
}

/// The argument reader of one command.
struct Scan<'t, 'c> {
    text: &'t str,
    pos: usize,
    out: Text,
    at_letter: bool,
    option_blank_lines: bool,
    can_read: &'c mut dyn FnMut() -> bool,
}

impl<'t, 'c> Scan<'t, 'c> {
    fn new(text: &'t str, pos: usize, can_read: &'c mut dyn FnMut() -> bool) -> Self {
        Scan {
            text,
            pos,
            out: text.get(..pos).unwrap_or("").into_text(),
            at_letter: false,
            option_blank_lines: false,
            can_read,
        }
    }

    fn rest(&self) -> &'t str {
        self.text.get(self.pos..).unwrap_or("")
    }

    fn take(&mut self, len: usize) {
        let part = self.rest().get(..len).unwrap_or("");
        self.out.push_str(part);
        self.pos += part.len();
    }

    /// Skips spaces and tabs on the line.
    fn spaces(&mut self) {
        let rest = self.rest();
        self.take(rest.len() - rest.trim_start_matches([' ', '\t']).len());
    }

    fn star(&mut self) {
        if self.rest().starts_with('*') {
            self.take(1);
        }
    }

    fn overlays(&mut self) {
        while let Some(rest) = self.rest().strip_prefix('<') {
            let Some(end) = rest.find(['<', '>', '\n', '\r']) else {
                break;
            };
            if rest.as_bytes().copy_at(end) != b'>' {
                break;
            }
            self.take(end + 2);
            self.spaces();
        }
    }

    /// The length of the brace group at the start, with its braces.
    fn group_len(&mut self) -> Option<usize> {
        closing(self.rest(), '{', '}', None, self.can_read)
    }

    /// The length of the option at the start, with its brackets. An option
    /// does not span a blank line, unless the caller allows it.
    fn option_len(&mut self) -> Option<usize> {
        closing_option(self.rest(), self.option_blank_lines, self.can_read)
    }

    /// Options, a dimension if present, then adjacent argument groups.
    /// Stops before an unclosed group unless `require_first_group` is set and
    /// no group has been read yet.
    fn unknown_arguments(&mut self, require_first_group: bool) -> Option<()> {
        self.options_with_spaces();
        self.take(dimension_len(self.rest()));
        let mut groups = 0usize;
        while self.rest().starts_with('{') {
            let Some(len) = self.group_len() else {
                if require_first_group && groups == 0 {
                    return None;
                }
                break;
            };
            self.take(len);
            groups += 1;
        }
        Some(())
    }

    fn options_with_spaces(&mut self) {
        while let Some(len) = self.option_len() {
            self.take(len);
            self.spaces();
        }
    }

    /// The arguments of a command that the LaTeX reader knows: options
    /// without the spaces after them, then a fixed number of arguments, each
    /// a group or one token. A group
    /// without its end makes the command text, except for an accent, which
    /// then stands alone. A command without arguments takes no option,
    /// except `\footnotemark`, and keeps the empty groups after it.
    fn known_arguments(&mut self, name: &str) -> Option<()> {
        let accent = name.chars().count() == 1;
        let count = argument_count(name);
        if count > 0 || name == "footnotemark" {
            while let Some(len) = self.option_len() {
                self.take(len);
            }
        }
        if count == 0 {
            while self.rest().starts_with("{}") {
                self.take(2);
            }
        }
        for k in 0..count {
            if k > 0 {
                self.spaces();
            }
            let rest = self.rest();
            match rest.chars().next() {
                Some('{') if accent && self.group_len().is_none() => return Some(()),
                Some('{') => self.known_group()?,
                Some('\\') => {
                    let len = control_word(rest, self.at_letter).map_or_else(
                        || 1 + rest.chars().nth(1).map_or(0, char::len_utf8),
                        |name| 1 + name.len(),
                    );
                    self.take(len);
                }
                Some('#') if rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit) => {
                    return None;
                }
                Some(c) if !c.is_whitespace() && c != '}' => self.take(c.len_utf8()),
                _ => return Some(()),
            }
        }
        Some(())
    }

    fn known_group(&mut self) -> Option<()> {
        let len = self.group_len()?;
        if has_parameter(self.rest().get(..len)?) {
            return None;
        }
        self.take(len);
        Some(())
    }

    fn parbox(&mut self) -> Option<()> {
        self.options_with_spaces();
        self.known_group()?;
        self.spaces();
        self.known_group()
    }

    /// The length of the spaces, line ends and comments at the start.
    fn gap_len(&self) -> usize {
        let mut rest = self.rest();
        let len = rest.len();
        loop {
            rest = rest.trim_start_matches([' ', '\t', '\n']);
            let Some(comment) = rest.strip_prefix('%') else {
                return len - rest.len();
            };
            rest = comment.trim_start_matches(|c| c != '\n');
        }
    }

    /// True when a group without its end follows.
    fn group_is_open(&mut self) -> bool {
        self.rest().starts_with('{') && self.group_len().is_none()
    }

    fn required_arguments(&mut self, count: usize) -> Option<()> {
        self.options_with_spaces();
        for _ in 0..count {
            self.take(self.gap_len());
            let rest = self.rest();
            match rest.chars().next() {
                Some('{') => self.known_group()?,
                Some('\\') => {
                    let len = control_word(rest, self.at_letter).map_or_else(
                        || 1 + rest.chars().nth(1).map_or(0, char::len_utf8),
                        |name| 1 + name.len(),
                    );
                    self.take(len);
                }
                Some('#') if rest.as_bytes().get(1).is_some_and(u8::is_ascii_digit) => {
                    return None;
                }
                Some(c) if !c.is_whitespace() && c != '}' => self.take(c.len_utf8()),
                _ => return None,
            }
        }
        Some(())
    }

    /// True when Pandoc ends the paragraph at this `\rule`: its width is a
    /// line width or is not in braces.
    fn rule_is_block(&mut self) -> bool {
        let (pos, len) = (self.pos, self.out.len());
        self.options_with_spaces();
        self.take(self.gap_len());
        let group = self.group_len().and_then(|len| self.rest().get(..len));
        let is_block = match group {
            Some(width) => parse::text_holds_line_width(width),
            None => !self.rest().starts_with('{'),
        };
        self.pos = pos;
        self.out.truncate(len);
        is_block
    }

    fn rule_inline(&mut self) -> Option<()> {
        self.options_with_spaces();
        let mut groups = 0usize;
        while self.rest().starts_with('{') {
            let len = self.group_len()?;
            self.take(len);
            groups += 1;
        }
        (groups > 0).then_some(())
    }

    fn title_format(&mut self) -> Option<()> {
        self.known_group()?;
        if let Some(len) = self.option_len() {
            self.take(len);
        }
        for _ in 0..4 {
            self.known_group()?;
        }
        if let Some(len) = self.option_len() {
            self.take(len);
        }
        Some(())
    }

    fn write_stream(&mut self) -> Option<()> {
        let digits = self.rest().bytes().take_while(u8::is_ascii_digit).count();
        self.take(digits);
        let len = self.group_len()?;
        self.take(len);
        Some(())
    }

    fn graphicspath(&mut self) -> Option<()> {
        self.spaces();
        if self.rest().starts_with('\n') {
            self.take(1);
        }
        self.spaces();
        let len = self.group_len()?;
        let mut folders = self.rest().get(1..len - 1)?;
        loop {
            folders = folders.trim_start();
            if folders.is_empty() {
                break;
            }
            folders = match folders.strip_prefix('%') {
                Some(comment) => comment.split_once('\n').map_or("", |(_, after)| after),
                None => folders.get(closing(folders, '{', '}', None, self.can_read)?..)?,
            };
        }
        self.take(len);
        Some(())
    }

    /// A macro definition: the name, the parameter text or options, and
    /// the groups of the body.
    fn definition(&mut self, name: &str) -> Option<()> {
        self.spaces();
        weavon_ast::match_name! { name,
            "def" | "gdef" | "edef" | "xdef" => {
                let rest = self.rest();
                let defined = control_word(rest, self.at_letter)?;
                self.take(1 + defined.len());
                let rest = self.rest();
                let open = rest.find(['{', '\n'])?;
                if !rest.get(open..)?.starts_with('{') {
                    return None;
                }
                self.take(open);
                let len = self.group_len()?;
                self.take(len);
            },
            "let" => {
                let rest = self.rest();
                let defined = control_word(rest, self.at_letter)?;
                self.take(1 + defined.len());
                self.spaces();
                if self.rest().starts_with('=') {
                    self.take(1);
                    self.spaces();
                }
                let rest = self.rest();
                let len = control_word(rest, self.at_letter).map_or_else(
                    || rest.chars().next().map_or(0, char::len_utf8),
                    |name| 1 + name.len(),
                );
                if len == 0 {
                    return None;
                }
                self.take(len);
            },
            "global" => return None,
            _ => {
                self.star();
                let groups = weavon_ast::match_name! { name,
                    "NewDocumentEnvironment"
                    | "RenewDocumentEnvironment"
                    | "DeclareDocumentEnvironment"
                    | "ProvideDocumentEnvironment" => 4,
                    "newenvironment" | "renewenvironment" => 3,
                    _ => if name.ends_with("DocumentCommand") { 3 } else { 2 },
                };
                let mut found = 0;
                if let Some(defined) = control_word(self.rest(), self.at_letter) {
                    self.take(1 + defined.len());
                    found = 1;
                }
                while found < groups {
                    if name.ends_with("CommandCopy") {
                        self.spaces();
                        if let Some(target) = command_name(self.rest()) {
                            self.take(1 + target.len());
                            found += 1;
                            continue;
                        }
                    }
                    self.spaces_before(['{', '['])?;
                    let rest = self.rest();
                    if rest.starts_with('[') {
                        let len = self.option_len()?;
                        self.take(len);
                    } else {
                        let len = self.group_len()?;
                        self.take(len);
                        found += 1;
                    }
                }
            }
        }
        Some(())
    }

    /// Skips spaces when one of `next` follows them.
    fn spaces_before(&mut self, next: [char; 2]) -> Option<()> {
        let rest = self.rest();
        let trimmed = rest.trim_start_matches([' ', '\t', '\n']);
        if !trimmed.starts_with(next) {
            return None;
        }
        self.take(rest.len() - trimmed.len());
        Some(())
    }
}

/// The number of arguments of a command of class `Inline`.
fn argument_count(name: &str) -> usize {
    if caption_term(name).is_some() || parse::letter_symbol(name).is_some() {
        return 0;
    }
    weavon_ast::match_name! { name,
        "ifstrequal" => 4,
        "foreignlanguage" | "hyphenquote" | "href" | "textcolor" | "colorbox" | "hyperlink"
        | "hypertarget" | "texorpdfstring" | "foreignquote" => 2,
        "em" | "it" | "itshape" | "sl" | "slshape" | "bf" | "bfseries" | "tt" | "ttfamily"
        | "scshape" | "rm" | "noindent" | "today" | "ldots" | "dots" | "LaTeX" | "TeX"
        | "newline" | "small" | "footnotesize" | "large" | "Large" | "tiny" | "scriptsize"
        | "normalsize" | "huge" | "LARGE" | "Huge" | "hfill" | "vfill" | "footnotemark" => 0,
        _ => 1,
    }
}

/// The length of an optional numeric argument of an unknown command.
fn dimension_len(text: &str) -> usize {
    let number = text.strip_prefix('-').unwrap_or(text);
    let integer = number.bytes().take_while(u8::is_ascii_digit).count();
    let fraction = number.at(integer..).strip_prefix('.').map_or(0, |rest| {
        rest.bytes().take_while(u8::is_ascii_digit).count()
    });
    if integer == 0 && fraction == 0 {
        return 0;
    }
    let end = integer + if fraction > 0 { 1 + fraction } else { 0 };
    let unit = number.at(end..);
    let unit = unit.at(..unit
        .find(|c: char| !is_haskell_alpha(c))
        .unwrap_or(unit.len()));
    if unit.is_empty()
        || weavon_ast::is_name!(
            unit,
            "pt" | "pc" | "in" | "bp" | "cm" | "mm" | "dd" | "cc" | "sp" | "em" | "ex" | "mu"
        )
    {
        text.len() - number.len() + end + unit.len()
    } else {
        0
    }
}

fn has_parameter(group: &str) -> bool {
    let mut chars = group.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                chars.next();
            }
            '%' => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        break;
                    }
                }
            }
            '#' if chars.peek().is_some_and(char::is_ascii_digit) => return true,
            _ => {}
        }
    }
    false
}

/// The length of the option at the start of `text`, with its brackets.
/// Returns `None` when the option has no end, when it has a blank line in
/// it and `blank_lines` is false, or when `can_read` returns `false`.
fn closing_option(
    text: &str,
    blank_lines: bool,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<usize> {
    closing(text, '[', ']', Some(!blank_lines), can_read)
}

/// The length of the group from `open` at the start of `text` to its
/// closing character, with escapes and nested braces. Returns `None` when the
/// group has no end, when an option has a blank line in it, or when `can_read`
/// returns `false`. The `option` value is `Some(true)` for an option that
/// stops at a blank line, `Some(false)` for an option that spans blank
/// lines, and `None` for a brace group.
fn closing(
    text: &str,
    open: char,
    close: char,
    option: Option<bool>,
    can_read: &mut dyn FnMut() -> bool,
) -> Option<usize> {
    if !text.starts_with(open) {
        return None;
    }
    let mut next_look = 0;
    let mut depth = 0usize;
    let mut braces = 0usize;
    let mut chars = text.char_indices();
    let mut blank_line = false;
    while let Some((i, c)) = chars.next() {
        if i >= next_look {
            if !can_read() {
                return None;
            }
            next_look = i + 64;
        }
        match c {
            '\\' => {
                chars.next();
            }
            '\n' if option == Some(true) => {
                if blank_line {
                    return None;
                }
                blank_line = true;
                continue;
            }
            '{' if option.is_some() => braces += 1,
            '}' if option.is_some() => braces = braces.checked_sub(1)?,
            c if c == open => depth += 1,
            c if c == close && (option.is_none() || braces == 0) => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + c.len_utf8());
                }
            }
            _ => {}
        }
        if !c.is_whitespace() {
            blank_line = false;
        }
    }
    None
}

#[derive(Clone, Debug, Default)]
struct Caller {
    deadline: Option<Instant>,
    cancel: Option<CancelToken>,
    limits: Limits,
}

impl Caller {
    fn new(context: &Context) -> Self {
        Self {
            deadline: context.deadline(),
            cancel: context.cancel_token().cloned(),
            limits: context.limits,
        }
    }

    /// Returns a context with no access to the system, or `None` after the
    /// deadline or a cancel.
    fn context(&self) -> Option<Context> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return None;
        }
        Context::check_deadline_at(self.deadline).ok()?;
        let mut context = Context::pure();
        context.limits = self.limits;
        context.set_deadline(self.deadline);
        context.set_cancel_token(self.cancel.clone());
        Some(context)
    }
}

/// The macro definitions of the raw TeX of a document, for the extension
/// `latex_macros`. Definitions apply to the math that follows them.
#[derive(Debug, Default)]
pub struct Macros {
    state: MacroState,
    caller: Caller,
}

impl Macros {
    /// Makes an empty state with the deadline, the cancel token and the limits
    /// of `context`. After the deadline or a cancel, no macro expands.
    pub fn with_limits_of(context: &Context) -> Self {
        Self {
            state: MacroState::default(),
            caller: Caller::new(context),
        }
    }

    fn expand(&mut self, tex: &str, read: fn(&mut Cold) -> R<Text>) -> Option<Text> {
        let mut context = self.caller.context()?;
        let mut parser = new_parser(tex, macro_extensions(), &mut context).ok()?;
        let mut cold = Cold(&mut parser);
        cold.set_macro_state(std::mem::take(&mut self.state)).ok()?;
        let expanded = read(&mut cold);
        if let Ok(state) = cold.take_macro_state() {
            self.state = state;
        }
        expanded.ok()
    }

    /// Keeps the definitions in a raw TeX block and expands later commands.
    pub fn expand_block(&mut self, raw: &str) -> Text {
        if raw.len() > MAX_RAW_LENGTH || !raw.contains('\\') {
            return raw.into_text();
        }
        self.expand(raw, |cold| cold.expanded_raw_block())
            .unwrap_or_else(|| raw.into_text())
    }

    /// Keeps the definitions in the raw TeX.
    pub fn define(&mut self, raw: &str) {
        let _ = self.expand_block(raw);
    }

    /// Expands one raw inline, including a string comparison.
    pub fn expand_inline(&mut self, raw: &str) -> Text {
        if control_word(raw, false) == Some("ifstrequal") {
            let can_read = &mut || true;
            let mut scan = Scan::new(raw, 1 + "ifstrequal".len(), can_read);
            let mut arguments = [""; 4];
            for argument in &mut arguments {
                scan.spaces();
                let Some(len) = scan.group_len() else {
                    return raw.into_text();
                };
                *argument = scan.rest().at(1..len - 1);
                scan.take(len);
            }
            let [left, right, yes, no] = arguments;
            return self.expand_math(if left == right { yes } else { no });
        }
        self.expand_math(raw)
    }

    /// Returns the TeX math `math` with the macros expanded. Math that
    /// fails to expand, for example at the expansion limit, stays as it is.
    pub fn expand_math(&mut self, math: &str) -> Text {
        if self.state.is_empty() || !math.contains('\\') || math.len() > MAX_RAW_LENGTH {
            return math.into_text();
        }
        self.expand(math, |cold| cold.expanded_input())
            .unwrap_or_else(|| math.into_text())
    }
}

fn macro_extensions() -> Extensions {
    let mut extensions = Extensions::empty();
    extensions.enable(Extension::LatexMacros);
    extensions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(text: &str) -> Option<(usize, Text, RawKind)> {
        raw_tex_inline(text).map(|r| (r.len, r.text, r.kind))
    }

    #[test]
    fn a_block_scan_stops_between_two_commands() {
        let text = r"\foo \foo \foo";
        let read = |limit: usize| {
            let mut commands = 0;
            raw_tex_block_until(text, &mut || {
                commands += 1;
                commands <= limit
            })
        };
        assert_eq!(read(2), None);
        assert_eq!(read(3), raw_tex_block(text));
        assert!(read(3).is_some());
    }

    #[test]
    fn the_scan_of_a_long_command_stops_in_its_argument() {
        let long = "a".repeat(10_000);
        for text in [
            format!(r"\section{{{long}}}"),
            format!(r"\section[{long}]{{b}}"),
            format!(r"\emph{{{long}}}"),
            format!(r"\parbox{{b}}{{{long}}}"),
            format!(r"\def\b{{{long}}}"),
            format!(r"\graphicspath{{{{{long}}}}}"),
            format!(r"\foo{}", "{b}".repeat(300)),
        ] {
            let read = |limit: usize| {
                let mut looks = 0;
                let raw = raw_tex_inline_until(&text, &mut || {
                    looks += 1;
                    looks <= limit
                });
                (raw, looks)
            };
            let (raw, looks) = read(usize::MAX);
            assert_eq!(raw, raw_tex_inline(&text));
            assert!(raw.is_some_and(|raw| raw.len == text.len()));
            assert!(looks > 100, "{looks} looks");
            assert_eq!(read(100), (None, 101));
            assert_eq!(raw_tex_block_until(&text, &mut || false), None);
        }
    }

    #[test]
    fn a_command_takes_its_arguments() {
        let unknown = RawKind::Command(CommandClass::Unknown);
        assert_eq!(raw("\\a b"), Some((3, "\\a ".into(), unknown)));
        assert_eq!(
            raw("\\foo   [a]{b} y"),
            Some((13, "\\foo   [a]{b}".into(), unknown))
        );
        assert_eq!(raw("\\foo{a}[b]{c}"), Some((7, "\\foo{a}".into(), unknown)));
        assert_eq!(raw("\\foo[a] y"), Some((8, "\\foo[a] ".into(), unknown)));
        assert_eq!(raw("\\foo[a y"), Some((4, "\\foo".into(), unknown)));
        assert_eq!(raw("\\foo{a y"), Some((4, "\\foo".into(), unknown)));
        assert_eq!(raw("\\frac{1$"), Some((5, "\\frac".into(), unknown)));
        assert_eq!(raw("\\frac{1}{2$"), Some((8, "\\frac{1}".into(), unknown)));
        let block = RawKind::Command(CommandClass::Block);
        assert_eq!(raw("\\section{open"), None);
        assert_eq!(
            raw("\\section{a}{open"),
            Some((11, "\\section{a}".into(), block))
        );
        assert_eq!(
            raw("\\usepackage{open"),
            Some((11, "\\usepackage".into(), block))
        );
        let inline = RawKind::Command(CommandClass::Inline);
        assert_eq!(raw("\\b  c d"), Some((5, "\\b  c".into(), inline)));
        assert_eq!(
            raw("\\textbf{a}{b}"),
            Some((10, "\\textbf{a}".into(), inline))
        );
        assert_eq!(raw("\\b{c"), Some((2, "\\b".into(), inline)));
        assert_eq!(raw("\\emph{open"), None);
        assert_eq!(
            raw("\\LaTeX{}{} x"),
            Some((10, "\\LaTeX{}{}".into(), inline))
        );
        assert_eq!(raw("\\LaTeX{x}"), Some((6, "\\LaTeX".into(), inline)));
        assert_eq!(raw("\\end{x}"), None);
        assert_eq!(raw("\\begin{x}"), None);
        assert_eq!(
            raw("\\begin{x} a \\end{\\end{x} b"),
            Some((
                24,
                "\\begin{x} a \\end{\\end{x}".into(),
                RawKind::Environment { math: false }
            ))
        );
    }

    #[test]
    fn a_command_without_arguments_takes_no_option_and_no_group() {
        let inline = RawKind::Command(CommandClass::Inline);
        assert_eq!(raw("\\bar{L} b"), Some((4, "\\bar".into(), inline)));
        assert_eq!(raw("\\bar {L}"), Some((5, "\\bar ".into(), inline)));
        assert_eq!(raw("\\bar*{L}"), Some((5, "\\bar*".into(), inline)));
        assert_eq!(raw("\\bar[a]{L}"), Some((4, "\\bar".into(), inline)));
        assert_eq!(raw("\\bar{}{L}"), Some((6, "\\bar{}".into(), inline)));
        assert_eq!(raw("\\ss{L}"), Some((3, "\\ss".into(), inline)));
        assert_eq!(raw("\\LaTeX[a]{L}"), Some((6, "\\LaTeX".into(), inline)));
        assert_eq!(
            raw("\\footnotemark[1]{L}"),
            Some((16, "\\footnotemark[1]".into(), inline))
        );
    }

    #[test]
    fn a_definition_ends_after_its_body() {
        let def = RawKind::Definition;
        assert_eq!(
            raw("\\def\\x{y} z").map(|r| r.1),
            Some("\\def\\x{y}".into())
        );
        assert_eq!(raw("\\newcommand{\\R}{X} {Y}").map(|r| r.2), Some(def));
        assert_eq!(
            raw("\\newcommand{\\v}[1]{\\mathbf{#1}} $").map(|r| r.1),
            Some("\\newcommand{\\v}[1]{\\mathbf{#1}}".into())
        );
    }

    #[test]
    fn a_block_ends_at_its_line_or_after_a_block_command() {
        assert_eq!(raw_tex_block("\\a \\1"), Some((5, "\\a \\1".into())));
        assert_eq!(raw_tex_block("\\a \\b c"), None);
        assert_eq!(raw_tex_block("\\a\n\\b"), Some((2, "\\a".into())));
        assert_eq!(
            raw_tex_block("\\item\n\\item b"),
            Some((11, "\\item\n\\item".into()))
        );
        assert_eq!(
            raw_tex_block("\\newpage text"),
            Some((8, "\\newpage".into()))
        );
        assert_eq!(raw_tex_block("\\centering text"), None);
        assert_eq!(raw_tex_block("\\emph{x}"), None);
        assert_eq!(raw_tex_block("\\hl{x}"), None);
        assert_eq!(raw_tex_block("\\foo\n{a} d"), Some((4, "\\foo".into())));
        for (text, block) in [
            (r"\section{q}\foo b", r"\section{q}"),
            (r"\section{q} \foo \newpage b", r"\section{q}"),
            (r"\section{q} \1", r"\section{q}"),
            (r"\par{x}", r"\par"),
            (r"\par [x] [y]{z}", r"\par [x] [y]"),
            (r"\par* [x] [y]{z}", r"\par* [x] [y]"),
        ] {
            assert_eq!(raw_tex_block(text), Some((block.len(), block.into())));
        }
        assert_eq!(raw_tex_block(r"\foo{x} \newpage"), None);
    }

    #[test]
    fn overlay_groups_stay_with_the_command() {
        for text in [r"\textbf<1>{B}", r"\emph<2->{x}", r"\emph<1><2->{x}"] {
            assert_eq!(
                raw(text),
                Some((
                    text.len(),
                    text.into(),
                    RawKind::Command(CommandClass::Inline)
                ))
            );
            assert_eq!(raw_tex_block(text), None);
        }
        for text in [r"\foo<1>{B}", r"\only<1>{x}", r"\foo<1><2>{x}"] {
            assert_eq!(raw_tex_block(text), Some((text.len(), text.into())));
        }
        for text in ["\\emph<1\n2>{x}", r"\emph<1<2>>{x}", r"\emph<unclosed{x}"] {
            assert_eq!(raw(text).unwrap().1, r"\emph<");
        }
    }

    #[test]
    fn write_stream_keeps_one_group() {
        for text in [r"\write18{a}", r"\write18{example --flag}", r"\write 1{a}"] {
            assert_eq!(raw_tex_block(text), Some((text.len(), text.into())));
            let followed = format!("{text}{{b}}");
            assert_eq!(
                raw(&followed),
                Some((
                    text.len(),
                    text.into(),
                    RawKind::Command(CommandClass::Block)
                ))
            );
        }
        for text in [
            r"\write18",
            r"\write18{open",
            r"\write 18 {a}",
            r"\write-1{a}",
        ] {
            assert_eq!(raw(text), None);
            assert_eq!(raw_tex_block(text), None);
        }
    }

    #[test]
    fn known_arguments_reject_parameters() {
        for text in [
            r"\parbox{1em}{#1}",
            r"\textbf{#1}",
            r"\textbf#1",
            r"\textbf{{#0}}",
            r"\textbf{\\#1}",
        ] {
            assert_eq!(raw(text), None, "{text}");
            assert_eq!(raw_tex_block(text), None, "{text}");
        }
        let unknown = r"\foo{#1}";
        assert_eq!(
            raw_tex_block(unknown),
            Some((unknown.len(), unknown.into()))
        );
        for text in [r"\textbf{\#1}", r"\textbf{# 1}"] {
            assert_eq!(raw(text).unwrap().1, text);
        }
        let parbox = r"\parbox[t][2em][s]{1em} {B}";
        assert_eq!(raw_tex_block(parbox), Some((parbox.len(), parbox.into())));
    }

    #[test]
    fn malformed_macro_leaves_the_dimension_commands_available() {
        let input = r"\newcommand{\boxedtext}[1]{\colorbox{blue}{\parbox{\dimexpr\linewidth-2\fboxsep}{#1}}";
        assert_eq!(raw_tex_block(input), None);
        let mut remaining = input;
        let mut commands = Vec::new();
        while let Some(start) = remaining.find('\\') {
            remaining = &remaining[start..];
            if let Some(command) = raw_tex_inline(remaining) {
                remaining = &remaining[command.len..];
                commands.push(command.text);
            } else {
                remaining = &remaining[1..];
            }
        }
        assert_eq!(
            commands,
            [r"\boxedtext", r"\dimexpr", r"\linewidth-2", r"\fboxsep"]
        );
        assert_eq!(
            raw(r"\linewidth-2.5pt tail").unwrap().1,
            r"\linewidth-2.5pt"
        );
        assert_eq!(raw(r"\linewidth-2abc").unwrap().1, r"\linewidth");
    }

    #[test]
    fn title_format_requires_five_groups() {
        for text in [
            r"\titleformat{\chapter}[display]{a}{b}{20pt}{\Huge}",
            r"\titleformat{\chapter}[hang]{\bfseries}{§\thechapter{}}{2em}{\large}",
            r"\titleformat{x}{a}{b}{20pt}{\Huge}[after]",
        ] {
            assert_eq!(raw_tex_block(text), Some((text.len(), text.into())));
        }
        for text in [
            r"\titleformat{x}",
            r"\titleformat{x}[display]{a}{b}{20pt}",
            r"\titleformat[display]{x}{a}{b}{20pt}{\Huge}",
        ] {
            assert_eq!(raw(text), None, "{text}");
            assert_eq!(raw_tex_block(text), None, "{text}");
        }
        let prefix = r"\foo{a}";
        let text = r"\foo{a}[b]{c}";
        assert_eq!(raw_tex_block(text), None);
        assert_eq!(raw(text).unwrap().1, prefix);
    }

    #[test]
    fn macros_expand_in_math_in_order() {
        let mut macros = Macros::default();
        assert_eq!(macros.expand_math("\\R"), "\\R");
        macros.define("\\newcommand{\\R}{\\mathbb{R}}");
        macros.define("\\newcommand{\\vect}[1]{\\mathbf{#1}}");
        macros.define("\\def\\x{y}");
        assert_eq!(macros.expand_math("x \\in \\R"), "x \\in \\mathbb{R}");
        assert_eq!(macros.expand_math("\\vect{x}"), "\\mathbf{x}");
        assert_eq!(macros.expand_math("\\x"), "y");
    }

    #[test]
    fn a_macro_expansion_stops_at_a_cancel_of_the_caller() {
        let token = CancelToken::new();
        let mut context = Context::pure();
        context.set_cancel_token(Some(token.clone()));
        let mut macros = Macros::with_limits_of(&context);
        macros.define(r"\def\a{b}");
        assert_eq!(macros.expand_math(r"\a"), "b");
        token.cancel();
        assert_eq!(macros.expand_math(r"\a"), r"\a");
        assert_eq!(macros.expand_block(r"\a"), r"\a");
    }

    #[test]
    fn a_recursive_macro_leaves_the_math_as_it_is() {
        let mut macros = Macros::default();
        macros.define("\\def\\a{\\a\\a}");
        assert_eq!(macros.expand_math("\\a"), "\\a");
    }

    #[test]
    fn rule_and_centerline_follow_pandoc_315_block_and_inline_rules() {
        let both = RawKind::Command(CommandClass::BlockOrInline);
        let block = RawKind::Command(CommandClass::Block);
        assert_eq!(
            raw_tex_block(r"\rule{1}{2}{b} c"),
            Some((11, r"\rule{1}{2}".into()))
        );
        assert_eq!(
            raw_tex_block(r"\rule[1pt]{1}{2}{b} c"),
            Some((16, r"\rule[1pt]{1}{2}".into()))
        );
        assert_eq!(
            raw_tex_block(r"\rule{1} c"),
            Some((10, r"\rule{1} c".into()))
        );
        assert_eq!(raw_tex_block(r"\rule{1}"), None);
        assert_eq!(raw(r"\rule{1} c"), Some((8, r"\rule{1}".into(), both)));
        assert_eq!(
            raw(r"\rule{1}{2}{b} c"),
            Some((14, r"\rule{1}{2}{b}".into(), both))
        );
        assert_eq!(raw(r"\rule c"), None);
        assert_eq!(
            raw_tex_block(r"\centerline{a}{b} c"),
            Some((14, r"\centerline{a}".into()))
        );
        assert_eq!(
            raw(r"\centerline{a}{b} c"),
            Some((14, r"\centerline{a}".into(), both))
        );
        assert_eq!(
            raw(r"\centerline x"),
            Some((13, r"\centerline x".into(), both))
        );
        assert_eq!(raw(r"\centerline"), None);
        assert_eq!(raw_tex_block(r"\centerline"), None);
        for (source, length, kind) in [
            (r"\rule{\textwidth}{1pt} x", 22, block),
            (r"\rule{0.5\linewidth}{1pt} x", 25, block),
            (r"\rule 1 2", 9, block),
            (r"\rule{1cm}{2pt} x", 15, both),
            (r"\rule{\\linewidth}{2pt} x", 23, both),
            (r"\rule{\\\linewidth}{2pt} x", 24, block),
            (r"\rule{\%\linewidth}{2pt} x", 24, block),
            ("\\rule{%\\linewidth\n1cm}{2pt} x", 27, both),
            ("\\rule{1cm%\\linewidth\n}{2pt} x", 27, both),
            ("\\rule{%c\n\\linewidth}{2pt} x", 25, block),
            (r"\rule{\texttt{\\linewidth}}{2pt} x", 32, both),
            (r"\rule{^^\linewidth}{2pt} x", 24, both),
        ] {
            assert_eq!(
                raw(source).map(|found| (found.0, found.2)),
                Some((length, kind)),
                "{source}"
            );
        }
        assert_eq!(
            raw_tex_block("\\centerline%\n{a} x"),
            Some((16, "\\centerline%\n{a}".into()))
        );
    }

    #[test]
    fn expandafter_before_an_open_group_is_not_raw_tex() {
        assert_eq!(raw(r"\expandafter{ a"), None);
        assert!(raw(r"\expandafter{a} b").is_some());
    }
}
