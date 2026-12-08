use weavon_ast::SortCold as _;

use crate::CrateResult as Result;
use weavon_ast::{Attr, Block, Caption, Format, Inline, ListAttributes, MetaValue};
use weavon_core::Extension;
use weavon_core::shared::auto_identifier;

use super::Parser;
use super::directives::{Affiliated, attributes, block_parameters, directive, words};
use super::lists::{ItemTightness, marker};
use super::tables::grid_table_len;
use crate::shared::code_line;

pub(super) fn heading(line: &str) -> Option<(i64, &str)> {
    let title = line.trim_start_matches('*');
    let level = line.len() - title.len();
    (level > 0 && title.starts_with([' ', '\t'])).then(|| (level as i64, title.trim()))
}

pub(super) fn heading_tags(title: &str) -> (&str, Vec<&str>) {
    let Some((text, tags)) = title
        .rsplit_once(char::is_whitespace)
        .or_else(|| title.starts_with(':').then_some(("", title)))
    else {
        return (title, vec![]);
    };
    let Some(tags) = tags
        .strip_prefix(':')
        .and_then(|tags| tags.strip_suffix(':'))
    else {
        return (title, vec![]);
    };
    let tags = tags.split(':').collect::<Vec<_>>();
    if tags.iter().all(|tag| {
        !tag.is_empty()
            && tag
                .chars()
                .all(|c| c.is_alphanumeric() || "_@#%".contains(c))
    }) {
        (text.trim_end(), tags)
    } else {
        (title, vec![])
    }
}

pub(super) fn block_mark<'a>(line: &'a str, prefix: &str) -> Option<(&'a str, &'a str)> {
    let line = line.trim_start();
    if !line.get(..prefix.len())?.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let tail = line.get(prefix.len()..)?;
    let (name, args) = tail.split_once(char::is_whitespace).unwrap_or((tail, ""));
    (!name.is_empty()).then(|| (name, args.trim()))
}

pub(super) fn note_definition(line: &str) -> Option<(&str, &str)> {
    let (label, body) = line.strip_prefix("[fn:")?.split_once(']')?;
    (!label.is_empty()
        && label
            .chars()
            .all(|c| c.is_alphanumeric() || "-_".contains(c))
        && (body.is_empty() || body.starts_with(char::is_whitespace)))
    .then(|| (label, body.trim_start()))
}

fn drawer(line: &str) -> Option<&str> {
    let name = line.trim().strip_prefix(':')?.strip_suffix(':')?;
    (!name.is_empty()
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || "-_".contains(c)))
    .then_some(name)
}

pub(super) fn fixed(line: &str) -> Option<&str> {
    let text = line.trim_start().strip_prefix(':')?;
    if text.is_empty() {
        Some(text)
    } else {
        text.strip_prefix(' ')
    }
}

fn rule(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 5 && line.bytes().all(|b| b == b'-')
}

pub(super) fn comment(line: &str) -> bool {
    line.trim_start()
        .strip_prefix('#')
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
}

fn latex_env(line: &str) -> Option<&str> {
    latex_name(line.trim_start().strip_prefix("\\begin{")?)
}

/// Returns `true` for a LaTeX math environment, which Org reads as inline text.
pub(super) fn math_environment(name: &str) -> bool {
    matches!(
        name.trim_end_matches('*'),
        "equation"
            | "align"
            | "gather"
            | "multline"
            | "flalign"
            | "alignat"
            | "eqnarray"
            | "displaymath"
            | "math"
    )
}

/// Returns the name of a dynamic block start line `#+BEGIN: NAME PARAMETERS`
/// and its parameters.
fn dynamic_block(line: &str) -> Option<(&str, &str)> {
    let rest = line.trim_start();
    if !rest.get(..8)?.eq_ignore_ascii_case("#+begin:") {
        return None;
    }
    let rest = weavon_core::shared::str_from(rest, 8).trim();
    let (name, args) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    (!name.is_empty()).then(|| (name, args.trim()))
}

fn dynamic_end(line: &str) -> bool {
    line.trim().eq_ignore_ascii_case("#+end:")
}

pub(super) fn latex_name(text: &str) -> Option<&str> {
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || b"*-_".contains(byte))
        .count();
    (len > 0 && text.as_bytes().get(len) == Some(&b'}'))
        .then(|| weavon_core::shared::str_to(text, len))
}

