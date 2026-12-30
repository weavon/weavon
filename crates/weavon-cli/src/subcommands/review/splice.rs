//! Markdown byte splicing and roundtrip AST verification for `weavon review pull`.
use super::super::document::{LoadOptions, load_bytes, native_context};
use super::{Result, failed, has_inline_markup, rm};
use rm::BlockKind;
use weavon::ast::{Attr, Block, Inline, Pandoc, QuoteType};
use weavon::{CompatMode, Extension, Reader, ReaderOptions, WrapOption, Writer, WriterOptions};

pub(super) struct SourceMap {
    pub(super) normalized: String,
    norm_to_raw: Vec<usize>,
    eol: &'static str,
}

impl SourceMap {
    pub(super) fn from_raw(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(failed)?;
        let eol = if text.contains("\r\n") {
            "\r\n"
        } else if text.contains('\r') {
            "\r"
        } else {
            "\n"
        };
        let raw = text.as_bytes();
        let mut raw_pos = if text.starts_with('\u{feff}') { 3 } else { 0 };
        let cap = raw.len().saturating_sub(raw_pos);
        let mut normalized = Vec::with_capacity(cap);
        let mut norm_to_raw = Vec::with_capacity(cap + 1);
        while raw_pos < raw.len() {
            norm_to_raw.push(raw_pos);
            if raw[raw_pos] == b'\r' {
                normalized.push(b'\n');
                raw_pos += if raw.get(raw_pos + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
            } else {
                normalized.push(raw[raw_pos]);
                raw_pos += 1;
            }
        }
        norm_to_raw.push(raw.len());
        let normalized = String::from_utf8(normalized).map_err(failed)?;
        Ok(Self {
            normalized,
            norm_to_raw,
            eol,
        })
    }

    pub(super) fn map_range(
        &self,
        range: std::ops::Range<usize>,
    ) -> Option<std::ops::Range<usize>> {
        let start = *self.norm_to_raw.get(range.start)?;
        let end = *self.norm_to_raw.get(range.end)?;
        (start <= end).then_some(start..end)
    }

    fn with_eol(&self, text: &str) -> String {
        if self.eol == "\n" {
            text.to_owned()
        } else {
            text.replace('\n', self.eol)
        }
    }
}

pub(super) fn normalize_lf(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

fn render_markdown(block: Block, wrap: WrapOption, smart: bool) -> Result<String> {
    let Some(Writer::Text(writer)) =
        weavon::formats::writer_with_mode("markdown", CompatMode::Native)
    else {
        return Err(failed("No Markdown writer."));
    };
    let doc = Pandoc {
        blocks: vec![block],
        ..Pandoc::default()
    };
    let mut opts = WriterOptions::default();
    opts.extensions = weavon::default_extensions("markdown");
    if !smart {
        opts.extensions.disable(Extension::Smart);
    }
    opts.native_features = true;
    opts.wrap_text = wrap;
    let out = writer.write(&doc, &opts, &mut native_context())?;
    Ok(out.trim_end_matches('\n').to_owned())
}

fn read_markdown_doc(text: &str) -> Result<Pandoc> {
    let Some(Reader::Text(reader)) =
        weavon::formats::reader_with_mode("markdown", CompatMode::Native)
    else {
        return Err(failed("No Markdown reader."));
    };
    let mut opts = ReaderOptions::default();
    opts.extensions = weavon::default_extensions("markdown");
    opts.native_features = true;
    let sources = weavon::Sources(vec![weavon::Source {
        name: "".into(),
        text: text.into(),
    }]);
    Ok(reader.read(&sources, &opts, &mut native_context())?)
}

fn text_to_inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (line_idx, line) in text.split('\n').enumerate() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line_idx > 0 {
            out.push(Inline::LineBreak);
        }
        let mut word = String::new();
        for ch in line.chars() {
            if matches!(ch, ' ' | '\t') {
                if !word.is_empty() {
                    out.push(Inline::Str(std::mem::take(&mut word).into()));
                }
                if !matches!(out.last(), Some(Inline::Space)) && !out.is_empty() {
                    out.push(Inline::Space);
                }
            } else {
                word.push(ch);
            }
        }
        if !word.is_empty() {
            out.push(Inline::Str(word.into()));
        } else if matches!(out.last(), Some(Inline::Space)) {
            out.pop();
        }
    }
    out
}

