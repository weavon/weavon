use crate::CrateResult as Result;
use weavon_ast::{
    Attr, Block, Cell, ColSpec, Inline, ListAttributes, Meta, MetaValue, Pandoc, Row, Table,
    TableBody,
};
use weavon_core::{Context, Error, ReaderOptions, Sources};

use crate::escape::{
    Line, args, attr, charge_cells, decode, depth, input_size, push_str, separate, source_lines,
    strip_number_registers, words,
};

mod inline;

use inline::{callable, delimiter};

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

fn flush(out: &mut Vec<Block>, para: &mut Vec<Inline>) {
    if !para.is_empty() {
        let mut contents = std::mem::take(para);
        if matches!(contents.as_slice(), [Inline::Str(text)] if text.is_empty()) {
            contents.clear();
        }
        out.push(Block::Para(contents));
    }
}