fn planning_entries(mut line: &str) -> Vec<(&str, &str)> {
    let mut entries = Vec::new();
    while let Some((key, rest)) = line.trim_start().split_once(char::is_whitespace) {
        let rest = rest.trim_start();
        let end = match (key, rest.as_bytes().first()) {
            ("SCHEDULED:" | "DEADLINE:" | "CLOSED:", Some(b'<')) => rest.find('>'),
            ("SCHEDULED:" | "DEADLINE:" | "CLOSED:", Some(b'[')) => rest.find(']'),
            _ => None,
        };
        let Some(end) = end else { break };
        if !rest.get(1..11).is_some_and(|date| {
            date.bytes().enumerate().all(|(i, byte)| {
                if matches!(i, 4 | 7) {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            })
        }) {
            break;
        }
        entries.push((key, &rest[..=end]));
        line = weavon_core::shared::str_from(rest, end + 1);
    }
    entries.sort_cold_by_key(|(key, _)| *key);
    entries
}

fn lookup_pos(entries: &[(usize, usize)], pos: usize) -> Option<usize> {
    entries
        .binary_search_by_key(&pos, |&(k, _)| k)
        .ok()
        .map(|i| entries[i].1)
}

pub(super) struct Boundaries {
    ends: Vec<(usize, usize)>,
    drawers: Vec<Option<usize>>,
    latex: Vec<(usize, usize)>,
    dynamic: Vec<(usize, usize)>,
}

impl Boundaries {
    pub(super) fn new(lines: &[&str]) -> Self {
        let mut next_end: Vec<(String, usize)> = Vec::new();
        let mut ends = Vec::new();
        let mut drawers = vec![None; lines.len()];
        let mut end_drawer = None;
        let mut latex = Vec::new();
        let mut latex_ends: Vec<(&str, usize)> = Vec::new();
        let mut dynamic = Vec::new();
        let mut dynamic_close = None;
        for (index, line) in lines.iter().enumerate().rev() {
            let bytes = line.as_bytes();
            let start = bytes
                .iter()
                .position(|&b| b != b' ' && b != b'\t')
                .unwrap_or(bytes.len());
            let trimmed = weavon_core::shared::str_from(line, start).trim();
            if trimmed.is_empty() {
                continue;
            }
            let first = trimmed.as_bytes()[0];
            if first == b'#' {
                if dynamic_end(trimmed) {
                    dynamic_close = Some(index);
                } else if dynamic_block(trimmed).is_some()
                    && let Some(end) = dynamic_close
                {
                    dynamic.push((index, end));
                }
                if let Some((name, _)) = block_mark(trimmed, "#+end_") {
                    let lower = name.to_ascii_lowercase();
                    if let Some((_, existing)) = next_end.iter_mut().find(|(k, _)| *k == lower) {
                        *existing = index;
                    } else {
                        next_end.push((lower, index));
                    }
                } else if let Some((name, args)) = block_mark(trimmed, "#+begin_")
                    && (!name.eq_ignore_ascii_case("export") || !args.is_empty())
                    && let Some(&(_, end)) =
                        next_end.iter().find(|(k, _)| k.eq_ignore_ascii_case(name))
                {
                    ends.push((index, end));
                }
            }
            // A LaTeX block ends with a line whose `\\end{NAME}` has no text after it.
            if trimmed.ends_with('}')
                && let Some(offset) = trimmed.rfind("\\end{")
                && let Some(env) = latex_name(weavon_core::shared::str_from(trimmed, offset + 5))
                && offset + 5 + env.len() + 1 == trimmed.len()
            {
                if let Some((_, existing)) = latex_ends.iter_mut().find(|(k, _)| *k == env) {
                    *existing = index;
                } else {
                    latex_ends.push((env, index));
                }
            }
            if first == b'\\'
                && let Some(env) = latex_env(trimmed)
                && let Some(&(_, end)) = latex_ends.iter().find(|(k, _)| *k == env)
            {
                latex.push((index, end));
            }
            if first == b':'
                && let Some(name) = drawer(trimmed)
            {
                if name.eq_ignore_ascii_case("end") {
                    end_drawer = Some(index);
                } else {
                    drawers[index] = end_drawer;
                }
            }
            if start == 0 && first == b'*' && heading(line).is_some() {
                end_drawer = None;
            }
        }
        ends.reverse();
        latex.reverse();
        dynamic.reverse();
        Self {
            ends,
            drawers,
            latex,
            dynamic,
        }
    }

    pub(super) fn block_end(&self, index: usize) -> Option<usize> {
        lookup_pos(&self.ends, index)
    }

    pub(super) fn opaque_end(&self, index: usize) -> Option<usize> {
        self.block_end(index)
            .or(self.drawers[index])
            .or_else(|| lookup_pos(&self.latex, index))
            .or_else(|| lookup_pos(&self.dynamic, index))
    }

    pub(super) fn headings<'a>(
        &self,
        lines: &'a [&'a str],
    ) -> impl Iterator<Item = (usize, i64, &'a str)> {
        let mut index = 0;
        std::iter::from_fn(move || {
            while let Some(line) = lines.get(index) {
                let position = index;
                index = self.opaque_end(index).unwrap_or(index) + 1;
                if let Some((level, title)) = heading(line) {
                    return Some((position, level, title));
                }
            }
            None
        })
    }

    pub(super) fn note_end(&self, lines: &[&str], mut index: usize) -> usize {
        while let Some(line) = lines.get(index) {
            if heading(line).is_some()
                || note_definition(line).is_some()
                || (line.trim().is_empty()
                    && lines
                        .get(index + 1)
                        .is_some_and(|line| line.trim().is_empty()))
            {
                break;
            }
            if let Some(end) = self
                .block_end(index)
                .or_else(|| lookup_pos(&self.dynamic, index))
            {
                index = end + 1;
                if lines.get(index).is_some_and(|line| line.trim().is_empty()) {
                    break;
                }
                continue;
            }
            index = self.opaque_end(index).unwrap_or(index) + 1;
        }
        index
    }
}

