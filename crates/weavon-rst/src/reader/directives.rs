use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use weavon_ast::slicing::SliceExt as _;

use std::rc::Rc;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Caption, Format, Inline, MathType, Target, Text};
use weavon_core::{LogMessage, SourcePos};

use super::blocks::{indented, joined, plain_first, skip_blanks};
use super::date;
use super::{
    IncludeFrame, Line, Options, Parser, Role, TargetDef, expand_tabs, include_loop, key,
    normalize_path, resolve_include_source, str_inline, too_large,
};

pub(super) fn field_line(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix(':')?;
    for (i, c) in text.char_indices() {
        if c == ':' && i > 0 {
            let value = weavon_core::shared::str_from(text, i + 1);
            if value.is_empty() || value.starts_with(' ') {
                return (!weavon_core::shared::str_to(text, i).contains('`'))
                    .then_some((weavon_core::shared::str_to(text, i), value.trim_start()));
            }
        }
    }
    None
}

pub(super) fn field<'a>(fields: &'a Options, name: &str) -> Option<&'a str> {
    fields
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

pub(super) fn target(value: &str) -> TargetDef {
    let value = value.trim();
    if let Some(name) = value
        .strip_suffix('_')
        .filter(|name| !name.contains([':', '/']))
    {
        TargetDef::Indirect(key(name.trim_matches('`')))
    } else {
        TargetDef::Url(value.split_whitespace().collect())
    }
}

fn target_line(text: &str) -> Option<(&str, &str)> {
    let text = text.strip_prefix('_')?;
    if let Some(quoted) = text.strip_prefix('`') {
        return quoted.split_once("`:");
    }
    let mut escaped = false;
    text.char_indices().find_map(|(i, c)| {
        let was_escaped = escaped;
        escaped = c == '\\' && !escaped;
        let after = weavon_core::shared::str_from(text, i + c.len_utf8());
        (c == ':' && !was_escaped && (after.is_empty() || after.starts_with(' ')))
            .then_some((weavon_core::shared::str_to(text, i), after))
    })
}

fn add_classes(classes: &mut Vec<Text>, names: &str) {
    for name in names.split_whitespace() {
        classes.push(weavon_core::shared::text_from(name));
    }
}

fn attributes(fields: &Options, mut classes: Vec<Text>) -> Attr {
    if let Some(names) = field(fields, "class") {
        add_classes(&mut classes, names);
    }
    let id = field(fields, "name").unwrap_or_default();
    let mut rest = Vec::new();
    for (key, value) in fields {
        if !matches!(key.as_str(), "name" | "class") {
            rest.push((
                weavon_core::shared::text_from(key),
                weavon_core::shared::text_from(value),
            ));
        }
    }
    Attr::new(id, classes, rest)
}

fn code(arg: &str, fields: &Options, body: String) -> Block {
    let mut classes = Vec::new();
    if !arg.is_empty() {
        classes.push(weavon_core::shared::text_from(arg));
    }
    let numbers = field(fields, "number-lines");
    if numbers.is_some() {
        classes.push(weavon_core::shared::text_from("numberLines"));
    }
    let mut attr = attributes(fields, classes);
    attr.attributes.retain(|(key, _)| key != "number-lines");
    if let Some(start) = numbers.filter(|text| !text.is_empty()) {
        attr.attributes.push((
            weavon_core::shared::text_from("startFrom"),
            weavon_core::shared::text_from(start),
        ));
    }
    Block::code_block(attr, weavon_core::shared::text_owned(body))
}

fn unicode(arg: &str) -> String {
    let arg = arg.split_once(" ..").map_or(arg, |(value, _)| value);
    let mut out = String::new();
    for (index, word) in arg.split_whitespace().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        let hex = ["0x", "0X", "x", "U+", "u+", "\\x", "&#x"]
            .iter()
            .find_map(|p| word.strip_prefix(p));
        let number = match hex {
            Some(digits) => u32::from_str_radix(digits.trim_end_matches(';'), 16).ok(),
            None => word.parse().ok(),
        };
        match number.and_then(char::from_u32) {
            Some(c) => out.push(c),
            None => out.push_str(word),
        }
    }
    out
}