fn push_coalesced_inlines(inlines: &[Inline], out: &mut Vec<Inline>) {
    let push_str = |text: &str, out: &mut Vec<Inline>| {
        if let Some(Inline::Str(prev)) = out.last_mut() {
            let mut combined = prev.to_string();
            combined.push_str(text);
            *prev = combined.into();
        } else {
            out.push(Inline::Str(text.into()));
        }
    };
    for inline in inlines {
        match inline {
            Inline::Str(s) => push_str(s, out),
            Inline::SoftBreak => out.push(Inline::Space),
            Inline::Quoted(kind, inner) => {
                let (open, close) = match kind {
                    QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
                    QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
                };
                push_str(open, out);
                push_coalesced_inlines(inner, out);
                push_str(close, out);
            }
            other => out.push(other.clone()),
        }
    }
}

fn coalesce_inlines(inlines: &[Inline]) -> Vec<Inline> {
    let mut out = Vec::with_capacity(inlines.len());
    push_coalesced_inlines(inlines, &mut out);
    out
}

#[derive(PartialEq)]
enum InlineAtom<'a> {
    Char(char),
    Space,
    Other(&'a Inline),
}

struct InlineCursor<'a> {
    inlines: &'a [Inline],
    index: usize,
    byte_offset: usize,
}

impl<'a> InlineCursor<'a> {
    fn new(inlines: &'a [Inline]) -> Self {
        Self {
            inlines,
            index: 0,
            byte_offset: 0,
        }
    }

    fn next_atom(&mut self) -> Option<InlineAtom<'a>> {
        while let Some(inline) = self.inlines.get(self.index) {
            match inline {
                Inline::Str(s) => {
                    if let Some(ch) = s[self.byte_offset..].chars().next() {
                        self.byte_offset += ch.len_utf8();
                        return Some(InlineAtom::Char(ch));
                    }
                    self.index += 1;
                    self.byte_offset = 0;
                }
                Inline::Space => {
                    self.index += 1;
                    self.byte_offset = 0;
                    return Some(InlineAtom::Space);
                }
                other => {
                    self.index += 1;
                    self.byte_offset = 0;
                    return Some(InlineAtom::Other(other));
                }
            }
        }
        None
    }
}

fn inlines_match(actual: &[Inline], expected: &[Inline]) -> bool {
    let a = coalesce_inlines(actual);
    let e = coalesce_inlines(expected);
    if a == e {
        return true;
    }
    let mut ac = InlineCursor::new(&a);
    let mut ec = InlineCursor::new(&e);
    let mut prev_was_dot = false;
    loop {
        match (ac.next_atom(), ec.next_atom()) {
            (None, None) => return true,
            (Some(InlineAtom::Char('\u{00a0}')), Some(InlineAtom::Space)) if prev_was_dot => {
                prev_was_dot = false;
            }
            (Some(at), Some(et)) if at == et => {
                prev_was_dot = at == InlineAtom::Char('.');
            }
            _ => return false,
        }
    }
}

fn block_ast_matches(actual: &Block, expected: &Block) -> bool {
    match (actual, expected) {
        (Block::Para(a), Block::Para(e)) | (Block::Plain(a), Block::Plain(e)) => {
            inlines_match(a, e)
        }
        (Block::Header(a), Block::Header(e)) => a.0 == e.0 && inlines_match(&a.2, &e.2),
        _ => false,
    }
}

fn rendered_matches_intended(rendered: &str, intended: &Block) -> Result<bool> {
    let standalone = read_markdown_doc(rendered)?;
    if standalone.blocks.len() != 1 || !block_ast_matches(&standalone.blocks[0], intended) {
        return Ok(false);
    }
    let after = read_markdown_doc(&format!("Anchor.\n\n{rendered}\n"))?;
    if after.blocks.len() != 2 || !block_ast_matches(&after.blocks[1], intended) {
        return Ok(false);
    }
    let before = read_markdown_doc(&format!("{rendered}\n\nAnchor.\n"))?;
    if before.blocks.len() != 2 || !block_ast_matches(&before.blocks[0], intended) {
        return Ok(false);
    }
    Ok(true)
}