impl Parser<'_> {
    pub(super) fn blocks(&mut self, lines: &[&str], depth: usize) -> Result<Vec<Block>> {
        self.source_blocks(lines, depth, depth == 0 && self.select_active, false)
    }

    /// Reads the blocks of a list item from `lines[start..]` and updates
    /// `tightness` for paragraphs at this level.
    pub(super) fn item_blocks_from(
        &mut self,
        lines: &[&str],
        start: usize,
        boundaries: &Boundaries,
        depth: usize,
        tightness: &mut ItemTightness,
    ) -> Result<Vec<Block>> {
        self.source_blocks_inner(
            lines,
            start,
            boundaries,
            depth,
            false,
            false,
            Some((tightness, 0)),
        )
    }

    pub(super) fn source_blocks(
        &mut self,
        lines: &[&str],
        depth: usize,
        filter: bool,
        final_plain: bool,
    ) -> Result<Vec<Block>> {
        self.check_depth(depth)?;
        let boundaries = Boundaries::new(lines);
        self.source_blocks_inner(lines, 0, &boundaries, depth, filter, final_plain, None)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the list reader needs tightness tracking for blocks at this level only"
    )]
    fn source_blocks_inner(
        &mut self,
        lines: &[&str],
        start_index: usize,
        boundaries: &Boundaries,
        depth: usize,
        filter: bool,
        final_plain: bool,
        mut tightness: Option<(&mut ItemTightness, usize)>,
    ) -> Result<Vec<Block>> {
        self.check_depth(depth)?;
        let mut output = Vec::new();
        let mut index = start_index;
        let mut excluded = None;
        let selection = filter.then(|| self.selected_headings(lines, boundaries));
        let leading = (depth == 0)
            .then(|| lines.iter().position(|line| !comment(line)))
            .flatten();
        let mut selected = selection.is_none();
        let mut step_start = start_index;
        let mut step_len = 0;
        while let Some(&line) = lines.get(index) {
            if let Some((ref mut tightness, base)) = tightness
                && output.len() > step_len
            {
                tightness.push_blocks(base + step_start, base + index, &output[step_len..]);
            }
            step_start = index;
            step_len = output.len();
            if let Some((level, title)) = heading(line) {
                if excluded.is_some_and(|old| level > old) {
                    index += 1;
                    continue;
                }
                excluded = None;
                let (text, tags) = heading_tags(title);
                if text == "COMMENT"
                    || text.starts_with("COMMENT ")
                    || tags
                        .iter()
                        .any(|tag| self.exclude.iter().any(|excluded| excluded == tag))
                    || (tags.contains(&"ARCHIVE") && self.setting("arch", "headline") == "nil")
                {
                    excluded = Some(level);
                    index += 1;
                    continue;
                }
                selected = selection.as_ref().is_none_or(|entries| entries[index]);
                if !selected {
                    index += 1;
                    continue;
                }
                index += 1;
                let planning = lines
                    .get(index)
                    .map_or_else(Vec::new, |line| planning_entries(line));
                index += usize::from(!planning.is_empty());
                let mut attr = Attr::default();
                if lines
                    .get(index)
                    .and_then(|line| drawer(line))
                    .is_some_and(|name| name.eq_ignore_ascii_case("properties"))
                    && let Some(end) = boundaries.drawers[index]
                {
                    attr = heading_properties(lines.get(index + 1..end).unwrap_or_default());
                    index = end + 1;
                }
                output.push(self.header(level, text, &tags, attr, depth)?);
                if !planning.is_empty() && self.setting("p", "nil") == "t" {
                    output.push(planning_block(planning));
                }
                if tags.contains(&"ARCHIVE") && self.setting("arch", "headline") == "headline" {
                    excluded = Some(level);
                }
                continue;
            }
            if excluded.is_some() || (!selected && directive(line).is_none()) {
                index = boundaries.opaque_end(index).unwrap_or(index) + 1;
                continue;
            }
            if line.trim().is_empty() || comment(line) {
                index += 1;
                continue;
            }
            if note_definition(line).is_some() {
                let end = boundaries.note_end(lines, index + 1);
                index += 1;
                while index < end {
                    if let Some((key, value)) = directive(lines.get(index).copied().unwrap_or(""))
                        && super::directives::document_directive(key)
                    {
                        self.keyword(lines[index], key, value, depth, index + 1)?;
                    }
                    index = boundaries.opaque_end(index).unwrap_or(index) + 1;
                }
                continue;
            }
            let start = index;
            let mut affiliated = Affiliated::default();
            while lines.get(index).is_some_and(|line| affiliated.read(line)) {
                index += 1;
            }
            let Some(&line) = lines.get(index) else {
                output.extend(
                    lines
                        .get(start..index)
                        .unwrap_or_default()
                        .iter()
                        .map(|line| raw_org(line)),
                );
                break;
            };
            if let Some(count) = grid_table_len(lines.get(index..).unwrap_or_default()) {
                output.push(self.grid_table(
                    lines.get(index..index + count).unwrap_or_default(),
                    &affiliated,
                    depth,
                )?);
                index += count;
                continue;
            }
            if line.trim_start().starts_with('|') {
                let first = index;
                while lines
                    .get(index)
                    .is_some_and(|line| line.trim_start().starts_with('|'))
                {
                    index += 1;
                }
                output.push(self.table(
                    lines.get(first..index).unwrap_or_default(),
                    &affiliated,
                    depth,
                )?);
                continue;
            }
            if let Some((name, args)) = block_mark(line, "#+begin_")
                && let Some(end) = boundaries.block_end(index)
            {
                let parsed = self.greater(
                    name,
                    args,
                    lines.get(index + 1..end).unwrap_or_default(),
                    &affiliated,
                    depth,
                )?;
                index = end + 1;
                output.extend(parsed);
                if name.eq_ignore_ascii_case("src")
                    && let Some((res_start, res_finish)) = result_range(
                        lines,
                        boundaries,
                        index,
                        self.enabled(Extension::FancyLists),
                    )
                {
                    if let Some((ref mut tightness, base)) = tightness
                        && output.len() > step_len
                    {
                        tightness.push_blocks(base + step_start, base + index, &output[step_len..]);
                    }
                    let attr = code_attributes("src", args, &affiliated).map(|(attr, _)| attr);
                    if matches!(
                        attr.as_ref().and_then(|attr| attr.get("exports")),
                        Some("results" | "both")
                    ) {
                        let result_lines = lines.get(res_start..res_finish).unwrap_or_default();
                        let result_blocks = if let Some((ref mut tightness, base)) = tightness {
                            let result_boundaries = Boundaries::new(result_lines);
                            self.source_blocks_inner(
                                result_lines,
                                0,
                                &result_boundaries,
                                depth + 1,
                                false,
                                false,
                                Some((tightness, base + res_start)),
                            )?
                        } else {
                            self.blocks(result_lines, depth + 1)?
                        };
                        output.extend(result_blocks);
                    }
                    index = res_finish;
                    step_start = index;
                    step_len = output.len();
                }
                continue;
            }
            if let Some((name, args)) = dynamic_block(line)
                && let Some(end) = lookup_pos(&boundaries.dynamic, index)
            {
                let body = self.blocks(lines.get(index + 1..end).unwrap_or_default(), depth + 1)?;
                let mut attr = Attr::new("", vec![weavon_core::shared::text_from(name)], vec![]);
                attr.attributes.extend(block_parameters(args));
                output.push(Block::div(attr, body));
                index = end + 1;
                continue;
            }
            if start < index {
                if line.trim_start().starts_with("[[") && line.trim_end().ends_with("]]") {
                    let inlines = self.inlines(line.trim(), depth + 1)?;
                    if let [Inline::Image(_)] = inlines.as_slice() {
                        output.push(self.figure(inlines, &affiliated, depth)?);
                        index += 1;
                        continue;
                    }
                }
                output.extend(lines[start..index].iter().map(|line| raw_org(line)));
                continue;
            }
            if let Some((key, value)) = directive(line) {
                output.extend(self.keyword(line, key, value, depth, index + 1)?);
                index += 1;
                continue;
            }
            if line.trim_start().starts_with("#+") {
                output.push(raw_org(line));
                index += 1;
                continue;
            }
            if let Some(name) = drawer(line)
                && let Some(end) = boundaries.drawers[index]
                && !name.eq_ignore_ascii_case("end")
            {
                let name = name.to_uppercase();
                let settings = self.setting("d", "t");
                let names = settings
                    .trim_matches(['(', ')'])
                    .split_whitespace()
                    .map(|name| name.trim_matches('"'));
                let has_name = names
                    .into_iter()
                    .any(|item| item.eq_ignore_ascii_case(&name));
                if name == "PROPERTIES" {
                    let properties = if leading == Some(index) {
                        lines.get(index + 1..end).unwrap_or_default()
                    } else {
                        &[]
                    };
                    for line in properties {
                        if let Some((key, value)) = property(line) {
                            self.meta.insert(
                                key.to_ascii_lowercase(),
                                MetaValue::MetaString(weavon_core::shared::text_from(value)),
                            );
                        }
                    }
                } else if settings == "t"
                    || (settings.starts_with('(') && (settings.starts_with("(not ") != has_name))
                {
                    let contents =
                        self.blocks(lines.get(index + 1..end).unwrap_or_default(), depth + 1)?;
                    output.push(Block::div(
                        Attr::new(
                            "",
                            vec![
                                weavon_core::shared::text_owned(name),
                                weavon_core::shared::text_from("drawer"),
                            ],
                            vec![],
                        ),
                        contents,
                    ));
                }
                index = end + 1;
                continue;
            }
            if fixed(line).is_some() {
                let mut text = String::new();
                while let Some(value) = lines.get(index).and_then(|line| fixed(line)) {
                    text.push_str(value);
                    text.push('\n');
                    index += 1;
                }
                output.push(Block::code_block(
                    Attr::default(),
                    weavon_core::shared::text_owned(text),
                ));
                continue;
            }
            if rule(line) {
                output.push(Block::HorizontalRule);
                index += 1;
                continue;
            }
            if let Some(item) = marker(line, self.enabled(Extension::FancyLists)) {
                let (block, count) = self.list(lines, index, boundaries, item, depth)?;
                output.push(block);
                index += count;
                if self.in_plain_item {
                    index = self.after_nested_list(lines, index, boundaries, &mut output, depth)?;
                }
                continue;
            }
            if self.setting("tex", "t") != "verbatim"
                && let Some(end) = lookup_pos(&boundaries.latex, index)
                && latex_env(line).is_some_and(|env| !math_environment(env))
            {
                if self.setting("tex", "t") != "nil" {
                    let text = lines[index..=end].join("\n");
                    output.push(Block::raw_block(
                        Format::new("latex"),
                        weavon_core::shared::text_owned(weavon_data::concat2(&text, "\n")),
                    ));
                }
                index = end + 1;
                continue;
            }
            index = self.paragraph_end(lines, boundaries, index);
            let paragraph = lines.get(start..index).unwrap_or_default().join("\n");
            let inlines = self.inlines(&paragraph, depth + 1)?;
            if !inlines.is_empty() {
                output.push(if final_plain && index == lines.len() {
                    Block::Plain(inlines)
                } else {
                    Block::Para(inlines)
                });
            }
        }
        if let Some((ref mut tightness, base)) = tightness
            && output.len() > step_len
        {
            tightness.push_blocks(base + step_start, base + index, &output[step_len..]);
        }
        let maximum = self.setting("H", "3").parse().unwrap_or(3);
        let mut blocks = output.into_iter().peekable();
        let mut flattened = Vec::new();
        while let Some(block) = blocks.next() {
            if let Block::Header(b) = &block {
                let (level, _, _) = &**b;
                if *level > maximum {
                    if let Block::Header(b) = block {
                        let (_, _, text) = *b;
                        flattened.push(Block::Para(text));
                    }
                    continue;
                }
                let can_list = *level == maximum;
                flattened.push(block);
                if can_list {
                    while blocks
                        .peek()
                        .is_some_and(|block| !matches!(block, Block::Header(_)))
                    {
                        flattened.extend(blocks.next());
                    }
                    if matches!(blocks.peek(), Some(Block::Header(b)) if b.0 > maximum) {
                        flattened.push(self.section_list(&mut blocks, maximum, depth + 1)?);
                    }
                }
            } else {
                flattened.push(block);
            }
        }
        Ok(flattened)
    }

    /// Reads the first element after a list nested in a bullet or ordered list
    /// item, where Pandoc does not start a table: a table line starts a
    /// paragraph, and the first affiliated keyword before a table stays a raw
    /// line. Returns the index to go on from.
    fn after_nested_list(
        &mut self,
        lines: &[&str],
        mut index: usize,
        boundaries: &Boundaries,
        output: &mut Vec<Block>,
        depth: usize,
    ) -> Result<usize> {
        while lines.get(index).is_some_and(|line| line.trim().is_empty()) {
            index += 1;
        }
        let Some(&line) = lines.get(index) else {
            return Ok(index);
        };
        let table_line = |line: &str| line.trim_start().starts_with('|');
        if table_line(line) {
            let end = self.paragraph_end(lines, boundaries, index);
            let paragraph = lines.get(index..end).unwrap_or_default().join("\n");
            output.push(Block::Para(self.inlines(&paragraph, depth + 1)?));
            return Ok(end);
        }
        let mut affiliated = Affiliated::default();
        let mut end = index;
        while lines.get(end).is_some_and(|line| affiliated.read(line)) {
            end += 1;
        }
        if end > index && lines.get(end).is_some_and(|line| table_line(line)) {
            output.push(raw_org(line));
            index += 1;
        }
        Ok(index)
    }

    pub(super) fn paragraph_end(
        &self,
        lines: &[&str],
        boundaries: &Boundaries,
        start: usize,
    ) -> usize {
        let verbatim = self.setting("tex", "t") == "verbatim";
        // A LaTeX math environment is inline text: the paragraph goes on after it.
        let inline_end = |index: usize| {
            lookup_pos(&boundaries.latex, index).filter(|_| {
                !verbatim
                    && latex_env(lines.get(index).copied().unwrap_or(""))
                        .is_some_and(math_environment)
            })
        };
        let mut index = inline_end(start).unwrap_or(start) + 1;
        while let Some(line) = lines.get(index) {
            if let Some(end) = inline_end(index) {
                index = end + 1;
                continue;
            }
            if line.trim().is_empty()
                || heading(line).is_some()
                || comment(line)
                || line.trim_start().starts_with('|')
                || line.trim_start().starts_with("+-")
                || line.trim_start().starts_with("#+")
                || marker(line, self.enabled(Extension::FancyLists)).is_some()
                || note_definition(line).is_some()
                || fixed(line).is_some()
                || rule(line)
                || boundaries.drawers[index].is_some()
                || (!verbatim && lookup_pos(&boundaries.latex, index).is_some())
            {
                break;
            }
            index += 1;
        }
        index
    }

    fn section_list(
        &self,
        blocks: &mut std::iter::Peekable<std::vec::IntoIter<Block>>,
        parent: i64,
        depth: usize,
    ) -> Result<Block> {
        self.check_depth(depth)?;
        let mut items = Vec::new();
        while matches!(blocks.peek(), Some(Block::Header(b)) if b.0 > parent) {
            let Some(Block::Header(b)) = blocks.next() else {
                break;
            };
            let (level, _, title) = *b;
            let mut item = vec![Block::Para(title)];
            while blocks
                .peek()
                .is_some_and(|block| !matches!(block, Block::Header(_)))
            {
                item.extend(blocks.next());
            }
            if matches!(blocks.peek(), Some(Block::Header(b)) if b.0 > level) {
                item.push(self.section_list(blocks, level, depth + 1)?);
            }
            items.push(item);
        }
        Ok(Block::ordered_list(ListAttributes::default(), items))
    }

    fn selected_headings(&self, lines: &[&str], boundaries: &Boundaries) -> Vec<bool> {
        let mut entries = vec![false; lines.len()];
        let mut ancestors = Vec::<(i64, usize, bool)>::new();
        for (position, level, title) in boundaries.headings(lines) {
            while ancestors
                .last()
                .is_some_and(|(previous, _, _)| *previous >= level)
            {
                ancestors.pop();
            }
            let tagged = heading_tags(title)
                .1
                .iter()
                .any(|tag| self.select.iter().any(|item| item == tag));
            if tagged {
                for (_, index, _) in ancestors.iter().rev() {
                    if entries[*index] {
                        break;
                    }
                    entries[*index] = true;
                }
            }
            let active = tagged || ancestors.last().is_some_and(|(_, _, active)| *active);
            entries[position] = active;
            ancestors.push((level, position, active));
        }
        entries
    }

    fn header(
        &mut self,
        level: i64,
        title: &str,
        tags: &[&str],
        mut attr: Attr,
        depth: usize,
    ) -> Result<Block> {
        let (word, rest) = title.split_once(char::is_whitespace).unwrap_or((title, ""));
        let keyword = self
            .keywords
            .iter()
            .find(|(k, _)| k == word)
            .map(|&(_, done)| done)
            .filter(|_| !rest.is_empty() || !tags.is_empty());
        let title = if keyword.is_some() {
            rest.trim_start()
        } else {
            title
        };
        let text = self.inlines(title, depth + 1)?;
        if attr.id.is_empty() && self.enabled(Extension::AutoIdentifiers) {
            let base = auto_identifier(&text, self.options.extensions);
            if base.is_empty() {
                self.empty_headings += 1;
                attr.id = self.ids.unique(&weavon_data::prefix_u64(
                    "section-",
                    (self.empty_headings) as u64,
                ));
            } else {
                attr.id = self.ids.unique(&base);
            }
        } else if !attr.id.is_empty() {
            self.ids.register(&attr.id);
        }
        let mut content = Vec::new();
        if let Some(done) = keyword.filter(|_| self.setting("todo", "t") != "nil") {
            content.push(Inline::span(
                Attr::new(
                    "",
                    vec![
                        weavon_core::shared::text_from(if done { "done" } else { "todo" }),
                        weavon_core::shared::text_from(word),
                    ],
                    vec![],
                ),
                vec![Inline::Str(weavon_core::shared::text_from(word))],
            ));
            if !text.is_empty() {
                content.push(Inline::Space);
            }
        }
        content.extend(text);
        if !tags.is_empty() && self.setting("tags", "t") != "nil" {
            content.push(Inline::Space);
            for (i, tag) in tags.iter().enumerate() {
                if i > 0 {
                    content.push(Inline::Str(weavon_core::shared::text_from("\u{a0}")));
                }
                content.push(Inline::span(
                    Attr::new(
                        "",
                        vec![weavon_core::shared::text_from("tag")],
                        vec![(
                            weavon_core::shared::text_from("tag-name"),
                            weavon_core::shared::text_from(tag),
                        )],
                    ),
                    vec![Inline::SmallCaps(vec![Inline::Str(
                        weavon_core::shared::text_from(tag),
                    )])],
                ));
            }
        }
        Ok(Block::header(
            level.saturating_add(self.heading_shift).max(1),
            attr,
            content,
        ))
    }

    pub(super) fn caption(&mut self, affiliated: &Affiliated<'_>, depth: usize) -> Result<Caption> {
        let text = self.inlines(&affiliated.caption, depth + 1)?;
        Ok(Caption {
            short: None,
            long: if text.is_empty() {
                vec![]
            } else {
                vec![Block::Plain(text)]
            },
        })
    }

    fn figure(
        &mut self,
        mut inlines: Vec<Inline>,
        affiliated: &Affiliated<'_>,
        depth: usize,
    ) -> Result<Block> {
        if !affiliated.caption.is_empty() {
            return Ok(Block::figure(
                affiliated.attr(),
                self.caption(affiliated, depth)?,
                vec![Block::Plain(inlines)],
            ));
        }
        if let Some(Inline::Image(b)) = inlines.first_mut() {
            let (attr, _, _) = &mut **b;
            *attr = affiliated.attr();
        }
        Ok(Block::Para(inlines))
    }

    fn greater(
        &mut self,
        name: &str,
        args: &str,
        lines: &[&str],
        affiliated: &Affiliated<'_>,
        depth: usize,
    ) -> Result<Vec<Block>> {
        let kind = name.to_ascii_lowercase();
        let block = match kind.as_str() {
            "comment" => return Ok(vec![]),
            "quote" => Block::BlockQuote(self.blocks(lines, depth + 1)?),
            "export" | "html" | "latex" | "ascii" => {
                let format = if kind == "export" {
                    args.split_whitespace()
                        .next()
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                } else {
                    kind
                };
                Block::raw_block(
                    Format::new(format),
                    weavon_core::shared::text_owned(block_text(lines, false, false)),
                )
            }
            "src" | "example" => {
                let (mut attr, preserve) =
                    code_attributes(&kind, args, affiliated).unwrap_or_default();
                if matches!(attr.get("exports"), Some("none" | "results")) {
                    return Ok(vec![]);
                }
                if attr.id.is_empty() {
                    attr.id = weavon_core::shared::text_from(affiliated.id);
                }
                let code = Block::code_block(
                    attr,
                    weavon_core::shared::text_owned(block_text(lines, preserve, true)),
                );
                if affiliated.caption.is_empty() {
                    code
                } else {
                    let title = Block::div(
                        Attr::new("", vec![weavon_core::shared::text_from("caption")], vec![]),
                        self.caption(affiliated, depth)?.long,
                    );
                    Block::div(
                        Attr::new(
                            "",
                            vec![weavon_core::shared::text_from("captioned-content")],
                            vec![],
                        ),
                        vec![title, code],
                    )
                }
            }
            "verse" => {
                let mut verse = Vec::new();
                let common = common_indent(lines);
                for line in lines {
                    let text = line.trim_start_matches([' ', '\t']);
                    let mut inlines = self.inlines(text, depth + 1)?;
                    let indent = (line.len() - text.len()).saturating_sub(common);
                    if indent > 0 && !inlines.is_empty() {
                        match inlines.first_mut() {
                            Some(Inline::Str(str)) => str.insert_str(0, &"\u{a0}".repeat(indent)),
                            _ => inlines.insert(
                                0,
                                Inline::Str(weavon_core::shared::text_owned(
                                    "\u{a0}".repeat(indent),
                                )),
                            ),
                        }
                    }
                    verse.push(inlines);
                }
                Block::LineBlock(verse)
            }
            "abstract" if name == "abstract" => {
                let body = self.blocks(lines, depth + 1)?;
                self.meta.insert("abstract", MetaValue::MetaBlocks(body));
                return Ok(vec![]);
            }
            _ => {
                let mut body = self.blocks(lines, depth + 1)?;
                let mut attr = affiliated.attr();
                if let Some(class) = attr.get("class") {
                    attr.classes = class.split_whitespace().map(Into::into).collect();
                    attr.attributes.retain(|(key, _)| key != "class");
                }
                if matches!(
                    kind.as_str(),
                    "note" | "tip" | "important" | "caution" | "warning"
                ) {
                    let title = weavon_data::concat2(
                        &(weavon_core::shared::str_to(&kind, 1).to_ascii_uppercase()),
                        weavon_core::shared::str_from(&kind, 1),
                    );
                    body.insert(
                        0,
                        Block::div(
                            Attr::new("", vec![weavon_core::shared::text_from("title")], vec![]),
                            vec![Block::Para(vec![Inline::Str(
                                weavon_core::shared::text_owned(title),
                            )])],
                        ),
                    );
                    attr.classes.push(weavon_core::shared::text_owned(kind));
                } else {
                    attr.classes.push(weavon_core::shared::text_from(name));
                    attr.attributes.extend(block_parameters(args));
                }
                Block::div(attr, body)
            }
        };
        Ok(vec![block])
    }
}

