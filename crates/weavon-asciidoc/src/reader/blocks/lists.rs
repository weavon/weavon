use std::path::Path;

use crate::CrateResult as Result;
use weavon_ast::source::NodeKind;
use weavon_ast::{Attr, Block, ListAttributes, ListNumberStyle};

use super::{Sections, State, attrs, fence, interrupt, is_comment, pending};

impl State<'_> {
    #[allow(
        clippy::too_many_arguments,
        reason = "the cursor, the path, the attributes and the list scope are separate inputs"
    )]
    pub(super) fn list(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        attributes: &attrs::Attributes<'_>,
        first: Marker<'_>,
        depth: usize,
        scope: ListScope<'_>,
    ) -> Result<Block> {
        self.depth(depth)?;
        let mode = self.context.compat_mode();
        let mut items = Vec::new();
        let start = *i;
        let mut ended = false;
        while !ended
            && let Some(current) = lines
                .get(*i)
                .and_then(|line| marker(line))
                .filter(|current| current.kind == first.kind && current.level == first.level)
        {
            let item_start = *i;
            *i += 1;
            let mut item = vec![self.item_text(lines, i, current.text, depth)?];
            loop {
                let mut next = skip_blank(lines, *i);
                if lines.get(next).is_some_and(|line| line.trim() == "+") {
                    next += 1;
                    if self.attribute_entry(lines, &mut next) {
                        *i = next;
                        continue;
                    }
                    if mode.is_compat()
                        && let Some(line) = lines.get(next)
                        && (line.trim().is_empty() || marker(line).is_some())
                    {
                        *i = next;
                        if line.trim().is_empty() {
                            break;
                        }
                        continue;
                    }
                    let attr = pending(lines, &mut next, mode);
                    if next >= lines.len() {
                        *i = next;
                        break;
                    }
                    self.block(
                        lines,
                        &mut next,
                        path,
                        (depth, Sections::Item(Some(first))),
                        attr,
                        &mut item,
                    )?;
                    *i = next;
                    ended = mode.is_compat()
                        && lines
                            .get(next.saturating_sub(1))
                            .is_some_and(|line| is_image(line));
                    if ended {
                        break;
                    }
                    continue;
                }
                if next == *i
                    && let Some((term, count, "")) =
                        lines.get(next).and_then(|line| definition(line))
                {
                    if scope.definition == Some(count) && first.kind != ListKind::Bullet {
                        break;
                    }
                    if lines
                        .get(next + 1)
                        .and_then(|line| marker(line))
                        .is_some_and(|child| {
                            child.kind == first.kind
                                && child.level == first.level
                                && child.indent <= first.indent
                        })
                    {
                        let term = self.inlines(term, depth)?;
                        self.mark_lines(NodeKind::DefinitionList, &lines[*i..=*i]);
                        item.push(Block::DefinitionList(vec![(term, vec![vec![]])]));
                        *i += 1;
                    } else if scope.definition == Some(count) {
                        break;
                    } else if let Some((child, child_count, "")) =
                        lines.get(next + 1).and_then(|line| definition(line))
                        && child_count > count
                        && lines
                            .get(next + 2)
                            .and_then(|line| marker(line))
                            .is_some_and(|child| {
                                child.kind == first.kind && child.level == first.level
                            })
                    {
                        let name = self.inlines(term, depth)?;
                        let label = self.inlines(child, depth + 1)?;
                        self.mark_lines(NodeKind::DefinitionList, &lines[*i + 1..=*i + 1]);
                        self.mark_lines(NodeKind::DefinitionList, &lines[*i..=*i + 1]);
                        let nested = Block::DefinitionList(vec![(label, vec![vec![]])]);
                        item.push(Block::DefinitionList(vec![(name, vec![vec![nested]])]));
                        *i += 2;
                    } else {
                        item.push(self.definitions(lines, i, path, count, depth + 1, None)?);
                    }
                    continue;
                }
                let mut nested = next;
                let attr = pending(lines, &mut nested, mode);
                if let Some(child) = lines.get(nested).and_then(|line| marker(line)) {
                    if scope.parent.is_some_and(|parent| {
                        child.kind == parent.kind
                            && child.level == parent.level
                            && child.indent <= parent.indent
                    }) {
                        break;
                    }
                    if child.level > first.level
                        || child.kind != first.kind
                            && child.level >= first.level
                            && (child.indent > first.indent
                                || next == *i && child.indent == first.indent)
                    {
                        item.push(self.list(
                            lines,
                            &mut nested,
                            path,
                            &attr,
                            child,
                            depth + 1,
                            ListScope {
                                parent: Some(first),
                                ..scope
                            },
                        )?);
                        *i = nested;
                        continue;
                    }
                    if child.kind == first.kind
                        && child.level == first.level
                        && nested == next
                        && next == *i
                    {
                        *i = next;
                    }
                } else if self.attached(lines, *i) {
                    self.block(
                        lines,
                        &mut nested,
                        path,
                        (depth, Sections::Item(None)),
                        attr,
                        &mut item,
                    )?;
                    *i = nested;
                    continue;
                }
                break;
            }
            self.mark_lines(
                NodeKind::Item,
                lines.get(item_start..*i).unwrap_or_default(),
            );
            items.push(item);
        }
        let options = list_attributes(attributes, first.start);
        let kind = match first.kind {
            ListKind::Bullet => NodeKind::BulletList,
            _ => NodeKind::OrderedList,
        };
        self.mark_lines(kind, lines.get(start..*i).unwrap_or_default());
        if first.kind == ListKind::Callout {
            self.mark_lines(NodeKind::Div, lines.get(start..*i).unwrap_or_default());
        }
        Ok(match first.kind {
            ListKind::Bullet => Block::BulletList(items),
            ListKind::Ordered => Block::ordered_list(options, items),
            ListKind::Callout => Block::div(
                Attr::new(
                    "",
                    vec![weavon_core::shared::text_from("callout-list")],
                    vec![],
                ),
                vec![Block::ordered_list(options, items)],
            ),
        })
    }

    /// Reads the text of a list item, with its first line in `first`.
    fn item_text(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        first: &str,
        depth: usize,
    ) -> Result<Block> {
        let mode = self.context.compat_mode();
        let mut parts = vec![first];
        while let Some(line) = lines
            .get(*i)
            .filter(|line| !interrupt(line, None, mode) && line.trim() != "+")
        {
            if !is_comment(line.trim_start()) {
                parts.push(line.trim());
            }
            *i += 1;
        }
        let mut text = parts.join("\n");
        for (task, mark) in [("[x] ", "☒ "), ("[*] ", "☒ "), ("[ ] ", "☐ ")] {
            if let Some(rest) = text.strip_prefix(task) {
                text = weavon_data::concat2(mark, rest);
                break;
            }
        }
        // A task mark and its character have the same length.
        self.join(&text, &parts);
        let inlines = self.inlines(&text, depth)?;
        self.mark(NodeKind::Para, &text);
        self.unjoin();
        Ok(Block::Para(inlines))
    }

    /// Tells if the block at line `i` belongs to the list item before it.
    ///
    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> adds each block
    /// that has no blank line before it, except after a block macro.
    fn attached(&self, lines: &[&str], i: usize) -> bool {
        self.context.compat_mode().is_compat()
            && lines
                .get(i)
                .is_some_and(|line| !line.trim().is_empty() && line.trim() != "+")
            && !i
                .checked_sub(1)
                .and_then(|last| lines.get(last))
                .is_some_and(|line| is_image(line))
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "the cursor, the path and the outer list are separate inputs"
    )]
    pub(super) fn definitions(
        &mut self,
        lines: &[&str],
        i: &mut usize,
        path: &Path,
        count: usize,
        depth: usize,
        outer: Option<Marker<'_>>,
    ) -> Result<Block> {
        self.depth(depth)?;
        let mode = self.context.compat_mode();
        let mut entries = Vec::new();
        let start = *i;
        while let Some((term, current, content)) = lines
            .get(*i)
            .and_then(|line| definition(line))
            .filter(|(_, current, _)| *current == count)
        {
            let _ = current;
            let text = term;
            let term = self.inlines(text, depth)?;
            self.mark(NodeKind::Term, text);
            *i += 1;
            let mut body = Vec::new();
            if !content.is_empty() {
                let mut parts = vec![content];
                while let Some(line) = lines
                    .get(*i)
                    .filter(|line| !interrupt(line, None, mode) && line.trim() != "+")
                {
                    parts.push(line.trim());
                    *i += 1;
                }
                body.push(self.joined_paragraph(&parts, depth)?);
            }
            loop {
                let mut next = skip_blank(lines, *i);
                let Some(line) = lines.get(next) else {
                    break;
                };
                if let Some((_, child, _)) = definition(line) {
                    if child > count {
                        body.push(self.definitions(
                            lines,
                            &mut next,
                            path,
                            child,
                            depth + 1,
                            outer,
                        )?);
                        *i = next;
                        continue;
                    }
                    if child == count {
                        *i = next;
                    }
                    break;
                }
                if next == *i
                    && let Some(marker) = marker(line)
                {
                    if outer.is_some_and(|outer| {
                        outer.kind == marker.kind && outer.level == marker.level
                    }) {
                        break;
                    }
                    body.push(self.list(
                        lines,
                        &mut next,
                        path,
                        &attrs::Attributes::default(),
                        marker,
                        depth + 1,
                        ListScope {
                            definition: Some(count),
                            ..ListScope::default()
                        },
                    )?);
                } else if line.trim() == "+" {
                    next += 1;
                    if self.attribute_entry(lines, &mut next) {
                        *i = next;
                        continue;
                    }
                    let attr = pending(lines, &mut next, mode);
                    if next < lines.len() {
                        self.block(
                            lines,
                            &mut next,
                            path,
                            (depth, Sections::Item(None)),
                            attr,
                            &mut body,
                        )?;
                    }
                } else if !interrupt(line, None, mode)
                    && (matches!(body.last(), Some(Block::DefinitionList(_)))
                        || body.is_empty() && next == *i && fence(line.trim_end()).is_none())
                {
                    let start = next;
                    next += 1;
                    while lines
                        .get(next)
                        .is_some_and(|line| !interrupt(line, None, mode))
                    {
                        next += 1;
                    }
                    let parts = lines
                        .get(start..next)
                        .unwrap_or_default()
                        .iter()
                        .filter(|line| !is_comment(line.trim_start()))
                        .copied()
                        .collect::<Vec<_>>();
                    body.push(self.joined_paragraph(&parts, depth)?);
                } else if next == *i && self.attached(lines, next) {
                    let attr = pending(lines, &mut next, mode);
                    let scope = (depth, Sections::Item(None));
                    self.block(lines, &mut next, path, scope, attr, &mut body)?;
                } else {
                    break;
                }
                *i = next;
            }
            entries.push((term, vec![body]));
        }
        self.mark_lines(
            NodeKind::DefinitionList,
            lines.get(start..*i).unwrap_or_default(),
        );
        Ok(Block::DefinitionList(entries))
    }

    fn joined_paragraph(&mut self, lines: &[&str], depth: usize) -> Result<Block> {
        let text = lines.join("\n");
        self.join(&text, lines);
        let inlines = self.inlines(&text, depth)?;
        self.mark(NodeKind::Para, &text);
        self.unjoin();
        Ok(Block::Para(inlines))
    }
}

