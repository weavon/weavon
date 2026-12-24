use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use weavon_ast::slicing::SliceExt as _;

use super::SourceMapEntry;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mark {
    pub at: usize,
    pub lines: (u32, u32),
    pub is_heading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Entry {
    pub id: String,
    pub kind: &'static str,
    pub tag: &'static str,
    pub lines: (u32, u32),
}

#[derive(Debug, Clone)]
pub(super) struct Top {
    pub source: usize,
    pub entry: usize,
    pub tag: Option<usize>,
}

#[derive(Debug, Default)]
pub(super) struct Annotated {
    pub marks: Vec<Mark>,
    pub entries: Vec<Entry>,
    pub tops: Vec<Top>,
    pub footnotes: Option<usize>,
    pub all_matched: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Effect {
    None,
    /// The part can change the meaning of later text.
    Definition,
    /// The part has no definition, but a definition in a later part can be in a
    /// group of this part.
    OpenGroup,
    /// The part shows the start of a tag or a comment that later text can end.
    OpenTag,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Part {
    pub bytes: usize,
    pub lines: u32,
    pub html: String,
    marks: Vec<Mark>,
    entries: Vec<Entry>,
    pub is_section: bool,
    pub effect: Effect,
}

pub(super) struct Rendered {
    pub html: String,
    pub found: Annotated,
}

#[derive(Clone, Default)]
pub(super) struct Page {
    pub parts: Vec<Arc<Part>>,
    pub source: Option<super::incremental::Source>,
    pub pdf: Vec<u8>,
    pub known_deps: Option<Vec<PathBuf>>,
    pub source_name: String,
}

impl Page {
    pub(super) fn body(&self) -> String {
        self.html(0..self.parts.len())
    }

    pub(super) fn lines_before(&self, part: usize) -> u32 {
        self.parts.iter().take(part).map(|part| part.lines).sum()
    }

    pub(super) fn html(&self, parts: Range<usize>) -> String {
        let mut line = self.lines_before(parts.start);
        let parts = self.parts.get(parts).unwrap_or_default();
        let size = |part: &Arc<Part>| part.html.len() + 64 * part.marks.len();
        let mut out = String::with_capacity(parts.iter().map(size).sum());
        for part in parts {
            part.write(line, &mut out);
            line += part.lines;
        }
        out
    }

    pub(super) fn source_map(&self) -> Vec<SourceMapEntry> {
        let mut line = 0;
        let mut map = Vec::new();
        for part in &self.parts {
            for entry in &part.entries {
                map.push(SourceMapEntry {
                    id: if entry.id.is_empty() {
                        weavon_ast::join_text!("wv-block-", map.len())
                    } else {
                        entry.id.clone()
                    },
                    kind: entry.kind,
                    tag: entry.tag,
                    start_line: line + entry.lines.0,
                    end_line: line + entry.lines.1,
                });
            }
            line += part.lines;
        }
        map
    }
}

impl Part {
    pub(super) fn whole(rendered: Rendered) -> Arc<Self> {
        Arc::new(Part {
            bytes: 0,
            lines: 0,
            html: rendered.html,
            marks: rendered.found.marks,
            entries: rendered.found.entries,
            is_section: false,
            effect: Effect::None,
        })
    }

    fn write(&self, line: u32, out: &mut String) {
        let mut from = 0;
        for mark in &self.marks {
            out.push_str(self.html.at(from..mark.at));
            from = mark.at;
            let (start, end) = (line + mark.lines.0, line + mark.lines.1);
            out.push_str(&weavon_ast::join_text!(
                " data-source-line=\"",
                start,
                "\" data-source-line-end=\"",
                end,
                "\""
            ));
            if mark.is_heading {
                out.push_str(&weavon_ast::join_text!(" data-wv-line=\"", start, "\""));
            }
        }
        out.push_str(self.html.at(from..));
    }
}

#[derive(Clone, Copy, Default)]
struct Cut {
    source: usize,
    html: usize,
    entry: usize,
}

pub(super) fn split(
    Rendered { html, found }: &Rendered,
    text: &str,
    can_start: impl Fn(&str, &'static str) -> bool,
    effect: impl Fn(&str, &str) -> Effect,
) -> Option<Vec<Arc<Part>>> {
    let end = Cut {
        source: text.len(),
        html: found.footnotes.unwrap_or(html.len()),
        entry: found.entries.len(),
    };
    let mut cuts = vec![Cut::default()];
    cuts.extend(found.tops.iter().filter_map(|top| {
        let kind = found.entries.get(top.entry)?.kind;
        let is_start = (top.source == 0 || text.get(..top.source)?.ends_with("\n\n"))
            && can_start(text.get(top.source..)?, kind);
        is_start.then_some(Cut {
            source: top.source,
            html: top.tag?,
            entry: top.entry,
        })
    }));
    cuts.push(end);
    let mut parts = Vec::with_capacity(cuts.len());
    let mut line = 0;
    for (index, pair) in cuts.windows(2).enumerate() {
        let &[from, to] = pair else { return None };
        let is_section = index > 0;
        if !is_section && cuts.len() > 2 && to.source == 0 && to.html == 0 {
            continue;
        }
        let source = text.get(from.source..to.source)?;
        let html = html.get(from.html..to.html)?;
        let lines = u32::try_from(source.matches('\n').count()).ok()?;
        let last = lines + u32::from(!source.ends_with('\n'));
        let local = |(start, end): (u32, u32)| {
            let (start, end) = (start.checked_sub(line)?, end.checked_sub(line)?);
            (start >= 1 && end <= last).then_some((start, end))
        };
        let mark_at = |at: usize| found.marks.partition_point(|mark| mark.at < at);
        let marks = found
            .marks
            .get(mark_at(from.html)..mark_at(to.html))?
            .iter()
            .map(|mark| {
                Some(Mark {
                    at: mark.at - from.html,
                    lines: local(mark.lines)?,
                    is_heading: mark.is_heading,
                })
            })
            .collect::<Option<_>>()?;
        let entries = found
            .entries
            .get(from.entry..to.entry)?
            .iter()
            .map(|entry| {
                Some(Entry {
                    lines: local(entry.lines)?,
                    ..entry.clone()
                })
            })
            .collect::<Option<_>>()?;
        parts.push(Arc::new(Part {
            bytes: source.len(),
            lines,
            html: html.to_owned(),
            marks,
            entries,
            is_section,
            effect: effect(source, html),
        }));
        line += lines;
    }
    if end.html < html.len() {
        parts.push(Arc::new(Part {
            bytes: 0,
            lines: 0,
            html: html.at(end.html..).to_owned(),
            marks: Vec::new(),
            entries: Vec::new(),
            is_section: false,
            effect: Effect::None,
        }));
    }
    Some(parts)
}
