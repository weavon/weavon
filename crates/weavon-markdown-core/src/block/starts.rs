use super::*;

impl Parser {
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn block_at(
        &mut self,
        lines: &[Ln],
        i: usize,
        prev_blank: bool,
        fences: &mut FenceMemo,
        out: &mut Vec<Block>,
    ) -> Result<usize> {
        let armed = std::mem::replace(&mut self.rest, RestHandoff::Off) == RestHandoff::Armed;
        let rest = lines.get(i..).unwrap_or(&[]);
        let Some(line) = rest.first() else {
            return Ok(1);
        };
        if line.n != 0 {
            self.source_line = line.n;
        }
        let s = line.t();
        let ind = line.indent();
        let first_byte = s.as_bytes().get(ind).copied().unwrap_or(0);
        let b1 = rest
            .get(1)
            .and_then(|l| l.t().as_bytes().get(l.indent()).copied())
            .unwrap_or(0);
        if self.no_final_newline && i + 1 == lines.len() && self.needs_line_end(s) {
            return self.paragraph(lines, i, fences, out);
        }
        if first_byte.is_ascii_alphabetic()
            && ind < 4
            && !armed
            && !self.ext(Extension::LiterateHaskell)
            && !matches!(b1, b'=' | b'-' | b'|' | b':' | b'+' | b'~')
            && !(b1 == 0
                && self.ext(Extension::DefinitionLists)
                && rest.get(1).is_some_and(Ln::is_blank)
                && rest
                    .get(2)
                    .is_some_and(|l| matches!(l.t().as_bytes().get(l.indent()), Some(b':' | b'~'))))
            && !may_start_ordered_list(s.as_bytes(), ind, first_byte)
            && !(matches!(first_byte, b'T' | b't') && s.as_bytes().get(ind + 5) == Some(&b':'))
        {
            return self.paragraph(lines, i, fences, out);
        }
        if matches!(first_byte, b'`' | b'~')
            && let Some(n) = self.fenced_code(rest, i, fences, out)
        {
            return Ok(n);
        }
        if prev_blank
            && first_byte == b'-'
            && self.ext(Extension::YamlMetadataBlock)
            && let Some(n) = (self.cold.yaml_block)(self, rest)?
        {
            return Ok(n);
        }
        if self.ext(Extension::LiterateHaskell)
            && let Some(n) = (self.cold.literate_code)(self, rest, out)
        {
            return Ok(n);
        }
        if matches!(first_byte, b'*' | b'+' | b'-')
            && let Some(n) = self.list(rest, true, out)?
        {
            return Ok(n);
        }
        if armed {
            self.rest = RestHandoff::Html;
        }
        if first_byte == b'<' || armed {
            let html = (self.cold.html_block)(self, rest, out);
            if self.rest == RestHandoff::Html {
                self.rest = RestHandoff::Off;
            }
            if let Some(n) = html? {
                return Ok(n);
            }
        }
        if first_byte == b':'
            && let Some(n) = (self.cold.fenced_div)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'#'
            && line.has_lt()
            && let Some((_, content)) = self.atx(s)
            && self.ext(Extension::RawHtml)
            && self.ext(Extension::MarkdownInHtmlBlocks)
            && (self.cold.is_block_tag)(content)
            && let Some(offset) = s.find('<')
            && let Some(n) = (self.cold.paragraph_before_tag)(self, rest, s, offset, out)?
        {
            return Ok(n);
        }
        if (first_byte == b'#' || matches!(b1, b'=' | b'-'))
            && let Some(n) = self.header(lines, i, fences, out)
        {
            return Ok(n);
        }
        if (matches!(first_byte, b'+' | b'-' | b':')
            || (matches!(first_byte, b'T' | b't') && s.as_bytes().get(ind + 5) == Some(&b':'))
            || matches!(b1, b'-' | b'|' | b':' | b'+'))
            && let Some(n) = self.table(rest, out)
        {
            return Ok(n);
        }
        if first_byte == b'|'
            && let Some(n) = (self.cold.line_block)(self, rest, out)
        {
            return Ok(n);
        }
        if ind >= 4 {
            return Ok(self.indented_code(rest, out));
        }
        if first_byte == b'\\'
            && let Some(n) = (self.cold.raw_tex_block)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'>'
            && let Some(n) = self.block_quote(rest, out)?
        {
            return Ok(n);
        }
        if matches!(first_byte, b'*' | b'-' | b'_') && is_hrule(s) {
            out.push(Block::HorizontalRule);
            return Ok(1);
        }
        if may_start_ordered_list(s.as_bytes(), ind, first_byte)
            && let Some(n) = self.list(rest, false, out)?
        {
            return Ok(n);
        }
        if self.ext(Extension::DefinitionLists)
            && (matches!(b1, b':' | b'~')
                || (b1 == 0
                    && rest.get(1).is_some_and(Ln::is_blank)
                    && rest.get(2).is_some_and(|l| {
                        matches!(l.t().as_bytes().get(l.indent()), Some(b':' | b'~'))
                    })))
            && let Some(n) = (self.cold.definition_list)(self, rest, out)?
        {
            return Ok(n);
        }
        if first_byte == b'[' {
            if let Some(n) = (self.cold.note_definition)(self, rest)? {
                return Ok(n);
            }
            if let Some(n) = (self.cold.reference)(self, rest) {
                return Ok(n);
            }
        }
        if first_byte == b'*'
            && let Some(n) = (self.cold.abbreviation)(self, rest)
        {
            return Ok(n);
        }
        self.paragraph(lines, i, fences, out)
    }

