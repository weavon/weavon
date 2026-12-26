use std::collections::BTreeMap;

use crate::CrateResult as Result;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{
    Attr, Block, Cell, ColSpec, Inline, ListAttributes, Meta, MetaValue, Pandoc, QuoteType, Row,
    Table, TableBody, Target,
};
use weavon_core::shared::stringify;
use weavon_core::{Context, Error, ReaderOptions, Sources};

use crate::escape::{
    Arg, Line, args, attr, charge_cells, decode, depth, input_size, push_str, separate,
    source_lines, strip_number_registers, words,
};

pub(crate) fn read(sources: &Sources, _: &ReaderOptions, ctx: &mut Context) -> Result<Pandoc> {
    input_size(sources, ctx)?;
    let mut lines = strip_ig(source_lines(sources));
    strip_number_registers(&mut lines, false, ctx);
    let mut reader = Parser {
        lines: &lines,
        i: 0,
        limit: ctx.limits.max_nesting_depth,
        cells: ctx.limits.max_table_cells,
        name: String::new(),
        section: String::new(),
        spacing: true,
        seams: Vec::new(),
        after_text: false,
        unspaced: false,
        author_split: false,
        compat: ctx.compat_mode().is_compat(),
    };
    let meta = reader.prologue()?;
    let blocks = reader.blocks(&[], 0)?;
    Ok(Pandoc { meta, blocks })
}

fn strip_ig<'a>(lines: Vec<Line<'a>>) -> Vec<Line<'a>> {
    let mut out = Vec::with_capacity(lines.len());
    let mut iter = lines.into_iter();
    while let Some(line) = iter.next() {
        let (mac, rest) = request(&line);
        if mac == "ig" {
            let end = args(rest).first().map_or_else(
                || "..".to_owned(),
                |arg| weavon_data::concat2(".", arg.text),
            );
            for skipped in iter.by_ref() {
                if skipped.text.trim_end() == end {
                    break;
                }
            }
            continue;
        }
        out.push(line);
    }
    out
}

struct Parser<'a> {
    lines: &'a [Line<'a>],
    i: usize,
    limit: usize,
    cells: usize,
    name: String,
    section: String,
    spacing: bool,
    /// The indexes in the open paragraph of the spaces between a text line and
    /// a macro line.
    seams: Vec<usize>,
    /// Whether the last line of the open paragraph is a text line.
    after_text: bool,
    /// Whether `Sm off` applies outside each enclosure.
    unspaced: bool,
    author_split: bool,
    compat: bool,
}

fn standard_name(key: &str) -> &'static str {
    let mut parts = weavon_data::cold::get(weavon_data::cold::ROFF_MDOC).split('\0');
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k == key {
            return v;
        }
    }
    ""
}

fn diagnostic(line: &Line<'_>, byte: usize, description: &str, expected: &str) -> Error {
    let column = weavon_core::shared::str_to(&line.text, byte)
        .chars()
        .count()
        + 1;
    let location = weavon_data::concat5(
        "(line ",
        &weavon_data::u64_str(u64::from(line.number)),
        ", column ",
        &weavon_data::usize_str(column),
        ")",
    );
    let source = if line.source.is_empty() {
        String::new()
    } else {
        weavon_data::debug_str_suffix(&line.source, " ")
    };
    Error::Parse(weavon_core::shared::text_owned(weavon_data::concat_slices(
        &[
            "Error at ",
            &source,
            &location,
            ":\nunexpected ",
            description,
            " ",
            &source,
            &location,
            "\n",
            expected,
            &line.text,
            "\n",
            &" ".repeat(column - 1),
            "^",
        ],
    )))
}

fn macro_error(line: &Line<'_>, byte: usize, name: &str) -> Error {
    diagnostic(
        line,
        byte,
        &weavon_data::prefix_debug_str("Macro ", name),
        "",
    )
}

fn param_offset(line: &Line<'_>, text: &str) -> usize {
    line.text.len().saturating_sub(text.len())
}

fn attach(out: &mut Vec<Inline>, incoming: Vec<Inline>, space: bool) {
    if incoming.is_empty() {
        return;
    }
    if matches!(out.as_slice(), [Inline::Str(text)] if text.is_empty()) {
        out.clear();
    }
    if space {
        separate(out);
    }
    for inline in incoming {
        match (out.last_mut(), &inline) {
            (Some(Inline::Str(last)), Inline::Str(text)) if !text.is_empty() => last.push_str(text),
            _ => out.push(inline),
        }
    }
}

/// Removes the spaces of `inlines` at the places `seams`.
fn remove_seams(inlines: &mut Vec<Inline>, seams: Vec<usize>) {
    if seams.is_empty() {
        return;
    }
    let mut seams = seams.into_iter().peekable();
    let mut joined = Vec::with_capacity(inlines.len());
    for (index, inline) in std::mem::take(inlines).into_iter().enumerate() {
        if seams.next_if_eq(&index).is_none() {
            attach(&mut joined, vec![inline], false);
        }
    }
    *inlines = joined;
}

fn request<'a>(line: &'a Line<'_>) -> (&'a str, &'a str) {
    line.request(false)
}

fn printed(text: &str) -> Vec<Inline> {
    words(&decode(text, false))
}

fn code(class: &str, text: String) -> Inline {
    Inline::code(
        if class.is_empty() {
            Attr::default()
        } else {
            attr(class)
        },
        text.into(),
    )
}