fn list_attributes(attributes: &attrs::Attributes<'_>, start: i64) -> ListAttributes {
    let style = weavon_ast::match_name! { attributes.style(),
        "arabic" => ListNumberStyle::Decimal,
        "loweralpha" => ListNumberStyle::LowerAlpha,
        "upperalpha" => ListNumberStyle::UpperAlpha,
        "lowerroman" => ListNumberStyle::LowerRoman,
        "upperroman" => ListNumberStyle::UpperRoman,
        _ => ListNumberStyle::DefaultStyle,
    };
    ListAttributes {
        start: attributes
            .attr
            .get("start")
            .and_then(|value| value.parse().ok())
            .unwrap_or(start),
        style,
        ..ListAttributes::default()
    }
}

/// The first line from `i` that is not blank.
fn skip_blank(lines: &[&str], i: usize) -> usize {
    let rest = lines.get(i..).unwrap_or_default();
    let blank = rest.iter().take_while(|line| line.trim().is_empty());
    i + blank.count()
}

fn is_image(line: &str) -> bool {
    attrs::macro_args(line.trim_end(), "image::").is_some()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListKind {
    Bullet,
    Ordered,
    Callout,
}

#[derive(Clone, Copy)]
pub(in crate::reader) struct Marker<'a> {
    kind: ListKind,
    level: usize,
    start: i64,
    text: &'a str,
    indent: usize,
}

