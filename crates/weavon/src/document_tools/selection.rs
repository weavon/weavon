use super::*;
use weavon_core::locator::{CellRange, PageNo};

/// The editable extent of one source block or native paragraph.
#[derive(Debug)]
pub struct TextSpan {
    /// Zero based block index.
    pub block: usize,
    /// UTF-8 range in the source or native paragraph.
    pub bytes: Range<usize>,
    /// Exact selected text.
    pub text: String,
    /// Word paragraph ID when present.
    pub paragraph_id: Option<u32>,
    /// Digest of the original native text.
    pub text_sha256: Sha256Digest,
}

/// A resolved selection in one revision. Block indices start at zero.
#[derive(Debug)]
pub enum Selected {
    /// Contiguous whole blocks.
    Blocks(Range<usize>),
    /// Bounded text in reading order.
    Spans(Vec<TextSpan>),
    /// Spreadsheet address and cell text.
    Cells(CellRange, String),
    /// PDF page and its block range.
    Page(PageNo, Range<usize>),
    /// Presentation slide and its block range.
    Slide(PageNo, Range<usize>),
}

/// Effective inputs that change layout or recognition.
#[derive(Clone, Debug, Default)]
pub struct AnalysisInputs {
    /// Font digests in fallback order.
    pub fonts: Vec<String>,
    /// Installed pack generations.
    pub packs: Vec<String>,
    /// Companion names and versions.
    pub companions: Vec<String>,
    /// Conversion profile.
    pub profile: String,
    /// Output identity.
    pub destination: String,
    /// Effective layout policy.
    pub layout: String,
}

impl AnalysisInputs {
    /// Binds a revision to the ordered fonts and the installed pack and companion versions.
    pub fn bind(&self, mut revision: Revision) -> Revision {
        let mut w = JsonWriter::new();
        w.array(|w| {
            for (index, list) in [&self.fonts, &self.packs, &self.companions]
                .into_iter()
                .enumerate()
            {
                let mut values: Vec<_> = list.iter().collect();
                if index != 0 {
                    values.sort_cold();
                }
                w.item(|w| {
                    w.array(|w| {
                        for value in values {
                            w.item_str(value);
                        }
                    });
                });
            }
            for value in [&self.profile, &self.destination, &self.layout] {
                w.item_str(value);
            }
        });
        revision.analysis = revision
            .analysis
            .with_fingerprint(Sha256Digest::of(w.into_string().as_bytes()));
        revision
    }
}

fn span_text(spans: &[TextSpan], separator: &str) -> String {
    let mut text = String::new();
    for (i, span) in spans.iter().enumerate() {
        if i != 0 {
            text.push_str(separator);
        }
        text.push_str(&span.text);
    }
    text
}

fn block_text(blocks: &[Block]) -> String {
    let mut text = String::new();
    for (i, block) in blocks.iter().enumerate() {
        if i != 0 {
            text.push_str("\n\n");
        }
        text.push_str(&parts::block_text(block));
    }
    text
}

impl AddressedDocument {
    /// Resolves a normalized selector without expanding a partial block.
    #[inline(never)]
    pub fn selection(&self, part: &Part, cx: &Context) -> Result<Selected, ExtractError> {
        self.selection_checked(part, cx).map_err(Into::into)
    }

    /// Resolves a normalized selector while keeping missing and ambiguous errors distinct.
    #[inline(never)]
    pub fn selection_checked(&self, part: &Part, cx: &Context) -> Result<Selected, SelectionError> {
        #[cfg(feature = "format-office")]
        if self.family == FormatId::Docx.as_str() {
            return self.word_spans(Some(part), cx).map(Selected::Spans);
        }
        Ok(match self.find_checked(part, cx)? {
            Found::Cells(text) => {
                let Part::Range { range } = part else {
                    return Err(parts::no_part("", part, None).into());
                };
                Selected::Cells(range.clone(), text)
            }
            Found::Blocks(blocks) => match part {
                Part::Page { page } | Part::Block { page, .. }
                    if self.family == FormatId::Pptx.as_str() =>
                {
                    Selected::Slide(*page, blocks)
                }
                Part::Page { page } | Part::Block { page, .. } => Selected::Page(*page, blocks),
                _ => Selected::Blocks(blocks),
            },
            Found::Clauses(blocks, text) => {
                let missing = || parts::no_part(&self.revision.source_id, part, None);
                let start = self.block_range(blocks.start).ok_or_else(missing)?.start;
                let end = self.block_range(blocks.end - 1).ok_or_else(missing)?.end;
                let source = self
                    .text()
                    .and_then(|s| s.get(start..end))
                    .ok_or_else(missing)?;
                let mut spans = Vec::new();
                let mut offset = 0;
                for line in text.lines().filter(|s| !s.is_empty()) {
                    let at = offset + source[offset..].find(line).ok_or_else(missing)?;
                    offset = at + line.len();
                    spans.push(TextSpan {
                        block: self.block_at(start + at).ok_or_else(missing)?,
                        bytes: start + at..start + offset,
                        text: line.to_owned(),
                        paragraph_id: None,
                        text_sha256: Sha256Digest::of(line.as_bytes()),
                    });
                }
                Selected::Spans(spans)
            }
        })
    }