fn opening(s: &str) -> Option<(&'static str, &'static str, &'static str)> {
    Some(weavon_ast::match_name! { s,
        "Ao" => ("Ac", "⟨", "⟩"),
        "Bo" => ("Bc", "[", "]"),
        "Bro" => ("Brc", "{", "}"),
        "Oo" => ("Oc", "[", "]"),
        "Po" => ("Pc", "(", ")"),
        "Qo" => ("Qc", "\"", "\""),
        "So" => ("Sc", "‘", "’"),
        "Do" => ("Dc", "“", "”"),
        "Eo" => ("Ec", "", ""),
        "Xo" => ("Xc", "", ""),
        _ => return None,
    })
}

fn callable(s: &str) -> bool {
    // Most tokens are words that do not have the shape of a macro name.
    matches!(s.as_bytes(), [b'A'..=b'Z', _] | [b'A'..=b'Z', _, _])
        && (opening(s).is_some()
            || weavon_data::cold::contains_line(weavon_data::cold::ROFF_MDOC_CALLABLE, s))
}

/// The number of arguments that the macro `name` takes. The arguments after
/// them are text.
fn argument_limit(name: &str) -> usize {
    weavon_ast::match_name! { name,
        "Ux" | "Ox" | "Fx" | "Nx" | "Dx" | "At" => 0,
        "In" | "Lb" => 1,
        "Xr" => 2,
        _ => usize::MAX,
    }
}

/// Whether the macro `name` puts marks around the rest of its line.
fn encloses_line(name: &str) -> bool {
    weavon_ast::is_name!(
        name,
        "Op" | "Aq" | "Bq" | "Brq" | "Pq" | "Dq" | "Sq" | "Qq" | "Ql"
    )
}

fn delimiter(s: &str) -> bool {
    weavon_ast::is_name!(s, "." | "," | ":" | ";" | "!" | "?" | ")" | "]")
}

/// Whether `arg` is punctuation that a macro prints as plain text before or
/// between its arguments.
fn opens_or_joins(arg: &Arg<'_>) -> bool {
    weavon_ast::is_name!(arg.text, "(" | "[" | "|")
}

/// Whether the arguments after the first punctuation are plain text and not
/// further arguments of the macro `name`.
fn takes_one_group(name: &str) -> bool {
    weavon_ast::is_name!(name, "Fn" | "Nm" | "Bx" | "In" | "Lb" | "Xr" | "Lk")
}

fn is_macro(arg: &Arg<'_>) -> bool {
    !arg.quoted && callable(arg.text) && (arg.text != "Sm" || starts_line(arg))
}

/// Whether `arg` is the macro name at the start of a line. Each argument of
/// the macro has a larger offset.
fn starts_line(arg: &Arg<'_>) -> bool {
    !arg.quoted && arg.offset <= 1
}

// Index closing macros and trailing punctuation in one pass.
struct InlineTokens<'a, 'text> {
    tokens: &'a [Arg<'text>],
    closes: Vec<usize>,
    content_ends: Vec<usize>,
    /// For each token, the index after the last token of its source line.
    line_ends: Vec<usize>,
    /// The index of each `Sm off` and of the `Sm on` that ends it in the same
    /// enclosure.
    unspaced: BTreeMap<usize, usize>,
}