fn escape_markdown_triggers(rendered: &str) -> String {
    let mut lines = Vec::new();
    for line in rendered.split('\n') {
        let mut out = String::with_capacity(line.len() + 8);
        let bytes = line.as_bytes();
        let lead = bytes
            .iter()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        out.push_str(&line[..lead]);
        let rest = &line[lead..];
        let mut start_idx = 0;
        if let Some(first) = rest.as_bytes().first() {
            if matches!(first, b':' | b'(' | b'%') {
                out.push('\\');
                out.push(*first as char);
                start_idx = 1;
            } else if first.is_ascii_digit() {
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                if let Some(&delim @ (b'.' | b')')) = rest.as_bytes().get(digits) {
                    out.push_str(&rest[..digits]);
                    out.push('\\');
                    out.push(delim as char);
                    start_idx = digits + 1;
                }
            }
        }
        let mut escaped = false;
        let mut dot_run = 0u8;
        for ch in rest[start_idx..].chars() {
            if escaped {
                out.push(ch);
                escaped = false;
                dot_run = 0;
                continue;
            }
            if ch == '\\' {
                out.push(ch);
                escaped = true;
                dot_run = 0;
            } else if ch == '@' {
                out.push_str("\\@");
                dot_run = 0;
            } else if ch == '.' {
                if dot_run >= 2 {
                    out.push_str("\\.");
                    dot_run = 0;
                } else {
                    out.push('.');
                    dot_run += 1;
                }
            } else {
                out.push(ch);
                dot_run = 0;
            }
        }
        lines.push(out);
    }
    lines.join("\n")
}

fn render_checked_markdown(intended: &Block, header_prefix: Option<&str>) -> Result<String> {
    for smart in [true, false] {
        let rendered = render_markdown(intended.clone(), WrapOption::WrapNone, smart)?;
        let candidate = if let (Some(prefix), Block::Header(h)) = (header_prefix, intended) {
            let expected_prefix = format!("{} ", "#".repeat(usize::try_from(h.0).unwrap_or(1)));
            let body = rendered.strip_prefix(&expected_prefix).unwrap_or(&rendered);
            format!("{prefix}{body}")
        } else {
            rendered
        };
        if rendered_matches_intended(&candidate, intended)? {
            return Ok(candidate);
        }
        let escaped = if let Some(prefix) = header_prefix {
            let body = candidate.strip_prefix(prefix).unwrap_or(&candidate);
            format!("{prefix}{}", escape_markdown_triggers(body))
        } else {
            escape_markdown_triggers(&candidate)
        };
        if rendered_matches_intended(&escaped, intended)? {
            return Ok(escaped);
        }
    }
    Err(failed(
        "The edited text cannot be represented safely in Markdown.",
    ))
}

fn atx_prefix(raw: &str) -> Option<&str> {
    let hashes = raw.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &raw[hashes..];
    let spaces = rest
        .bytes()
        .take_while(|&b| b == b' ' || b == b'\t')
        .count();
    if spaces == 0 || rest.contains('\n') {
        return None;
    }
    Some(&raw[..hashes + spaces])
}

fn expand_delete_range(bytes: &[u8], range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let after = &bytes[range.end..];
    if after.starts_with(b"\r\n\r\n") {
        return range.start..range.end + 4;
    }
    if after.starts_with(b"\n\n") || after.starts_with(b"\r\r") {
        return range.start..range.end + 2;
    }
    if after == b"\r\n" {
        return range.start..range.end + 2;
    }
    if after == b"\n" || after == b"\r" {
        return range.start..range.end + 1;
    }
    let before = &bytes[..range.start];
    if before.ends_with(b"\r\n\r\n") {
        return range.start - 4..range.end;
    }
    if before.ends_with(b"\n\n") || before.ends_with(b"\r\r") {
        return range.start - 2..range.end;
    }
    range
}

fn unchanged_block_matches(actual: &Block, original: &Block) -> bool {
    if actual == original {
        return true;
    }
    if let (Block::Header(a), Block::Header(o)) = (actual, original) {
        return a.0 == o.0
            && a.1.classes == o.1.classes
            && a.1.attributes == o.1.attributes
            && a.2 == o.2;
    }
    false
}

#[derive(Clone)]
enum ExpectedBlock<'a> {
    Original(&'a Block),
    Edited(Block),
}