fn planning_block(entries: Vec<(&str, &str)>) -> Block {
    let mut content = Vec::new();
    for (key, timestamp) in entries {
        if !content.is_empty() {
            content.push(Inline::Space);
        }
        content.push(Inline::Strong(vec![Inline::Str(
            weavon_core::shared::text_from(key),
        )]));
        content.push(Inline::Space);
        content.push(Inline::Emph(vec![Inline::Str(
            weavon_core::shared::text_from(timestamp),
        )]));
    }
    Block::Plain(content)
}

fn raw_org(line: &str) -> Block {
    Block::raw_block(
        Format::new("org"),
        weavon_core::shared::text_from(line.trim_start()),
    )
}

/// Returns the lines of the results of a source block: the element after a
/// `#+RESULTS:` line, or an element whose affiliated keywords include one.
fn result_range(
    lines: &[&str],
    boundaries: &Boundaries,
    index: usize,
    fancy: bool,
) -> Option<(usize, usize)> {
    let offset = lines
        .get(index..)
        .unwrap_or_default()
        .iter()
        .position(|line| !line.trim().is_empty())?;
    let mark = index + offset;
    if results_marker(lines.get(mark).copied().unwrap_or("")) {
        return Some((mark + 1, result_end(lines, boundaries, mark + 1, fancy)));
    }
    let keywords = affiliated_lines(lines.get(mark..).unwrap_or_default());
    lines
        .get(mark..mark + keywords)
        .unwrap_or_default()
        .iter()
        .any(|line| results_marker(line))
        .then(|| (mark, result_end(lines, boundaries, mark, fancy)))
}