impl<'a, 'text> InlineTokens<'a, 'text> {
    fn new(tokens: &'a [Arg<'text>]) -> Self {
        let mut opens = Vec::new();
        let mut unspaced = BTreeMap::new();
        // The `Sm off` that has no `Sm on` yet, and those of the outer enclosures.
        let mut off = None;
        let mut outer = Vec::new();
        let mut closes = vec![tokens.len(); tokens.len()];
        let mut content_ends = Vec::with_capacity(tokens.len().saturating_add(1));
        content_ends.push(0);
        let mut content_end = 0;
        for (index, token) in tokens.iter().enumerate() {
            if !delimiter(token.text) {
                content_end = index + 1;
            }
            content_ends.push(content_end);
            if !token.quoted {
                if let Some((close, _, _)) = opening(token.text) {
                    opens.push((index, close));
                    outer.push(off.take());
                } else if let Some(&(start, close)) = opens.last()
                    && token.text == close
                {
                    *closes.at_mut(start) = index;
                    opens.pop();
                    off = outer.pop().flatten();
                } else if token.text == "Sm" && starts_line(token) {
                    match tokens.get(index + 1).map(|arg| arg.text) {
                        Some("off") => off = off.or(Some(index)),
                        Some("on") => {
                            if let Some(start) = off.take() {
                                unspaced.insert(start, index);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        let mut line_ends = vec![tokens.len(); tokens.len()];
        let mut line_end = tokens.len();
        for index in (0..tokens.len()).rev() {
            *line_ends.at_mut(index) = line_end;
            // A macro name has the offset 1, and its arguments come after it.
            if tokens[index].offset <= 1
                || index > 0 && tokens[index].offset <= tokens[index - 1].offset
            {
                line_end = index;
            }
        }
        Self {
            tokens,
            closes,
            content_ends,
            line_ends,
            unspaced,
        }
    }

    /// Returns the end of the contents of an enclosure of one line that starts
    /// at `start`. The punctuation at the end of the line comes after the
    /// enclosure, unless it follows the arguments of a macro.
    fn enclosed(&self, start: usize, end: usize) -> usize {
        let content = start.max(self.content_ends[end]);
        let last = self.tokens[start..content]
            .iter()
            .rev()
            .find(|arg| is_macro(arg));
        if last.is_some_and(|arg| !encloses_line(arg.text)) {
            end
        } else {
            content
        }
    }
}

impl<'a> Parser<'a> {
    fn prologue(&mut self) -> Result<Meta> {
        let mut meta = Meta::default();
        while self.lines.get(self.i).is_some_and(|l| l.text.is_empty()) {
            self.i += 1;
        }
        if let Some([dd, dt, os]) = self.lines.get(self.i..self.i + 3)
            && let ("Dd", date) = request(dd)
            && let ("Dt", title) = request(dt)
            && let ("Os", _) = request(os)
        {
            let mut fields: Vec<_> = ["title", "section", "architecture"]
                .into_iter()
                .zip(args(title).into_iter().map(|arg| arg.text))
                .collect();
            fields.insert(fields.len().min(1), ("date", date));
            // Pandoc puts the last argument first, and the date before the title.
            for (key, text) in fields.into_iter().rev() {
                meta.insert(key, MetaValue::MetaInlines(printed(text)));
            }
            self.i += 3;
        }
        Ok(meta)
    }

    /// Reads `Sm` with the argument `mode` outside each enclosure.
    fn set_spacing(&mut self, mode: &str) {
        self.spacing = self.spaces_after(mode);
        self.unspaced = !self.spacing;
    }

    /// Returns the spacing mode after `Sm` with the argument `mode`. Without an
    /// argument, the macro changes the mode.
    fn spaces_after(&self, mode: &str) -> bool {
        match mode {
            "off" => false,
            "" => !self.spacing,
            _ => true,
        }
    }

    /// Adds the inlines of a text line or a macro line to the paragraph `para`
    /// and records the place of a space between the two kinds of line.
    fn join(&mut self, para: &mut Vec<Inline>, incoming: Vec<Inline>, space: bool, text: bool) {
        let end = para.len();
        attach(para, incoming, space);
        if space && end > 0 && self.after_text != text && para.get(end) == Some(&Inline::Space) {
            self.seams.push(end);
        }
        self.after_text = text;
    }

    /// Ends the paragraph `para`. In Pandoc, `Sm off` without `Sm on` in the
    /// same paragraph also removes the spaces between the earlier lines.
    fn flush(&mut self, out: &mut Vec<Block>, para: &mut Vec<Inline>) {
        let seams = std::mem::take(&mut self.seams);
        if self.compat && !self.spacing {
            remove_seams(para, seams);
        }
        if para.first() == Some(&Inline::Space) {
            para.remove(0);
        }
        flush(out, para);
    }

    fn blocks(&mut self, stops: &[&str], level: usize) -> Result<Vec<Block>> {
        depth(level, self.limit)?;
        let mut out = Vec::new();
        let mut para = Vec::new();
        self.seams.clear();
        let mut glue = false;
        while let Some(line) = self.lines.get(self.i) {
            let (mac, text) = request(line);
            if stops.contains(&mac) {
                break;
            }
            self.i += 1;
            match mac {
                "Ss" if self.section == "SYNOPSIS" => {
                    return Err(crate::BoxError::from(diagnostic(
                        line,
                        1,
                        "Macro \"Ss\"",
                        "expecting end of input or text lines or inline macros\n",
                    )));
                }
                "Sh" | "Ss" => {
                    self.flush(&mut out, &mut para);
                    let title = args(text)
                        .iter()
                        .map(|arg| arg.text)
                        .collect::<Vec<_>>()
                        .join(" ");
                    if mac == "Sh" {
                        self.section.clone_from(&title);
                    }
                    out.push(Block::header(
                        if mac == "Sh" { 1 } else { 2 },
                        Attr::default(),
                        printed(&title),
                    ));
                    if mac == "Sh" && self.section == "SYNOPSIS" {
                        self.synopsis(&mut out, level)?;
                    }
                }
                "Pp" | "sp" => self.flush(&mut out, &mut para),
                "br" => para.push(Inline::LineBreak),
                "Bl" => {
                    self.flush(&mut out, &mut para);
                    out.push(self.list(text, level + 1)?);
                }
                "Bd" => {
                    self.flush(&mut out, &mut para);
                    out.push(self.display(text, level + 1)?);
                }
                "Dl" | "D1" => {
                    self.flush(&mut out, &mut para);
                    let tokens = self.enclosure(&args(text), level)?;
                    let inlines = self.inlines(&tokens, level)?;
                    out.push(if mac == "Dl" {
                        Block::code_block(Attr::default(), weavon_core::shared::stringify(&inlines))
                    } else {
                        Block::div(attr("display"), vec![Block::Plain(inlines)])
                    });
                }
                "Rs" => {
                    self.flush(&mut out, &mut para);
                    out.push(self.reference());
                }
                "Bk" | "Ek" | "Xc" => {}
                "." | "It" | "El" | "Ed" => {
                    return Err(crate::BoxError::from(macro_error(line, 1, mac)));
                }
                _ if mac.starts_with('%') => {
                    return Err(crate::BoxError::from(macro_error(line, 1, mac)));
                }
                "" if line.text == "." => {}
                "" if line.text.is_empty() => self.flush(&mut out, &mut para),
                "" if !line.text.starts_with('.') => {
                    let spacing = if self.after_text {
                        self.spacing
                    } else {
                        !self.unspaced
                    };
                    self.join(&mut para, printed(text), spacing && !glue, true);
                    glue = false;
                }
                _ if callable(mac) => {
                    let tokens = self.macro_tokens(line, mac, text, level)?;
                    if mac == "Sm" {
                        if self.spacing
                            && !self.spaces_after(text)
                            && !matches!(
                                para.last(),
                                None | Some(Inline::Space | Inline::LineBreak)
                            )
                        {
                            self.seams.push(para.len());
                            para.push(Inline::Space);
                        }
                        self.set_spacing(text);
                        continue;
                    }
                    let joint = matches!(mac, "Ns" | "Ap")
                        || tokens
                            .first()
                            .is_some_and(|t| !t.quoted && delimiter(t.text));
                    let mut inline = self.inlines(&tokens, level)?;
                    if mac == "Nm"
                        && self.section == "NAME"
                        && matches!(inline.last(), Some(Inline::Code(..)))
                    {
                        inline.push(Inline::Str(weavon_ast::Text::default()));
                    }
                    let split = matches!(inline.first(), Some(Inline::Space | Inline::LineBreak));
                    if mac == "St" && inline.is_empty() && para.is_empty() {
                        para.push(Inline::Str(weavon_ast::Text::default()));
                    } else {
                        // The mode at the end of a macro line counts for the
                        // space after another macro line.
                        let spacing = if self.after_text {
                            !self.unspaced
                        } else {
                            self.spacing
                        };
                        let space = spacing && !joint && !glue && !split;
                        self.join(&mut para, inline, space, false);
                    }
                    glue = mac == "Ns"
                        || mac == "Ap"
                        || tokens.last().is_some_and(|t| !t.quoted && t.text == "Ns");
                }
                _ => self.flush(&mut out, &mut para),
            }
        }
        self.flush(&mut out, &mut para);
        Ok(out)
    }

    fn macro_tokens(
        &mut self,
        line: &'a Line<'a>,
        mac: &'a str,
        text: &'a str,
        level: usize,
    ) -> Result<Vec<Arg<'a>>> {
        let mut tokens = vec![Arg {
            text: mac,
            quoted: false,
            offset: 1,
        }];
        let offset = param_offset(line, text);
        for mut token in args(text) {
            token.offset += offset;
            tokens.push(token);
        }
        self.enclosure(&tokens, level)
    }

    fn enclosure(&mut self, initial: &[Arg<'a>], level: usize) -> Result<Vec<Arg<'a>>> {
        let mut result = Vec::new();
        let mut pending = initial.to_vec();
        let mut ends = Vec::new();
        let mut empty = false;
        loop {
            for token in pending.drain(..) {
                // The first argument of `Eo` is its mark and not its contents.
                empty &= result
                    .last()
                    .is_some_and(|last: &Arg<'_>| last.text == "Eo");
                if !token.quoted {
                    if let Some((end, _, _)) = opening(token.text) {
                        ends.push(end);
                        empty = true;
                        depth(level + ends.len(), self.limit)?;
                    } else if ends.last() == Some(&token.text) {
                        ends.pop();
                    }
                }
                result.push(token);
            }
            if ends.is_empty() {
                return Ok(result);
            }
            let Some(line) = self.lines.get(self.i) else {
                if ends.iter().all(|&end| end == "Xc") {
                    return Ok(result);
                }
                return Err(crate::BoxError::from(Error::Parse(
                    weavon_core::shared::text_from("The mdoc enclosure has no closing macro."),
                )));
            };
            self.i += 1;
            let (mac, text) = request(line);
            if !mac.is_empty() {
                pending.push(Arg {
                    text: mac,
                    quoted: false,
                    offset: 1,
                });
            }
            if self.compat && empty && ends.last() == Some(&mac) {
                return Err(crate::BoxError::from(diagnostic(
                    line,
                    1,
                    &weavon_data::prefix_debug_str("Macro ", mac),
                    "expecting text lines or inline macros\n",
                )));
            }
            empty = false;
            let offset = param_offset(line, text);
            let mut arguments = args(text);
            for token in &mut arguments {
                token.offset += offset;
                token.quoted |= mac.is_empty();
            }
            pending.extend(arguments);
        }
    }

    fn inlines(&mut self, tokens: &[Arg<'_>], level: usize) -> Result<Vec<Inline>> {
        let mut index = 0;
        self.inline_range(&InlineTokens::new(tokens), &mut index, tokens.len(), level)
    }

    fn inline_range(
        &mut self,
        line: &InlineTokens<'_, '_>,
        index: &mut usize,
        end: usize,
        level: usize,
    ) -> Result<Vec<Inline>> {
        depth(level, self.limit)?;
        let tokens = line.tokens.get(..end).unwrap_or_default();
        let mut out = Vec::new();
        let mut glue = false;
        let mut seams = Vec::new();
        let mut text_line = None;
        while let Some(token) = tokens.get(*index) {
            let name = token.text;
            let mut seam = false;
            if token.offset <= 1 {
                seam = text_line.replace(token.quoted) == Some(!token.quoted);
            }
            *index += 1;
            let line_end = line.line_ends[*index - 1].min(end);
            let mut joint = !token.quoted && delimiter(name);
            let value = if !is_macro(token) {
                vec![Inline::Str(weavon_core::shared::text_owned(decode(
                    name, false,
                )))]
            } else if let Some((_, left, right)) = opening(name) {
                let close = line.closes[*index - 1].min(end);
                let (mut left, mut right) = (left.to_owned(), right.to_owned());
                if name == "Eo" && *index < line_end.min(close) && !is_macro(&tokens[*index]) {
                    left = decode(tokens[*index].text, false);
                    *index += 1;
                }
                let value = self.inline_range(line, index, close, level + 1)?;
                if close < end {
                    *index += 1;
                    let line_end = line.line_ends[close].min(end);
                    if name == "Eo" && *index < line_end && !is_macro(&tokens[*index]) {
                        right = decode(tokens[*index].text, false);
                        *index += 1;
                    }
                }
                surround(&left, value, &right)
            } else {
                weavon_ast::match_name! { name,
                    "Ns" => {
                        glue = true;
                        continue;
                    },
                    "Sm" => {
                        let start = *index - 1;
                        let argument = tokens.get(*index).filter(|_| *index < line_end);
                        *index = line_end;
                        let off = !self.spaces_after(argument.map_or("", |arg| arg.text));
                        if off && !self.spacing && self.compat {
                            let raw = (weavon_ast::Format("mdoc".into()), "Sm off".into());
                            out.push(Inline::RawInline(Box::new(raw)));
                        }
                        let on = line.unspaced.get(&start).filter(|&&on| self.spacing && on < end);
                        self.spacing = !off;
                        if let Some(&on) = on {
                            if !matches!(out.last(), Some(Inline::Space | Inline::LineBreak)) {
                                out.push(Inline::Space);
                            }
                            let value = self.inline_range(line, index, on, level + 1)?;
                            attach(&mut out, value, false);
                            glue = false;
                        }
                        continue;
                    },
                    "Ap" => {
                        joint = true;
                        vec![Inline::Str(weavon_core::shared::text_from("’"))]
                    },
                    "Op" | "Aq" | "Bq" | "Brq" | "Pq" | "Dq" | "Sq" | "Qq" | "Pf" | "Ql" => {
                        while name != "Pf"
                            && let Some(arg) = tokens.get(*index).filter(|arg| opens_or_joins(arg))
                        {
                            let text = weavon_core::shared::text_from(arg.text);
                            attach(&mut out, vec![Inline::Str(text)], self.spacing && !glue);
                            glue = arg.text != "|";
                            *index += 1;
                        }
                        let start = *index;
                        let content = if name == "Pf" {
                            end.min(start + 1)
                        } else {
                            line.enclosed(start, line_end.max(start))
                        };
                        let value = self.inline_range(line, index, content, level + 1)?;
                        weavon_ast::match_name! { name,
                            "Op" | "Bq" => surround("[", value, "]"),
                            "Pq" => surround("(", value, ")"),
                            "Aq" => surround("⟨", value, "⟩"),
                            "Brq" => surround("{", value, "}"),
                            "Sq" => vec![Inline::Quoted(QuoteType::SingleQuote, value)],
                            "Qq" => surround("\"", value, "\""),
                            "Pf" => value,
                            "Ql" => vec![code(name, stringify(&value).into_string())],
                            _ => vec![Inline::Quoted(QuoteType::DoubleQuote, value)],
                        }
                    },
                    _ => self.arguments_for(name, &tokens[..line_end], index),
                }
            };
            let split = matches!(value.first(), Some(Inline::Space | Inline::LineBreak));
            let seam = seam.then_some(out.len());
            attach(&mut out, value, self.spacing && !joint && !glue && !split);
            seams.extend(seam.filter(|&place| out.get(place) == Some(&Inline::Space)));
            glue = weavon_ast::is_name!(name, "Ap" | "Pf" | "(" | "[");
            // A bar that does not end the arguments of a macro has a space
            // after it, also at the end of the line.
            if name == "|"
                && !token.quoted
                && self.spacing
                && (*index)
                    .checked_sub(2)
                    .and_then(|before| line.tokens.get(before))
                    .is_none_or(|before| is_macro(before) || opens_or_joins(before))
            {
                out.push(Inline::Space);
            }
        }
        if self.compat && !self.spacing {
            remove_seams(&mut out, seams);
        }
        Ok(out)
    }

    fn arguments_for(&mut self, name: &str, tokens: &[Arg<'_>], index: &mut usize) -> Vec<Inline> {
        let whole = weavon_ast::is_name!(name, "St" | "Ex");
        let limit = argument_limit(name);
        let mut out = Vec::new();
        loop {
            let mut glue = false;
            while !whole
                && limit > 0
                && let Some(arg) = tokens.get(*index).filter(|arg| opens_or_joins(arg))
            {
                let bar = arg.text == "|";
                if bar && out.is_empty() && name == "Fl" {
                    out.push(code("Fl", "-".into()));
                }
                attach(
                    &mut out,
                    vec![Inline::Str(weavon_core::shared::text_from(arg.text))],
                    bar || !glue,
                );
                glue = !bar;
                *index += 1;
            }
            let start = *index;
            while let Some(arg) = tokens.get(*index).filter(|_| *index - start < limit) {
                if is_macro(arg)
                    || !whole
                        && !(name == "Lk" && *index > start)
                        && (name != "St" && delimiter(arg.text) || opens_or_joins(arg))
                {
                    break;
                }
                *index += 1;
            }
            if name == "Lk" {
                while *index > start + 1
                    && tokens
                        .get(*index - 1)
                        .is_some_and(|arg| delimiter(arg.text))
                {
                    *index -= 1;
                }
            }
            let parameters = tokens
                .get(start..*index)
                .unwrap_or_default()
                .iter()
                .map(|arg| decode(arg.text, false))
                .collect::<Vec<_>>();
            if parameters.is_empty()
                && tokens
                    .get(*index)
                    .is_some_and(|arg| !arg.quoted && arg.text == "Xo")
            {
                break;
            }
            if !parameters.is_empty() || out.is_empty() {
                let value = self.inline_macro(name, &parameters);
                attach(&mut out, value, self.spacing && !glue);
            }
            if whole || limit == 0 || takes_one_group(name) {
                break;
            }
            let punctuation = *index;
            while let Some(arg) = tokens.get(*index) {
                if !delimiter(arg.text) {
                    break;
                }
                *index += 1;
            }
            let next = tokens
                .get(*index..)
                .unwrap_or_default()
                .iter()
                .find(|arg| !opens_or_joins(arg));
            if next.is_none_or(is_macro) {
                *index = punctuation;
                break;
            }
            for arg in tokens.get(punctuation..*index).unwrap_or_default() {
                push_str(&mut out, arg.text);
            }
        }
        out
    }

    fn inline_macro(&mut self, name: &str, values: &[String]) -> Vec<Inline> {
        let arg = values.first().map_or("", String::as_str);
        let text = values.join(if self.spacing { " " } else { "" });
        // Each argument is one string, also when it has spaces.
        let strings = |values: &[String]| {
            let mut out = Vec::new();
            for (index, value) in values.iter().enumerate() {
                if self.spacing && index > 0 {
                    out.push(Inline::Space);
                }
                out.push(Inline::Str(weavon_core::shared::text_from(value)));
            }
            out
        };
        match name {
            "Nm" => {
                if self.section == "NAME" && self.name.is_empty() {
                    self.name.clone_from(&text);
                }
                vec![code(
                    if self.section == "NAME" { "" } else { "Nm" },
                    if values.is_empty() {
                        self.name.clone()
                    } else {
                        text
                    },
                )]
            }
            "Nd" if self.section == "NAME" => words(&weavon_data::concat2("— ", &text)),
            "Nd" => Vec::new(),
            "Fl" if values.is_empty() => vec![code("Fl", "-".into())],
            "Fl" => spaced(
                values
                    .iter()
                    .map(|v| code("Fl", weavon_data::concat2("-", v))),
            ),
            "Ar" | "Fa" | "Ft" | "Va" | "Vt" if !values.is_empty() => vec![code("variable", text)],
            "Ar" | "Fa" | "Ft" | "Va" | "Vt" => Vec::new(),
            "Cm" | "Ic" | "Ev" | "Li" | "Dv" | "Er" | "Cd" => vec![code(name, text)],
            "In" => vec![code(name, weavon_data::concat3("<", &text, ">"))],
            "Fn" => {
                let mut out = vec![
                    code("Fn", arg.into()),
                    Inline::Str(weavon_core::shared::text_from("(")),
                ];
                for (i, value) in values.iter().skip(1).enumerate() {
                    if i > 0 {
                        out.extend([
                            Inline::Str(weavon_core::shared::text_from(",")),
                            Inline::Space,
                        ]);
                    }
                    out.push(code("variable", value.clone()));
                }
                push_str(&mut out, ")");
                out
            }
            "St" => {
                let mut standard = words(standard_name(arg));
                for value in values.iter().skip(1) {
                    attach(&mut standard, words(value), self.spacing);
                }
                standard
            }
            "Em" => vec![Inline::Emph(strings(values))],
            "Sy" => vec![Inline::Strong(strings(values))],
            "An" if arg.starts_with('-') => {
                self.author_split = arg == "-split";
                Vec::new()
            }
            "An" => {
                let mut out = Vec::new();
                if self.author_split {
                    out.push(Inline::LineBreak);
                }
                out.push(Inline::span(attr(name), strings(values)));
                out
            }
            "Pa" if values.is_empty() => Vec::new(),
            "Pa" | "Sx" | "Ad" | "Ms" => vec![Inline::span(attr(name), strings(values))],
            "Xr" => {
                let label = values
                    .get(1)
                    .map_or_else(|| arg.into(), |s| weavon_data::concat4(&*arg, "(", s, ")"));
                vec![Inline::span(attr(name), vec![Inline::Str(label.into())])]
            }
            "Lk" | "Mt" => {
                let (label, url) = if name == "Mt" {
                    (values, weavon_data::concat2("mailto:", &text))
                } else if values.len() > 1 {
                    (&values[1..], arg.into())
                } else {
                    (values, arg.into())
                };
                vec![Inline::link(
                    Attr::default(),
                    strings(label),
                    Target::new(url, ""),
                )]
            }
            "Ux" | "Ox" | "Fx" | "Nx" | "Dx" | "Bx" | "At" => {
                let system = weavon_ast::match_name! { name,
                    "Ux" => "UNIX",
                    "Ox" => "OpenBSD",
                    "Fx" => "FreeBSD",
                    "Nx" => "NetBSD",
                    "Dx" => "DragonFly BSD",
                    "At" => "AT&T UNIX",
                    _ => "BSD",
                };
                if name == "Bx" && !text.is_empty() {
                    words(&weavon_data::concat2(&text, "BSD"))
                } else {
                    words(&weavon_data::concat3(system, " ", &text))
                }
            }
            "Ex" => {
                let mut out = if let Some(utility) = values.get(1) {
                    vec![
                        Inline::Str(weavon_core::shared::text_from("The")),
                        Inline::Space,
                        code("Nm", utility.clone()),
                        Inline::Space,
                        Inline::Str(weavon_core::shared::text_from("utility")),
                    ]
                } else {
                    words("The utility")
                };
                attach(
                    &mut out,
                    words("exits 0 on success, and >0 if an error occurs."),
                    true,
                );
                out
            }
            "Lb" => vec![
                Inline::Str(weavon_core::shared::text_from("library")),
                Inline::Space,
                Inline::Quoted(QuoteType::DoubleQuote, strings(values)),
            ],
            _ => strings(values),
        }
    }

    fn list(&mut self, text: &str, level: usize) -> Result<Block> {
        depth(level, self.limit)?;
        let kind = args(text).first().map_or("-item", |arg| arg.text);
        if kind == "-column" {
            return self.columns(level);
        }
        let definitions =
            weavon_ast::is_name!(kind, "-tag" | "-hang" | "-ohang" | "-inset" | "-diag");
        let mut terms = Vec::new();
        let mut items = Vec::new();
        while let Some(line) = self.lines.get(self.i) {
            let (mac, text) = request(line);
            match mac {
                "El" => {
                    self.i += 1;
                    break;
                }
                "It" => {
                    self.i += 1;
                    if definitions {
                        let tokens = self.enclosure(&args(text), level)?;
                        let term = self.inlines(&tokens, level)?;
                        let body = self.blocks(&["It", "El"], level)?;
                        terms.push((term, vec![body]));
                    } else {
                        if let Some(arg) = args(text).first() {
                            return Err(crate::BoxError::from(diagnostic(
                                line,
                                param_offset(line, text) + arg.offset,
                                &weavon_data::prefix_debug_str("Text ", arg.text),
                                "",
                            )));
                        }
                        items.push(self.blocks(&["It", "El"], level)?);
                    }
                }
                _ => {
                    if mac == "Sm" {
                        self.set_spacing(text);
                        // Pandoc makes an empty item from the macro.
                        if self.compat && definitions && terms.is_empty() {
                            terms.push((Vec::new(), Vec::new()));
                        }
                    }
                    self.i += 1;
                }
            }
        }
        Ok(if definitions {
            Block::DefinitionList(terms)
        } else if kind == "-enum" {
            Block::ordered_list(ListAttributes::default(), items)
        } else {
            Block::BulletList(items)
        })
    }

    fn columns(&mut self, level: usize) -> Result<Block> {
        let mut rows = Vec::<Row>::new();
        let mut cells = Vec::new();
        let mut content = Vec::new();
        let mut has_row = false;
        let finish_cell = |cells: &mut Vec<Cell>, content: &mut Vec<Inline>| {
            cells.push(mdoc_cell(std::mem::take(content)));
        };
        while let Some(line) = self.lines.get(self.i) {
            let (mac, text) = request(line);
            self.i += 1;
            if matches!(mac, "It" | "El") && (!cells.is_empty() || !content.is_empty() || has_row) {
                finish_cell(&mut cells, &mut content);
                rows.push(Row {
                    cells: std::mem::take(&mut cells),
                    ..Row::default()
                });
                has_row = false;
            }
            if mac == "El" {
                break;
            }
            if matches!(mac, "It" | "Ta") {
                if mac == "Ta" {
                    finish_cell(&mut cells, &mut content);
                }
                has_row = true;
                let tokens = args(text);
                for (i, cell) in tokens.split(|t| !t.quoted && t.text == "Ta").enumerate() {
                    if i > 0 {
                        finish_cell(&mut cells, &mut content);
                    }
                    let value = self.inlines(cell, level)?;
                    attach(&mut content, value, true);
                }
            } else if mac == "Pp" {
                continue;
            } else if mac.is_empty() {
                attach(&mut content, printed(text), true);
            } else if callable(mac) {
                let tokens = self.macro_tokens(line, mac, text, level)?;
                let value = self.inlines(&tokens, level)?;
                attach(&mut content, value, true);
            }
        }
        if !cells.is_empty() || !content.is_empty() || has_row {
            finish_cell(&mut cells, &mut content);
            rows.push(Row {
                cells,
                ..Row::default()
            });
        }
        let cols = rows.iter().map(|row| row.cells.len()).max().unwrap_or(0);
        for row in &mut rows {
            charge_cells(cols - row.cells.len(), &mut self.cells)?;
            row.cells.resize_with(cols, Cell::default);
        }
        Ok(Block::Table(Box::new(Table {
            col_specs: vec![ColSpec::default(); cols],
            bodies: vec![TableBody {
                body: rows,
                ..TableBody::default()
            }],
            ..Table::default()
        })))
    }

    fn display(&mut self, text: &str, level: usize) -> Result<Block> {
        depth(level, self.limit)?;
        let kind = args(text).first().map_or("", |arg| arg.text);
        if !matches!(kind, "-literal" | "-unfilled") {
            let out = self.blocks(&["Ed"], level)?;
            if self.i < self.lines.len() {
                self.i += 1;
            }
            return Ok(Block::div(attr("display"), out));
        }
        let mut text = String::new();
        let mut lines = Vec::new();
        let mut after_macro = false;
        while let Some(line) = self.lines.get(self.i) {
            self.i += 1;
            let (mac, args) = request(line);
            if mac == "Ed" {
                break;
            }
            let value = if mac.is_empty() {
                let line = decode(args, false);
                if line.is_empty() {
                    Vec::new()
                } else {
                    vec![Inline::Str(line.into())]
                }
            } else if callable(mac) {
                if mac == "Sm" {
                    self.set_spacing(args);
                    after_macro = false;
                    continue;
                }
                let tokens = self.macro_tokens(line, mac, args, level)?;
                self.inlines(&tokens, level)?
            } else {
                continue;
            };
            // Macro lines without spacing are one line.
            let joins = !mac.is_empty() && !self.spacing && after_macro;
            after_macro = !mac.is_empty();
            if kind == "-literal" {
                if joins {
                    text.pop();
                }
                text.push_str(&weavon_core::shared::stringify(&value));
                text.push('\n');
            } else if let Some(last) = lines.last_mut().filter(|_| joins) {
                attach(last, value, false);
            } else {
                lines.push(value);
            }
        }
        Ok(if kind == "-literal" {
            Block::code_block(Attr::default(), text.into())
        } else {
            Block::LineBlock(lines)
        })
    }

    fn synopsis(&mut self, out: &mut Vec<Block>, level: usize) -> Result<()> {
        let mut lines = Vec::new();
        let mut line = Vec::new();
        let mut function = false;
        while let Some(source) = self.lines.get(self.i) {
            let (mac, text) = request(source);
            if mac == "Ss" {
                return Err(crate::BoxError::from(diagnostic(
                    source,
                    1,
                    "Macro \"Ss\"",
                    "expecting synopsis inlines, end of input or text lines or inline macros\n",
                )));
            }
            if mac == "Sh" {
                break;
            }
            if !mac.is_empty()
                && !callable(mac)
                && !weavon_ast::is_name!(mac, "Pp" | "Bk" | "Ek" | "br")
            {
                break;
            }
            self.i += 1;
            if weavon_ast::is_name!(mac, "Nm" | "Ft" | "Fn" | "In" | "br") && !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            if matches!(mac, "In" | "Pp") && !lines.is_empty() {
                out.push(Block::LineBlock(std::mem::take(&mut lines)));
            }
            weavon_ast::match_name! { mac,
                "Pp" | "Bk" | "Ek" | "br" => {},
                "" => attach(&mut line, printed(text), true),
                _ => {
                    let tokens = self.macro_tokens(source, mac, text, level)?;
                    let mut value = self.inlines(&tokens, level)?;
                    if mac == "Fn" && function {
                        push_str(&mut value, ";");
                    }
                    attach(&mut line, value, self.spacing);
                }
            }
            function = mac == "Ft";
        }
        if !line.is_empty() {
            lines.push(line);
        }
        if !lines.is_empty() {
            out.push(Block::LineBlock(lines));
        }
        Ok(())
    }

    fn reference(&mut self) -> Block {
        const FIELDS: &[&str] = &[
            "%A", "%T", "%B", "%I", "%J", "%R", "%N", "%V", "%U", "%P", "%Q", "%C", "%D", "%O",
        ];
        let mut fields = Vec::<(&str, &str)>::new();
        while let Some(line) = self.lines.get(self.i) {
            let (mac, text) = request(line);
            if mac == "Re" {
                self.i += 1;
                break;
            }
            if !mac.starts_with('%') {
                break;
            }
            fields.push((mac, text));
            self.i += 1;
        }
        let mut text = Vec::new();
        for key in FIELDS {
            for (_, value) in fields.iter().rev().filter(|(mac, _)| mac == key) {
                text.push(*value);
            }
        }
        Block::Para(printed(&weavon_data::concat2(&(text.join(", ")), ".")))
    }
}

fn mdoc_cell(content: Vec<Inline>) -> Cell {
    Cell {
        content: if content.is_empty() {
            Vec::new()
        } else {
            vec![Block::Plain(content)]
        },
        ..Cell::default()
    }
}

fn surround(left: &str, value: Vec<Inline>, right: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    if !left.is_empty() {
        push_str(&mut out, left);
    }
    attach(&mut out, value, false);
    if !right.is_empty() {
        push_str(&mut out, right);
    }
    out
}

fn spaced(iter: impl IntoIterator<Item = Inline>) -> Vec<Inline> {
    let mut iter = iter.into_iter();
    spaced_dyn(&mut iter)
}

#[inline(never)]
fn spaced_dyn(iter: &mut dyn Iterator<Item = Inline>) -> Vec<Inline> {
    let mut out = Vec::new();
    for inline in iter {
        if !out.is_empty() {
            out.push(Inline::Space);
        }
        out.push(inline);
    }
    out
}

fn flush(out: &mut Vec<Block>, para: &mut Vec<Inline>) {
    if !para.is_empty() {
        let mut contents = std::mem::take(para);
        if matches!(contents.as_slice(), [Inline::Str(text)] if text.is_empty()) {
            contents.clear();
        }
        out.push(Block::Para(contents));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_listed_macro_is_callable() {
        let list = weavon_data::cold::get(weavon_data::cold::ROFF_MDOC_CALLABLE);
        assert!(list.lines().count() > 50);
        for name in list.lines() {
            assert!(callable(name), "{name}");
        }
    }
}