#[derive(Clone, Copy, Default)]
pub(super) struct ListScope<'a> {
    parent: Option<Marker<'a>>,
    definition: Option<usize>,
}

pub(super) fn marker(line: &str) -> Option<Marker<'_>> {
    let indent = line.len() - line.trim_start().len();
    let line = line.trim_start();
    let split = line.find([' ', '\t'])?;
    let tag = weavon_core::shared::str_to(line, split);
    let text = weavon_core::shared::str_from(line, split).trim_start();
    let (kind, level, start) = match tag.as_bytes().first()? {
        b'*' if tag.bytes().all(|ch| ch == b'*') => (ListKind::Bullet, tag.len(), 1),
        b'-' if tag == "-" => (ListKind::Bullet, 1, 1),
        b'.' if tag.bytes().all(|ch| ch == b'.') => (ListKind::Ordered, tag.len(), 1),
        b'<' if tag == "<.>" => (ListKind::Callout, 1, 1),
        b'<' => (
            ListKind::Callout,
            1,
            weavon_core::shared::str_from(tag, 1)
                .strip_suffix('>')?
                .parse()
                .ok()?,
        ),
        b'0'..=b'9' => (ListKind::Ordered, 1, tag.strip_suffix('.')?.parse().ok()?),
        _ => return None,
    };
    Some(Marker {
        kind,
        level,
        start,
        text,
        indent,
    })
}