fn results_marker(line: &str) -> bool {
    !line.starts_with([' ', '\t'])
        && directive(line)
            .is_some_and(|(key, value)| key.eq_ignore_ascii_case("results") && value.is_empty())
}

fn affiliated_lines(lines: &[&str]) -> usize {
    let mut affiliated = Affiliated::default();
    lines
        .iter()
        .take_while(|line| affiliated.read(line))
        .count()
}

/// Returns the end of the element that starts at `start`. Affiliated keywords
/// before an element that does not take them are each an element of their own.
fn result_end(lines: &[&str], boundaries: &Boundaries, start: usize, fancy: bool) -> usize {
    let keywords = affiliated_lines(lines.get(start..).unwrap_or_default());
    let element = start + keywords;
    let first = lines.get(element).copied().unwrap_or_default();
    if let Some(count) = grid_table_len(lines.get(element..).unwrap_or_default()) {
        element + count
    } else if first.trim_start().starts_with('|') {
        element
            + lines
                .get(element..)
                .unwrap_or_default()
                .iter()
                .take_while(|line| line.trim_start().starts_with('|'))
                .count()
    } else if let Some(end) = lookup_pos(&boundaries.ends, element) {
        end + 1
    } else if keywords > 0 {
        start + 1
    } else if fixed(first).is_some() {
        element
            + lines
                .get(element..)
                .unwrap_or_default()
                .iter()
                .take_while(|line| fixed(line).is_some())
                .count()
    } else {
        element
            + lines
                .get(element..)
                .unwrap_or_default()
                .iter()
                .take_while(|line| {
                    !line.trim().is_empty()
                        && directive(line).is_none()
                        && heading(line).is_none()
                        && marker(line, fancy).is_none()
                })
                .count()
    }
}