    pub fn interrupts(&self, s: &str) -> ParagraphBoundary {
        let bytes = s.as_bytes();
        let mut idx = 0;
        while idx < bytes.len() && matches!(bytes[idx], b' ' | b'\t' | b'\n' | b'\r') {
            idx += 1;
        }
        let first = bytes.get(idx).copied().unwrap_or(0);
        if !self.in_list
            && !self.ext(Extension::ListsWithoutPrecedingBlankline)
            && !matches!(first, b'>' | b':' | b'#' | b'<')
        {
            return ParagraphBoundary::Continue;
        }
        if first == b'>' && !self.ext(Extension::BlankBeforeBlockquote) {
            return ParagraphBoundary::Paragraph;
        }
        if first == b':'
            && self.in_fenced_div
            && div_fence(s)
                .is_some_and(|(_, rest)| rest.trim_end_matches(':').trim_matches(SPACE).is_empty())
        {
            return ParagraphBoundary::Paragraph;
        }
        if first == b'#' {
            if !self.in_list
                && !self.ext(Extension::BlankBeforeHeader)
                && s.starts_with("#.")
                && self.marker(s, None).is_some()
            {
                return ParagraphBoundary::Plain;
            }
            if !self.ext(Extension::BlankBeforeHeader) && self.atx(s).is_some() {
                return ParagraphBoundary::Paragraph;
            }
        }
        if first == b'<' && self.html_interrupts(s) {
            return ParagraphBoundary::Plain;
        }
        // A list marker ends a paragraph of an item. The list makes it a
        // `Para` when the list is loose.
        if self.in_list && self.list_marker_line(s, false) {
            return ParagraphBoundary::Plain;
        }
        // In a list item, a definition marker ends the paragraph, also with
        // `definition_lists` off. With no term before it, the marker line is
        // then a paragraph of its own.
        if self.in_list && matches!(first, b':' | b'~') && self.def_marker(s).is_some() {
            return ParagraphBoundary::Plain;
        }
        // The marker forms of `fancy_lists` end the paragraph also when
        // that extension is off.
        if self.ext(Extension::ListsWithoutPrecedingBlankline) && self.list_marker_line(s, true) {
            return ParagraphBoundary::Paragraph;
        }
        ParagraphBoundary::Continue
    }

    /// Tells whether the line `s` starts a block that needs a line break at
    /// the end of the line: a list item, an ATX heading, a line block or a
    /// horizontal rule.
    pub fn needs_line_end(&self, s: &str) -> bool {
        let item = self.list_marker_line(s, false);
        let line_block = self.ext(Extension::LineBlocks) && (s == "|" || s.starts_with("| "));
        item || self.atx(s).is_some() || line_block || is_hrule(s)
    }

    /// Tells whether a line without a quote marker ends a block quote. A
    /// heading, a list marker or a definition marker that can end a
    /// paragraph does; a block tag does not.
    pub(super) fn ends_lazy_quote(&self, s: &str) -> bool {
        (!self.ext(Extension::BlankBeforeHeader) && self.atx(s).is_some())
            || (self.ext(Extension::ListsWithoutPrecedingBlankline)
                && self.list_marker_line(s, true))
    }

    pub(super) fn list_marker_line(&self, s: &str, definitions: bool) -> bool {
        indent(s) <= 3
            && !is_hrule(s)
            && (self.marker(s, None).is_some()
                || self.foreign_marker(s)
                || (definitions && self.def_marker(s).is_some()))
    }

    /// Tells whether a block tag ends a paragraph. Its indentation does not
    /// matter. With neither `markdown_in_html_blocks` nor
    /// `markdown_attribute`, a tag is text of the paragraph.
    pub(super) fn html_interrupts(&self, s: &str) -> bool {
        self.ext(Extension::RawHtml)
            && (self.ext(Extension::MarkdownInHtmlBlocks) || self.ext(Extension::MarkdownAttribute))
            && (self.cold.is_mid_line_block_tag)(Self::trim_start_space(s))
    }
}