pub(super) fn definition(line: &str) -> Option<(&str, usize, &str)> {
    #[cfg(test)]
    super::super::DEFINITION_CHECKS.with(|checks| checks.set(checks.get() + 1));
    let line = line.trim();
    let (term, rest) = line.split_once("::")?;
    let content = rest.trim_start_matches(':');
    let count = 2 + rest.len() - content.len();
    (!term.is_empty()
        && !term.contains([':', '[', ']'])
        && (content.is_empty() || content.starts_with([' ', '\t'])))
    .then(|| (term, count, content.trim()))
}

pub(super) fn callouts(text: &str) -> String {
    let mut result = String::new();
    let mut tail = text;
    let mut next = 1;
    while let Some((prefix, rest)) = tail.split_once('<') {
        result.push_str(prefix);
        if let Some(end) = rest.as_bytes().iter().take(4).position(|ch| *ch == b'>') {
            let value = weavon_core::shared::str_to(rest, end);
            let number = if value == "." {
                Some(next)
            } else {
                value.parse::<u32>().ok()
            };
            if let Some(number) = number.filter(|number| (1..=20).contains(number)) {
                if let Some(mark) = char::from_u32(0x245f + number) {
                    result.push(mark);
                }
                next = number + 1;
                tail = weavon_core::shared::str_from(rest, end + 1);
                continue;
            }
        }
        result.push('<');
        tail = rest;
    }
    result.push_str(tail);
    result
}

pub(super) fn ordered_style(style: &str) -> bool {
    weavon_ast::is_name!(
        style,
        "arabic" | "loweralpha" | "upperalpha" | "lowerroman" | "upperroman"
    )
}