fn image_classes(fields: &Options, key: &str, aligned: bool) -> Vec<Text> {
    let mut classes = Vec::new();
    if let Some(names) = field(fields, key) {
        add_classes(&mut classes, names);
    }
    if aligned {
        let class = field(fields, "class").unwrap_or_default();
        if let Some(align) = field(fields, "align") {
            add_classes(
                &mut classes,
                &crate::concat_slices(&[class, "align-", align]),
            );
        } else {
            add_classes(&mut classes, class);
        }
    }
    classes
}

fn image(arg: &str, fields: &Options, alt: Vec<Inline>, figure: bool) -> Inline {
    let classes = image_classes(fields, "class", !figure);
    let scale = field(fields, "scale").and_then(|s| {
        if let Some(percent) = s.strip_suffix('%') {
            percent.trim_end().parse::<f64>().ok().map(|n| n / 100.0)
        } else {
            s.parse::<f64>().ok()
        }
    });
    let mut sizes = Vec::new();
    for k in ["width", "height"] {
        if let Some(val) = field(fields, k).and_then(|v| image_size(v, scale)) {
            sizes.push((
                weavon_core::shared::text_from(k),
                weavon_core::shared::text_owned(val),
            ));
        }
    }
    let img = Inline::image(
        Attr::new(field(fields, "name").unwrap_or_default(), classes, sizes),
        alt,
        Target::new(arg.replace(' ', "%20").replace('\n', "%0A"), ""),
    );
    match field(fields, "target") {
        Some(url) => Inline::link(Attr::default(), vec![img], Target::new(url, "")),
        None => img,
    }
}

fn image_size(text: &str, scale: Option<f64>) -> Option<String> {
    let integer_len = text.bytes().take_while(u8::is_ascii_digit).count();
    if integer_len == 0 {
        return None;
    }
    let (integer, rest) = text.split_at(integer_len);
    let fraction_len = if let Some(fraction) = rest.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        digits + 1
    } else {
        0
    };
    let (fraction, unit) = rest.split_at(fraction_len);
    let unit = unit.trim_start();
    if matches!(unit, "" | "px") {
        if let Some(scale) = scale {
            let pixels = (integer.parse::<f64>().ok()? * scale).round_ties_even();
            return pixels
                .is_finite()
                .then(|| crate::concat_slices(&[&crate::i64_str(pixels as i64), "px"]));
        }
        let integer = integer.trim_start_matches('0');
        return Some(crate::concat_slices(&[
            if integer.is_empty() { "0" } else { integer },
            "px",
        ]));
    }
    let value = if fraction.is_empty() {
        integer.parse::<f64>().ok()?
    } else {
        weavon_core::shared::str_to(text, integer_len + fraction_len)
            .parse::<f64>()
            .ok()?
    } * scale.unwrap_or(1.0);
    if !value.is_finite() {
        return None;
    }
    weavon_ast::match_name! { unit,
        "%" => Some(crate::concat_slices(&[
            &weavon_ast::json::show_double(value),
            "%",
        ])),
        "cm" | "mm" | "in" | "inch" | "pt" | "pc" | "em" => {
            let unit = if unit == "inch" { "in" } else { unit };
            let rounded = (value * 1e5).round_ties_even() / 1e5;
            Some(format!("{rounded}{unit}"))
        },
        _ => None,
    }
}

fn is_note(label: &str) -> bool {
    label == "*"
        || label.starts_with('#')
        || (!label.is_empty() && label.bytes().all(|c| c.is_ascii_digit()))
}

enum TargetEnd {
    Line,
    Block,
}

struct DirectiveHead {
    arg: String,
    fields: Options,
    content_start: usize,
}