fn property(line: &str) -> Option<(&str, &str)> {
    line.trim()
        .strip_prefix(':')?
        .split_once(':')
        .map(|(key, value)| (key, value.trim()))
}

fn heading_properties(lines: &[&str]) -> Attr {
    let mut attr = Attr::default();
    let mut id = "";
    for line in lines {
        if let Some((key, value)) = property(line) {
            match key.to_ascii_lowercase().as_str() {
                "custom_id" => attr.id = weavon_core::shared::text_from(value),
                "id" => id = value,
                "class" => attr
                    .classes
                    .extend(value.split_whitespace().map(Into::into)),
                "unnumbered" if value != "nil" => attr
                    .classes
                    .push(weavon_core::shared::text_from("unnumbered")),
                "unnumbered" => {}
                key => attr.attributes.push((
                    weavon_core::shared::text_from(key),
                    weavon_core::shared::text_from(value),
                )),
            }
        }
    }
    if attr.id.is_empty() {
        attr.id = weavon_core::shared::text_from(id);
    }
    attr
}

fn common_indent(lines: &[&str]) -> usize {
    lines
        .iter()
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start_matches([' ', '\t']).len())
        .min()
        .unwrap_or(0)
}

fn block_text(lines: &[&str], preserve: bool, unescape: bool) -> String {
    let indent = if preserve { 0 } else { common_indent(lines) };
    let mut text = String::new();
    for line in lines {
        let leading = line.len() - line.trim_start_matches([' ', '\t']).len();
        let line = weavon_core::shared::str_from(line, leading.min(indent));
        if unescape {
            text.push_str(&code_line(line, false));
        } else {
            text.push_str(line);
        }
        text.push('\n');
    }
    text
}