fn render_replacement_block(
    ast_block: &Block,
    raw: &str,
    content: &rm::BlockContent,
    source_map: &SourceMap,
) -> Result<(Block, String)> {
    if has_inline_markup(ast_block) {
        return Err(failed(
            "The source has markup that cannot be replaced safely.",
        ));
    }
    let raw_lf = normalize_lf(raw);
    match ast_block {
        Block::Para(_) | Block::Plain(_) => {
            if !matches!(content.kind, BlockKind::Para | BlockKind::Plain) {
                return Err(failed(
                    "The block type changed and cannot be replaced safely.",
                ));
            }
            let intended = Block::Para(text_to_inlines(&content.text));
            let rendered = render_checked_markdown(&intended, None)?;
            Ok((intended, source_map.with_eol(&rendered)))
        }
        Block::Header(h) => {
            if content.kind != BlockKind::Heading {
                return Err(failed(
                    "The block type changed and cannot be replaced safely.",
                ));
            }
            if content.text.contains('\n') || content.text.contains('\r') {
                return Err(failed(
                    "The source has markup that cannot be replaced safely.",
                ));
            }
            let Some(prefix) = atx_prefix(&raw_lf) else {
                return Err(failed(
                    "The source has markup that cannot be replaced safely.",
                ));
            };
            let intended = Block::Header(Box::new((
                h.0,
                Attr::default(),
                text_to_inlines(&content.text),
            )));
            let rendered = render_checked_markdown(&intended, Some(prefix))?;
            Ok((intended, rendered))
        }
        _ => Err(failed(
            "The source has markup that cannot be replaced safely.",
        )),
    }
}