    #[cfg(feature = "format-office")]
    #[inline(never)]
    pub(crate) fn word_spans(
        &self,
        part: Option<&Part>,
        cx: &Context,
    ) -> Result<Vec<TextSpan>, SelectionError> {
        let path = &self.revision.source_id;
        let index = weavon_docx::edit::index_docx(
            &self.again.bytes,
            path,
            weavon_archive::zip::ArchiveLimits::default(),
        )
        .map_err(|e| SelectionError::Address(e.to_string()))?;
        let count = index
            .paragraphs
            .iter()
            .take_while(|p| p.locator.path() == path)
            .count();
        let body = &index.paragraphs[..count];
        let range = match part {
            None => 0..count,
            Some(Part::DocBlock { block }) if block.get() as usize <= count => {
                block.get() as usize - 1..block.get() as usize
            }
            Some(Part::Heading { clause }) => self.pieces(cx)?.word_section(path, clause, body)?,
            Some(other) => return Err(parts::no_part(path, other, None).into()),
        };
        Ok(body[range]
            .iter()
            .map(|p| TextSpan {
                block: p.block_number.get() as usize - 1,
                bytes: 0..p.text.len(),
                text: p.text.clone(),
                paragraph_id: p.para_id,
                text_sha256: p.text_sha256,
            })
            .collect())
    }

    /// Returns source text or native runs, without Markdown escaping.
    #[inline(never)]
    pub fn editable_text(&self, part: Option<&Part>, cx: &Context) -> Result<String, ExtractError> {
        self.editable_text_checked(part, cx).map_err(Into::into)
    }

    /// Returns source text or native runs while keeping missing and ambiguous errors distinct.
    #[inline(never)]
    pub fn editable_text_checked(
        &self,
        part: Option<&Part>,
        cx: &Context,
    ) -> Result<String, SelectionError> {
        #[cfg(feature = "format-office")]
        if self.family == FormatId::Docx.as_str() {
            return Ok(span_text(&self.word_spans(part, cx)?, "\n\n"));
        }
        let blocks = match part {
            None => {
                if let Some(text) = self.text() {
                    return Ok(text.to_owned());
                }
                0..self.doc.blocks.len()
            }
            Some(part) => match self.selection_checked(part, cx)? {
                Selected::Cells(_, text) => return Ok(text),
                Selected::Spans(spans) => return Ok(span_text(&spans, "\n")),
                Selected::Page(_, blocks) => {
                    if let Layout::Pages(pages) = self.layout(cx)? {
                        return Ok(block_text(&pages.blocks[blocks]));
                    }
                    blocks
                }
                Selected::Slide(_, blocks) | Selected::Blocks(blocks) => blocks,
            },
        };
        if !blocks.is_empty()
            && let Some(text) = self.text()
            && let Some(first) = self.block_range(blocks.start)
            && let Some(last) = self.block_range(blocks.end - 1)
            && let Some(selected) = text.get(first.start..last.end)
        {
            return Ok(selected.to_owned());
        }
        Ok(block_text(&self.doc.blocks[blocks]))
    }
}

#[test]
fn every_effective_layout_input_changes_the_analysis() {
    let base = AnalysisInputs {
        fonts: vec!["a".into(), "b".into()],
        packs: vec!["x".into(), "y".into()],
        ..Default::default()
    };
    let id = |inputs: &AnalysisInputs| analysis_id(&inputs.bind(revision("a", b"source")));
    let mut ordered = base.clone();
    ordered.packs.reverse();
    assert_eq!(id(&ordered), id(&base));
    for change in 0..6 {
        let mut changed = base.clone();
        match change {
            0 => changed.fonts.reverse(),
            1 => changed.packs.push("v2".into()),
            2 => changed.companions.push("reader=2".into()),
            3 => changed.profile.push('x'),
            4 => changed.destination.push('x'),
            _ => changed.layout.push('x'),
        }
        assert_ne!(id(&changed), id(&base));
    }
}