fn directive_head(arg: &str, body: &[Line<'_>], code: bool) -> DirectiveHead {
    let mut arg = arg.trim().to_owned();
    let mut fields = Vec::new();
    let mut start = 0;
    while let Some(line) = body.get(start).filter(|l| {
        !l.blank() && field_line(if code { l.text.trim_start() } else { l.text }).is_none()
    }) {
        if !arg.is_empty() {
            arg.push('\n');
        }
        arg.push_str(line.text);
        start += 1;
    }
    while let Some((key, val)) = body
        .get(start)
        .and_then(|l| field_line(if code { l.text.trim_start() } else { l.text }))
    {
        let margin = body[start].indent();
        start += 1;
        let mut value = val.to_owned();
        if body
            .get(start)
            .is_some_and(|next| !next.blank() && next.indent() > margin)
        {
            let end = body
                .get(start..)
                .unwrap_or_default()
                .iter()
                .position(|line| line.indent() == 0 && field_line(line.text).is_some())
                .map_or(body.len(), |offset| start + offset);
            for next in body.get(start..end).unwrap_or_default() {
                if !value.is_empty() {
                    value.push('\n');
                }
                value.push_str(next.text);
            }
            start = end;
        }
        fields.push((key.to_ascii_lowercase(), value));
    }
    DirectiveHead {
        arg,
        fields,
        content_start: start,
    }
}

fn math(arg: &str, fields: &Options, body: &[Line<'_>]) -> Block {
    let mut argument = String::new();
    for (index, line) in arg.lines().enumerate() {
        if index > 0 {
            argument.push('\n');
        }
        argument.push_str(line.trim());
    }
    let mut inlines = Vec::new();
    let mut equation = |mut text: String| {
        if text.is_empty() {
            return;
        }
        if text.contains("\\\\\n") && !text.starts_with("\\begin{") {
            text = crate::concat_slices(&["\\begin{aligned}\n", &text, "\n\\end{aligned}"]);
        }
        inlines.push(Inline::Math(
            MathType::DisplayMath,
            weavon_core::shared::text_owned(text),
        ));
    };
    equation(argument);
    for part in body.split(|line| line.blank()) {
        let mut text = String::new();
        for line in part {
            if text.is_empty() {
                text.push_str(line.text.trim());
            } else {
                text.push('\n');
                text.push_str(line.text.trim_end());
            }
        }
        equation(text);
    }
    let a = attributes(fields, Vec::new());
    Block::Para(if a.is_empty() {
        inlines
    } else {
        vec![Inline::span(a, inlines)]
    })
}

struct Directive<'a> {
    line: Line<'a>,
    kind: &'a str,
    arg: &'a str,
    fields: Options,
    body: &'a [Line<'a>],
    substitution: Option<&'a str>,
}