fn verify_spliced_markdown(
    out: &[u8],
    source_name: &str,
    expected_blocks: &[ExpectedBlock<'_>],
) -> Result<()> {
    let reread_map = SourceMap::from_raw(out)?;
    let mut cx = native_context();
    let reread = load_bytes(
        reread_map.normalized.as_bytes(),
        source_name,
        &LoadOptions::default(),
        &mut cx,
    )?
    .doc;
    if reread.blocks.len() != expected_blocks.len()
        || !reread
            .blocks
            .iter()
            .zip(expected_blocks)
            .all(|(actual, expected)| match expected {
                ExpectedBlock::Original(orig) => unchanged_block_matches(actual, orig),
                ExpectedBlock::Edited(block) => block_ast_matches(actual, block),
            })
    {
        return Err(failed(
            "The edited text cannot be represented safely in Markdown.",
        ));
    }
    Ok(())
}

#[inline(never)]
pub(super) fn splice(
    bytes: &[u8],
    source_name: &str,
    source_map: &SourceMap,
    ast_blocks: &[Block],
    ranges: &[Option<std::ops::Range<usize>>],
    outcomes: &[rm::BlockOutcome],
) -> Result<Vec<u8>> {
    let text = std::str::from_utf8(bytes).map_err(failed)?;
    let range_of = |index: usize| -> Result<std::ops::Range<usize>> {
        let range = ranges
            .get(index)
            .and_then(Clone::clone)
            .ok_or_else(|| failed("The source anchor is missing."))?;
        if range.start > range.end || range.end > bytes.len() {
            return Err(failed("The source anchor is missing."));
        }
        Ok(range)
    };
    let mut moved_sources: Vec<(&rm::BlockId, usize, usize)> = Vec::new();
    for outcome in outcomes {
        if let (Some(block_id), Some(returned_index), rm::PullbackOutcome::Unique(edit)) =
            (&outcome.block_id, outcome.returned_index, &outcome.outcome)
            && let rm::EditOp::DeleteBlock { target } = &edit.op
        {
            moved_sources.push((block_id, returned_index, target.index));
        }
    }
    let mut replacements = Vec::with_capacity(outcomes.len());
    let mut slot_state: Vec<Option<ExpectedBlock<'_>>> = ast_blocks
        .iter()
        .map(|block| Some(ExpectedBlock::Original(block)))
        .collect();
    let mut inserts: Vec<(usize, usize, ExpectedBlock<'_>)> = Vec::new();
    for outcome in outcomes {
        let rm::PullbackOutcome::Unique(edit) = &outcome.outcome else {
            continue;
        };
        match &edit.op {
            rm::EditOp::ReplaceBlock { target, content } => {
                let range = range_of(target.index)?;
                let ast_block = ast_blocks
                    .get(target.index)
                    .ok_or_else(|| failed("The source anchor is missing."))?;
                let (intended, value) =
                    render_replacement_block(ast_block, &text[range.clone()], content, source_map)?;
                if let Some(slot) = slot_state.get_mut(target.index) {
                    *slot = Some(ExpectedBlock::Edited(intended));
                }
                replacements.push((range, 0, value));
            }
            rm::EditOp::DeleteBlock { target } => {
                let range = range_of(target.index)?;
                if let Some(slot) = slot_state.get_mut(target.index) {
                    *slot = None;
                }
                replacements.push((expand_delete_range(bytes, range), 0, String::new()));
            }
            rm::EditOp::InsertBlock { position, content } => {
                let moved_source = outcome
                    .block_id
                    .as_ref()
                    .zip(outcome.returned_index)
                    .and_then(|(id, ret)| {
                        moved_sources
                            .iter()
                            .find(|(mid, mret, _)| *mid == id && *mret == ret)
                            .map(|(_, _, src_idx)| *src_idx)
                    });
                let (rendered, expected) = if let Some(src_idx) = moved_source
                    && edit.base_digest.is_some()
                    && edit.base_digest == edit.returned_digest
                {
                    let src_range = range_of(src_idx)?;
                    let src_block = ast_blocks
                        .get(src_idx)
                        .ok_or_else(|| failed("The source anchor is missing."))?;
                    let raw = text[src_range].trim_end_matches(['\r', '\n']);
                    (raw.to_owned(), ExpectedBlock::Original(src_block))
                } else {
                    if let Some(src_idx) = moved_source
                        && ast_blocks.get(src_idx).is_some_and(has_inline_markup)
                    {
                        return Err(failed(
                            "The source has markup that cannot be replaced safely.",
                        ));
                    }
                    if content.kind != BlockKind::Para {
                        return Err(failed(
                            "The inserted block type cannot be represented safely in Markdown.",
                        ));
                    }
                    let intended = Block::Para(text_to_inlines(&content.text));
                    let rendered = source_map.with_eol(&render_checked_markdown(&intended, None)?);
                    (rendered, ExpectedBlock::Edited(intended))
                };
                let sep = format!("{}{}", source_map.eol, source_map.eol);
                let (slot_pos, at, added) = match &position.after {
                    Some(b) => (
                        b.index + 1,
                        range_of(b.index)?.end,
                        format!("{sep}{rendered}"),
                    ),
                    None => {
                        let start = ranges
                            .first()
                            .and_then(Option::as_ref)
                            .map_or(0, |r| r.start);
                        (0, start, format!("{rendered}{sep}"))
                    }
                };
                inserts.push((slot_pos, position.sequence, expected));
                replacements.push((at..at, position.sequence, added));
            }
        }
    }
    weavon::ast::SortCold::sort_cold_by_key(replacements.as_mut_slice(), |(r, seq, _)| {
        (r.start, r.end, *seq)
    });
    let mut out = Vec::with_capacity(bytes.len());
    let mut start = 0;
    for (range, _, value) in replacements {
        let range_start = if value.is_empty() && range.start < start {
            start
        } else {
            range.start
        };
        if range_start < start {
            return Err(failed("Two changes overlap."));
        }
        out.extend_from_slice(&bytes[start..range_start]);
        out.extend_from_slice(value.as_bytes());
        start = range.end.max(start);
    }
    out.extend_from_slice(&bytes[start..]);

    weavon::ast::SortCold::sort_cold_by_key(inserts.as_mut_slice(), |(pos, seq, _)| (*pos, *seq));
    let mut expected_blocks: Vec<ExpectedBlock<'_>> =
        Vec::with_capacity(slot_state.len() + inserts.len());
    let mut insert_idx = 0;
    for (slot_idx, slot) in slot_state.into_iter().enumerate() {
        while insert_idx < inserts.len() && inserts[insert_idx].0 == slot_idx {
            expected_blocks.push(inserts[insert_idx].2.clone());
            insert_idx += 1;
        }
        if let Some(entry) = slot {
            expected_blocks.push(entry);
        }
    }
    while insert_idx < inserts.len() {
        expected_blocks.push(inserts[insert_idx].2.clone());
        insert_idx += 1;
    }

    verify_spliced_markdown(&out, source_name, &expected_blocks)?;
    Ok(out)
}