/// Adds the classes and attributes for the language of a source block.
pub(super) fn language(lang: &str, attr: &mut Attr) {
    if let Some(lang) = lang.strip_prefix("jupyter-") {
        attr.classes.extend([
            weavon_core::shared::text_from(lang),
            weavon_core::shared::text_from("code"),
        ]);
        return;
    }
    let mapped = match lang {
        "C" => "c",
        "R" => "r",
        "emacs-lisp" | "lisp" => "commonlisp",
        "js" => "javascript",
        "sh" => "bash",
        "sqlite" => "sql",
        _ => lang,
    };
    attr.classes.push(weavon_core::shared::text_from(mapped));
    if mapped != lang {
        attr.attributes.push((
            weavon_core::shared::text_from("org-language"),
            weavon_core::shared::text_from(lang),
        ));
    }
}

fn code_attributes(kind: &str, args: &str, affiliated: &Affiliated<'_>) -> Option<(Attr, bool)> {
    let mut attr = Attr::default();
    let mut args = words(args).peekable();
    if kind == "src"
        && let Some(lang) = args.next()
    {
        if !lang
            .chars()
            .all(|c| c.is_alphanumeric() || "-_".contains(c))
        {
            return None;
        }
        language(lang, &mut attr);
    }
    let mut preserve = false;
    if args.next_if_eq(&"-i").is_some() {
        preserve = true;
    }
    if args.next_if_eq(&"-l").is_some() {
        args.next()?;
    }
    if let Some(flag) = args.next_if(|word| matches!(*word, "-n" | "+n")) {
        let start = args
            .next_if(|word| word.parse::<i64>().is_ok())
            .unwrap_or_default();
        if !start.is_empty() && args.peek().is_some() {
            return None;
        }
        attr.classes
            .push(weavon_core::shared::text_from("numberLines"));
        if flag == "+n" {
            attr.classes
                .push(weavon_core::shared::text_from("continuedSourceBlock"));
        }
        attr.attributes.push((
            weavon_core::shared::text_from("startFrom"),
            weavon_core::shared::text_from(start),
        ));
    }
    if args.peek().is_some_and(|word| !word.starts_with(':')) {
        return None;
    }
    for (key, value) in &affiliated.html {
        if key == "id" {
            attr.id.clone_from(value);
        } else {
            attr.attributes.push((key.clone(), value.clone()));
        }
    }
    if !affiliated.id.is_empty() {
        attr.id = weavon_core::shared::text_from(affiliated.id);
    }
    attr.attributes
        .extend(attributes(&args.collect::<Vec<_>>().join(" ")));
    Some((attr, preserve))
}