impl Parser<'_> {
    pub(super) fn explicit(
        &mut self,
        input: &[Line<'_>],
        i: usize,
        depth: usize,
        targets: &mut Vec<Text>,
        classes: &mut Vec<Text>,
    ) -> Result<(Vec<Block>, usize)> {
        let line = input.copy_at(i);
        let text = line
            .text
            .strip_prefix("..")
            .unwrap_or_default()
            .trim_start();
        let (mut body, end) = indented(input, i + 1, 1);
        if text.is_empty() && body.first().is_some_and(|line| line.blank()) {
            return Ok((Vec::new(), i + 1));
        }
        if let Some((name, value)) = target_line(text) {
            let end = match self.target_definition(name, value, &body, targets) {
                TargetEnd::Line => i + 1,
                TargetEnd::Block => end,
            };
            return Ok((Vec::new(), end));
        }
        if let Some((label, value)) = text.strip_prefix('[').and_then(|s| s.split_once(']'))
            && (value.is_empty() || value.starts_with(' '))
        {
            self.note_definition(label, value, line, body, depth)?;
            return Ok((Vec::new(), end));
        }
        let (substitution, text) = match text.strip_prefix('|').and_then(|s| s.split_once('|')) {
            Some((name, rest)) => (Some(name), rest.trim_start()),
            None => (None, text),
        };
        let Some((kind, arg)) = text.split_once("::").filter(|(name, _)| {
            !name.is_empty()
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_:".contains(&b))
        }) else {
            return Ok((Vec::new(), end));
        };
        if kind.contains(':') {
            let end = if body.first().is_some_and(|l| !l.blank()) {
                end
            } else {
                i + 1
            };
            return Ok((Vec::new(), end));
        }
        let code = weavon_ast::is_name!(kind, "code" | "code-block" | "sourcecode" | "raw");
        let DirectiveHead {
            arg,
            fields,
            content_start,
        } = directive_head(arg, &body, code);
        let start = skip_blanks(&body, content_start);
        let body = &mut body[start..];
        if kind != "raw" {
            let margin = body
                .iter()
                .filter(|line| !line.blank())
                .map(|line| line.indent())
                .min()
                .unwrap_or(0);
            if margin > 0 {
                for line in body.iter_mut() {
                    *line = line.cut(line.indent_capped(margin));
                }
            }
        }
        if kind == "class" {
            if body.is_empty() {
                add_classes(classes, &arg);
                return Ok((Vec::new(), end));
            }
            let mut names = Vec::new();
            add_classes(&mut names, &arg);
            let blocks = self.blocks(body, depth + 1)?;
            return Ok((
                vec![Block::div(Attr::new("", names, Vec::new()), blocks)],
                end,
            ));
        }
        let directive = Directive {
            line,
            kind,
            arg: &arg,
            fields,
            body,
            substitution,
        };
        let result = if kind == "include" {
            self.include_directive(directive, input, end, depth)?
        } else {
            self.directive(directive, depth + 1)?
        };
        if let Some(name) = substitution {
            self.substitutions.insert(key(name), result);
            Ok((Vec::new(), end))
        } else {
            Ok((result, end))
        }
    }

    fn target_definition(
        &mut self,
        name: &str,
        value: &str,
        body: &[Line<'_>],
        targets: &mut Vec<Text>,
    ) -> TargetEnd {
        let name = name.replace("\\", "");
        let value = value.trim();
        let continuation = if skip_blanks(body, 0) == 0 {
            joined(body)
        } else {
            String::new()
        };
        let value = crate::concat_slices(&[value, &continuation]);
        if name == "_" {
            self.anonymous.push_back(target(&value));
        } else if value.is_empty() {
            targets.push(weavon_core::shared::text_from(name.as_str()));
            self.ids.register(&name);
            self.targets.insert(
                key(&name),
                TargetDef::Url(crate::concat_slices(&["#", &name])),
            );
            return TargetEnd::Line;
        } else {
            for alias in targets.drain(..) {
                self.targets
                    .insert(key(&alias), TargetDef::Indirect(key(&name)));
            }
            self.targets.insert(key(&name), target(&value));
        }
        TargetEnd::Block
    }

    fn note_definition<'a>(
        &mut self,
        label: &str,
        value: &'a str,
        line: Line<'a>,
        mut body: Vec<Line<'a>>,
        depth: usize,
    ) -> Result<()> {
        if !value.trim().is_empty() {
            body.insert(0, line.with(value.trim_start()));
        }
        let content = self.blocks(&body, depth + 1)?;
        if !is_note(label) {
            self.citations.push((label.to_owned(), content));
        } else if label == "#" || label == "*" {
            self.auto_notes[usize::from(label == "*")].push_back(content);
        } else {
            self.notes.insert(key(label), content);
        }
        Ok(())
    }

    fn include_directive(
        &mut self,
        mut d: Directive<'_>,
        input: &[Line<'_>],
        end: usize,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let line = d.line;
        let mut last = input.copy_at(end - 1);
        let mut next = None;
        for &row in input
            .get(end..)
            .unwrap_or_default()
            .iter()
            .take_while(|row| row.number != 0 && row.source == line.source)
        {
            if !row.blank() {
                next = Some(row.number);
                break;
            }
            last = row;
        }
        let pos = SourcePos::new(
            if line.column > 1 {
                crate::concat_slices(&[line.source, "_chunk"])
            } else {
                line.source.to_owned()
            },
            next.unwrap_or_else(|| last.number.saturating_add(2)),
            1,
        );
        if field(&d.fields, "literal").is_some() && !d.body.is_empty() {
            Ok(Vec::new())
        } else {
            self.check_depth(depth + 1)?;
            self.include(d.arg, &mut d.fields, line.source, pos, depth + 1)
        }
    }

    fn directive(&mut self, d: Directive<'_>, depth: usize) -> Result<Vec<Block>> {
        self.check_depth(depth)?;
        let Directive {
            line,
            kind,
            arg,
            ref fields,
            body,
            substitution,
        } = d;
        let single = weavon_ast::match_name! { kind,
            "code" | "code-block" | "sourcecode" => code(arg, fields, joined(body)),
            "highlight" => {
                self.highlight = (!arg.is_empty()).then(|| arg.into());
                return Ok(Vec::new());
            },
            "bibliography" => Block::div(super::attr("refs", &[]), Vec::new()),
            "raw" => Block::raw_block(
                Format::new(arg),
                weavon_core::shared::text_owned(joined(body)),
            ),
            "image" | "figure" => self.image_directive(&d, depth)?,
            "rubric" => Block::Para(vec![Inline::Strong(self.inlines(arg))]),
            "epigraph" | "highlights" | "pull-quote" => {
                Block::BlockQuote(self.blocks(body, depth)?)
            },
            "compound" => return self.blocks(body, depth),
            "line-block" => Block::LineBlock(body.iter().map(|l| self.inlines(l.text)).collect()),
            "math" => math(arg, fields, body),
            "role" => {
                let (name, base) = arg
                    .strip_suffix(')')
                    .and_then(|s| s.split_once('('))
                    .unwrap_or((arg, ""));
                let role = Role {
                    base: base.to_owned(),
                    fields: d.fields,
                };
                if let Some((_, slot)) = self.roles.iter_mut().find(|(k, _)| k == name) {
                    *slot = role;
                } else {
                    self.roles.push((name.to_owned(), role));
                }
                return Ok(Vec::new());
            },
            "default-role" => {
                self.default_role = if arg.is_empty() {
                    "title-reference"
                } else {
                    arg
                }
                .into();
                return Ok(Vec::new());
            },
            "table" | "csv-table" | "list-table" => {
                return self.directive_table(kind, arg, fields, body, line, depth);
            },
            _ => match kind {
                "replace" if substitution.is_some() => {
                    let mut replacement = vec![line.with(arg)];
                    if arg.is_empty()
                        || body
                            .first()
                            .is_some_and(|row| row.number == line.number + 1)
                    {
                        replacement.extend_from_slice(body);
                    }
                    return self.blocks(&replacement, depth);
                }
                "unicode" if substitution.is_some() => Block::Para(self.inlines(&unicode(arg))),
                "date" if substitution.is_some() => {
                    let value = self.date(arg)?;
                    Block::Para(self.untrimmed_inlines(&value))
                }
                _ => self.generic_directive(&d, depth)?,
            },
        };
        Ok(vec![single])
    }

    fn image_directive(&mut self, d: &Directive<'_>, depth: usize) -> Result<Block> {
        let Directive {
            kind,
            arg,
            ref fields,
            body,
            substitution,
            ..
        } = *d;
        let figure = kind == "figure";
        let mut caption = if figure {
            self.blocks(body, depth)?
        } else {
            Vec::new()
        };
        plain_first(&mut caption);
        let alt = match (field(fields, "alt"), caption.first(), substitution) {
            (Some(text), _, _) if figure => self.inlines(text),
            (Some(text), _, _) => vec![str_inline(text)],
            (None, Some(Block::Plain(inlines)), _) => inlines.clone(),
            (None, _, Some(name)) => vec![str_inline(name)],
            _ if !figure => vec![str_inline("image")],
            _ => Vec::new(),
        };
        let inline = image(arg, fields, alt, figure);
        Ok(if figure {
            let classes = image_classes(fields, "figclass", true);
            Block::figure(
                Attr::new("", classes, Vec::new()),
                Caption {
                    short: None,
                    long: caption,
                },
                vec![Block::Plain(vec![inline])],
            )
        } else {
            Block::Para(vec![inline])
        })
    }

    fn generic_directive(&mut self, d: &Directive<'_>, depth: usize) -> Result<Block> {
        let Directive {
            kind,
            arg,
            ref fields,
            body,
            ..
        } = *d;
        let mut classes = vec![weavon_core::shared::text_from(kind)];
        if kind == "container" {
            add_classes(&mut classes, arg);
        }
        let attr = attributes(fields, classes);
        let mut content = Vec::new();
        if crate::named_admonition(kind) {
            let mut title = kind.to_owned();
            if let Some(first) = title.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            content.push(Block::div(
                super::attr("", &["title"]),
                vec![Block::Para(vec![str_inline(title)])],
            ));
        }
        if kind != "container" && !arg.is_empty() {
            let title;
            let text = if kind == "sidebar"
                && let Some(subtitle) = field(fields, "subtitle")
            {
                title = crate::concat_slices(&[arg, ": ", subtitle]);
                &title
            } else {
                arg
            };
            let inlines = self.inlines(text);
            content.push(Block::Para(if matches!(kind, "topic" | "sidebar") {
                vec![Inline::Strong(inlines)]
            } else {
                inlines
            }));
        }
        content.extend(self.blocks(body, depth)?);
        Ok(Block::div(attr, content))
    }

    fn include(
        &mut self,
        arg: &str,
        fields: &mut Options,
        source: &str,
        pos: SourcePos,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let resolved = resolve_include_source(source, arg);
        if self
            .include_stack
            .iter()
            .any(|frame| frame.name == resolved)
        {
            return Err(crate::BoxError::from(include_loop(&pos.source, &pos)));
        }
        let relative_to = Path::new(source).parent().unwrap_or_else(|| Path::new(""));
        let file = self.load(arg, Some(relative_to))?;
        if file.is_none() {
            self.context.report(LogMessage::CouldNotLoadIncludeFile(
                weavon_core::shared::text_from(arg),
                pos.clone(),
            ));
        }
        let text = file.as_ref().map_or("", |(_, text)| text.as_ref());
        let start = field(fields, "start-line")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(1)
            .saturating_sub(1);
        let end = field(fields, "end-line")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(usize::MAX);
        let mut contents = text.lines().skip(start).take(end.saturating_sub(start));
        if let Some(marker) = field(fields, "start-after") {
            for line in contents.by_ref() {
                if line.contains(marker) {
                    break;
                }
            }
        }
        let mut text = String::new();
        let end_before = field(fields, "end-before");
        for line in contents {
            if end_before.is_some_and(|marker| line.contains(marker)) {
                break;
            }
            text.push_str(line);
            text.push('\n');
        }
        if let Some(language) = field(fields, "code").or_else(|| field(fields, "literal")) {
            let language = language.to_owned();
            for (key, value) in fields.iter_mut() {
                if !value.is_empty() && !matches!(key.as_str(), "name" | "class") {
                    value.push_str("\n\n");
                }
            }
            Ok(vec![code(&language, fields, text)])
        } else if let Some((path_key, _)) = file {
            if self
                .include_stack
                .iter()
                .any(|frame| frame.path_key == path_key)
            {
                return Err(crate::BoxError::from(include_loop(&pos.source, &pos)));
            }
            let (root, root_pos) = self
                .include_stack
                .first()
                .map_or((source, &pos), |frame| (frame.source.as_str(), &frame.pos));
            if !matches!(root, "" | "-") && path_key == normalize_path(&self.working_dir.join(root))
            {
                let suffix = if pos.source == source { "" } else { "_chunk" };
                return Err(crate::BoxError::from(include_loop(
                    &crate::concat_slices(&[&resolved, suffix]),
                    root_pos,
                )));
            }
            self.include_stack.push(IncludeFrame {
                name: resolved.clone(),
                path_key,
                source: source.into(),
                pos,
            });
            let text = expand_tabs(&text, self.options.tab_stop);
            let start = u32::try_from(start).unwrap_or(u32::MAX).saturating_add(1);
            let result = self.text_blocks(&text, &resolved, start, depth);
            self.include_stack.pop();
            result
        } else {
            Ok(Vec::new())
        }
    }

    pub(super) fn load(
        &mut self,
        name: &str,
        relative_to: Option<&Path>,
    ) -> Result<Option<(PathBuf, Rc<str>)>> {
        if self.context.host().is_sandboxed() {
            return Ok(None);
        }
        let remaining = self
            .context
            .limits
            .max_input_size
            .saturating_sub(self.bytes)
            .min(self.context.limits.max_resource_size);
        let max = usize::try_from(remaining).unwrap_or(usize::MAX);
        let name_str = name;
        let name = Path::new(name_str);
        let is_abs = name_str.starts_with('/') || name.is_absolute();
        let keep_backslash = name_str.contains('\\')
            || relative_to.is_some_and(|p| p.to_string_lossy().contains('\\'))
            || self
                .context
                .state
                .resource_path
                .iter()
                .any(|p| p.contains('\\'));
        let resource_path = self.context.state.resource_path.clone();
        let fallback = if relative_to.is_none() {
            resource_path.as_slice()
        } else {
            &[]
        };
        let dirs = relative_to
            .into_iter()
            .chain(fallback.iter().map(Path::new));
        let paths = is_abs
            .then(|| name.to_path_buf())
            .into_iter()
            .chain(dirs.filter(|_| !is_abs).map(|dir| dir.join(name)));
        for path in paths {
            let path = normalize_path(&path);
            let cache_key = normalize_path(&self.working_dir.join(&path));
            let host_path = if keep_backslash {
                path.to_string_lossy().into_owned()
            } else {
                path.to_string_lossy().replace('\\', "/")
            };
            let (text, size) = if let Some((_, (text, size))) =
                self.file_cache.iter().find(|(k, _)| k == &cache_key)
            {
                (Rc::clone(text), *size)
            } else {
                let bytes = match self.context.host().read_file_limited(&host_path, max) {
                    Ok(bytes) => bytes,
                    Err(error) if error.kind() == ErrorKind::FileTooLarge => {
                        return Err(crate::BoxError::from(too_large()));
                    }
                    Err(_) => continue,
                };
                if bytes.len() > max {
                    return Err(crate::BoxError::from(too_large()));
                }
                let text = Rc::<str>::from(String::from_utf8_lossy(&bytes).as_ref());
                let cached_bytes = self.cached_bytes.saturating_add(text.len());
                if self.file_cache.len() < 256 && cached_bytes <= 8 * 1024 * 1024 {
                    self.file_cache
                        .push((cache_key.clone(), (Rc::clone(&text), bytes.len())));
                    self.cached_bytes = cached_bytes;
                }
                (text, bytes.len())
            };
            if size > max {
                return Err(crate::BoxError::from(too_large()));
            }
            self.bytes = self.bytes.saturating_add(size as u64);
            return Ok(Some((cache_key, text)));
        }
        Ok(None)
    }

    fn date(&mut self, pattern: &str) -> Result<String> {
        let pattern = if pattern.is_empty() {
            "%Y-%m-%d"
        } else {
            pattern
        };
        let time = date::Time::now(self.context);
        date::format(pattern, &time, self.substitution_byte_budget()).ok_or_else(|| {
            crate::BoxError::from(crate::parse_err(
                "The text of a date directive exceeds the byte limit.",
            ))
        })
    }
}
