//! Paragraphs of prose.
//!
//! The lines of such a paragraph depend only on its text, its style and its
//! box. So workers can break it before the layout reaches it, and the second
//! pass of a layout can use the lines of the first pass.

use std::mem;
use std::sync::Arc;
use std::time::Instant;

use super::*;
use crate::display::{Drawn, TextRun};
use crate::workers::{Queue, Taken};
use weavon_core::CancelToken;

const MAX_PROSE_DEPTH: usize = 8;
const MIN_AHEAD_INLINES: usize = 8 << 10;
const MAX_AHEAD_INLINES: usize = 64 << 10;
const JOB_INLINES: usize = 1 << 10;
const MAX_SEARCHED_BLOCKS: usize = 4 << 10;
const MAX_BOXES: usize = 64;
const PAUSED_PARAGRAPHS: usize = 256;

#[derive(Clone, PartialEq)]
struct ProseBox {
    style: RunStyle,
    config: BreakConfig,
    dir: Option<Direction>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Place {
    address: usize,
    len: usize,
}

impl Place {
    fn of(inlines: &[Inline]) -> Self {
        Self {
            address: inlines.as_ptr() as usize,
            len: inlines.len(),
        }
    }
}

/// Inlines with only text and style changes.
#[derive(Clone, Copy)]
pub(super) struct Prose<'d>(&'d [Inline]);

impl<'d> Prose<'d> {
    fn new(inlines: &'d [Inline], allow_cjk: bool) -> Option<Self> {
        is_prose(inlines, allow_cjk, 0).then_some(Self(inlines))
    }
}

enum Known {
    Pending,
    NotProse,
    Lines {
        prose_box: usize,
        lines: Vec<Line>,
        from_job: bool,
    },
}

#[derive(Default)]
pub(super) struct KnownProse {
    boxes: Vec<ProseBox>,
    first_box: usize,
    paragraphs: HashMap<Place, Known>,
    base: Option<Arc<Typeset>>,
    waiting_inlines: usize,
    unread_by_end: HashMap<usize, usize>,
    right_box: usize,
    wrong_box: usize,
    paused_paragraphs: usize,
}

impl KnownProse {
    fn box_number(&mut self, prose_box: &ProseBox) -> usize {
        if let Some(index) = self.boxes.iter().rposition(|known| known == prose_box) {
            return self.first_box + index;
        }
        if self.boxes.len() >= MAX_BOXES {
            self.first_box += self.boxes.len();
            self.boxes.clear();
        }
        self.boxes.push(prose_box.clone());
        self.first_box + self.boxes.len() - 1
    }

    fn take(&mut self, prose: Prose<'_>, number: usize) -> Option<Vec<Line>> {
        let known = self.paragraphs.remove(&Place::of(prose.0))?;
        let Known::Lines {
            prose_box,
            lines,
            from_job,
        } = known
        else {
            return None;
        };
        if from_job {
            self.waiting_inlines = self.waiting_inlines.saturating_sub(prose.0.len());
            *(if prose_box == number {
                &mut self.right_box
            } else {
                &mut self.wrong_box
            }) += 1;
        }
        (prose_box == number).then_some(lines)
    }
}

pub(super) struct ProseJob<'d> {
    base: Arc<Typeset>,
    prose_box: Arc<ProseBox>,
    number: usize,
    paragraphs: Vec<&'d [Inline]>,
    write_glyphs: fn(&mut Drawn, &TextRun),
    cancel: Option<CancelToken>,
    deadline: Option<Instant>,
}

pub(super) struct BrokenProse {
    styles: Vec<RunStyle>,
    /// `None` marks a paragraph after the stop of the layout.
    paragraphs: Vec<(Place, Option<Known>)>,
}

pub(super) type ProseQueue<'q, 'd> = Queue<'q, ProseJob<'d>, BrokenProse>;

impl ProseJob<'_> {
    pub(super) fn run(self, ts: &mut Option<Typeset>) -> BrokenProse {
        let ts = ts.get_or_insert_with(|| self.base.fork_for_measuring());
        let known = self.base.styles.len();
        let mut paragraphs = self.break_all(ts);
        for (_, known) in &mut paragraphs {
            if let Some(Known::Lines { lines, .. }) = known {
                for line in lines {
                    line.write_runs(ts, self.write_glyphs);
                }
            }
        }
        BrokenProse {
            styles: ts.forget_styles(known),
            paragraphs,
        }
    }

    fn break_all(&self, ts: &mut Typeset) -> Vec<(Place, Option<Known>)> {
        let allow_cjk = !ts.fonts.cjk_runs();
        let mut stopped = false;
        let broken = |inlines: &&[Inline]| {
            stopped = stopped
                || (self.cancel.as_ref()).is_some_and(CancelToken::is_cancelled)
                || Context::check_deadline_at(self.deadline).is_err();
            let known = if stopped {
                None
            } else if let Some(prose) = Prose::new(inlines, allow_cjk) {
                (break_prose(ts, prose, &self.prose_box).ok()).map(|lines| Known::Lines {
                    prose_box: self.number,
                    lines,
                    from_job: true,
                })
            } else {
                Some(Known::NotProse)
            };
            (Place::of(inlines), known)
        };
        self.paragraphs.iter().map(broken).collect()
    }
}

fn is_prose(inlines: &[Inline], allow_cjk: bool, depth: usize) -> bool {
    depth <= MAX_PROSE_DEPTH
        && inlines.iter().all(|inline| match inline {
            Inline::Str(text) => allow_cjk || !cjk::has_cjk(text),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => true,
            Inline::Quoted(_, children) => is_prose(children, allow_cjk, depth + 1),
            _ => restyled(inline)
                .is_some_and(|(_, children)| is_prose(children, allow_cjk, depth + 1)),
        })
}

type StyleChange = fn(&mut RunStyle);

pub(super) fn restyled(inline: &Inline) -> Option<(StyleChange, &[Inline])> {
    Some(match inline {
        Inline::Emph(children) => (|style| style.italic = !style.italic, children),
        Inline::Strong(children) => (|style| style.bold = true, children),
        Inline::Underline(children) => (|style| style.underline = true, children),
        Inline::Strikeout(children) => (|style| style.strike = true, children),
        Inline::Superscript(children) => (
            |style| {
                style.rise += 0.33 * style.scale;
                style.scale *= 0.7;
            },
            children,
        ),
        Inline::Subscript(children) => (
            |style| {
                style.rise -= 0.15 * style.scale;
                style.scale *= 0.7;
            },
            children,
        ),
        Inline::SmallCaps(children) => (|style| style.caps = true, children),
        Inline::Cite(b) => (|_| {}, &b.1),
        _ => return None,
    })
}

pub(super) fn quote_marks(kind: &QuoteType) -> (&'static str, &'static str) {
    match kind {
        QuoteType::SingleQuote => ("\u{2018}", "\u{2019}"),
        QuoteType::DoubleQuote => ("\u{201C}", "\u{201D}"),
    }
}

fn push_prose(
    ts: &mut Typeset,
    config: &BreakConfig,
    inlines: &[Inline],
    style: &RunStyle,
    out: &mut Vec<Piece>,
) -> Result<()> {
    let id = ts.intern(style)?;
    let words = |out: &mut Vec<Piece>, text: &str| {
        let (strictness, word_break) = (config.line_break, config.word_break);
        push_words_with(out, text, id, style.caps, strictness, word_break);
    };
    for inline in inlines {
        match inline {
            Inline::Str(text) => words(out, &normalize_nfc(text)),
            Inline::Space | Inline::SoftBreak => out.push(Piece::Space(id)),
            Inline::LineBreak => out.push(Piece::Break),
            Inline::Quoted(kind, children) => {
                let (open, close) = quote_marks(kind);
                words(out, open);
                push_prose(ts, config, children, style, out)?;
                words(out, close);
            }
            _ => {
                if let Some((change, children)) = restyled(inline) {
                    let mut inner = style.clone();
                    change(&mut inner);
                    push_prose(ts, config, children, &inner, out)?;
                }
            }
        }
    }
    Ok(())
}

fn break_prose(ts: &mut Typeset, prose: Prose<'_>, prose_box: &ProseBox) -> Result<Vec<Line>> {
    let mut pieces = std::mem::take(&mut ts.scratch.pieces);
    let ProseBox { style, config, dir } = prose_box;
    push_prose(ts, config, prose.0, style, &mut pieces)?;
    let is_ltr = !pieces_have_rtl(&pieces);
    let base_dir = match dir {
        None if is_ltr => Direction::Ltr,
        dir => paragraph_base_direction(&pieces, *dir),
    };
    let mut lines = ts.wrap(&pieces, *config, base_dir);
    for line in &mut lines {
        line.known_ltr = is_ltr;
    }
    pieces.clear();
    ts.scratch.pieces = pieces;
    Ok(lines)
}

impl<'d> Layout<'d, '_> {
    pub(super) fn as_prose(&mut self, inlines: &'d [Inline]) -> Result<Option<Prose<'d>>> {
        if self.s.vertical || inlines.is_empty() {
            return Ok(None);
        }
        Ok(match self.settle_prose(inlines)? {
            Some(Known::NotProse) => None,
            Some(_) => Some(Prose(inlines)),
            None => Prose::new(inlines, !self.ts.fonts.cjk_runs()),
        })
    }

    fn settle_prose(&mut self, inlines: &[Inline]) -> Result<Option<&Known>> {
        let place = Place::of(inlines);
        while let Some(Known::Pending) = self.known.paragraphs.get(&place) {
            self.ctx.check_deadline()?;
            match self.queue.take() {
                Some(Taken::Job(job)) => {
                    let paragraphs = job.break_all(&mut self.ts);
                    self.keep_broken(paragraphs);
                }
                Some(Taken::Result(broken)) => self.keep_worker_prose(broken)?,
                None => {
                    let paragraphs = &mut self.known.paragraphs;
                    paragraphs.retain(|_, known| !matches!(known, Known::Pending));
                    self.known.waiting_inlines = 0;
                }
            }
        }
        Ok(self.known.paragraphs.get(&place))
    }

    fn keep_broken(&mut self, paragraphs: Vec<(Place, Option<Known>)>) {
        for (place, known) in paragraphs {
            if !matches!(known, Some(Known::Lines { .. })) {
                self.known.waiting_inlines = self.known.waiting_inlines.saturating_sub(place.len);
            }
            match known {
                Some(known) => self.known.paragraphs.insert(place, known),
                None => self.known.paragraphs.remove(&place),
            };
        }
    }

    fn keep_worker_prose(&mut self, broken: BrokenProse) -> Result<()> {
        let BrokenProse {
            styles,
            mut paragraphs,
        } = broken;
        let known = self.known.base.as_ref().map_or(0, |base| base.styles.len());
        let ids: Vec<StyleId> = (styles.iter())
            .map(|style| self.ts.intern(style))
            .collect::<Result<_>>()?;
        for (_, paragraph) in &mut paragraphs {
            let Some(Known::Lines { lines, .. }) = paragraph else {
                continue;
            };
            for seg in lines.iter_mut().flat_map(|line| &mut line.segs) {
                let new = usize::from(seg.style.0).checked_sub(known);
                if let Some(&id) = new.and_then(|new| ids.get(new)) {
                    seg.style = id;
                }
            }
        }
        self.keep_broken(paragraphs);
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one paragraph box needs each value"
    )]
    pub(super) fn prose(
        &mut self,
        prose: Prose<'d>,
        style: &RunStyle,
        x: f64,
        w: f64,
        base: f64,
        lh: f64,
        align: Align,
        gap: f64,
    ) -> Result<()> {
        self.flush_gap();
        let mut prose_box = 0;
        let lines = self.flow_lines(x, w, base, lh, align, |layout, width| {
            let (number, lines) = layout.prose_lines(prose, style, x, width, base, align)?;
            prose_box = number;
            Ok(lines)
        })?;
        if self.dry_run
            && let Some(lines) = lines
        {
            self.keep_prose(prose, prose_box, lines);
        }
        self.gap(gap);
        Ok(())
    }

    fn prose_lines(
        &mut self,
        prose: Prose<'d>,
        style: &RunStyle,
        x: f64,
        w: f64,
        base: f64,
        align: Align,
    ) -> Result<(usize, Vec<Line>)> {
        let prose_box = ProseBox {
            style: style.clone(),
            config: self.break_config(x, w, base, align),
            dir: self.effective_dir(),
        };
        let number = self.known.box_number(&prose_box);
        self.settle_prose(prose.0)?;
        self.break_ahead(prose, number, &prose_box);
        if let Some(lines) = self.known.take(prose, number) {
            return Ok((number, lines));
        }
        Ok((number, break_prose(&mut self.ts, prose, &prose_box)?))
    }

    fn keep_prose(&mut self, prose: Prose<'_>, prose_box: usize, lines: Vec<Line>) {
        let known = Known::Lines {
            prose_box,
            lines,
            from_job: false,
        };
        self.known.paragraphs.insert(Place::of(prose.0), known);
    }

    pub(super) fn measure_prose<T>(
        &mut self,
        prose: Prose<'d>,
        style: &RunStyle,
        w: f64,
        base: f64,
        align: Align,
        measure: impl FnOnce(&Self, &[Line]) -> T,
    ) -> Result<T> {
        let x = self.page_geom(self.page).left;
        let (prose_box, lines) = self.prose_lines(prose, style, x, w, base, align)?;
        let measured = measure(self, &lines);
        self.keep_prose(prose, prose_box, lines);
        Ok(measured)
    }

    fn break_ahead(&mut self, current: Prose<'d>, number: usize, prose_box: &ProseBox) {
        let known = &mut self.known;
        if self.queue.threads() == 0
            || self.following.is_empty()
            || self.drawn_para_format.is_some()
            || known.waiting_inlines > MAX_AHEAD_INLINES / 2
        {
            return;
        }
        if known.paused_paragraphs > 0 {
            known.paused_paragraphs -= 1;
            return;
        }
        let (right, wrong) = (
            mem::take(&mut known.right_box),
            mem::take(&mut known.wrong_box),
        );
        if wrong > right {
            known.paused_paragraphs = PAUSED_PARAGRAPHS;
            return;
        }
        let end = self.following.as_ptr_range().end as usize;
        let unread = known.unread_by_end.get(&end).copied().unwrap_or(usize::MAX);
        let read = self.following.len().saturating_sub(unread);
        let mut jobs: Vec<Vec<&[Inline]>> = Vec::new();
        let (mut size, mut job_size) = (0, JOB_INLINES);
        let mut blocks = self.following.get(read..).unwrap_or_default().iter();
        for block in blocks.by_ref().take(MAX_SEARCHED_BLOCKS) {
            if let Block::Para(inlines) | Block::Plain(inlines) = block
                && Place::of(inlines) != Place::of(current.0)
                && self.s.source.block(block).is_none()
                && !known.paragraphs.contains_key(&Place::of(inlines))
            {
                if job_size >= JOB_INLINES {
                    jobs.push(Vec::new());
                    job_size = 0;
                }
                size += inlines.len();
                job_size += inlines.len();
                if let Some(job) = jobs.last_mut() {
                    job.push(inlines);
                }
                if known.waiting_inlines + size >= MAX_AHEAD_INLINES {
                    break;
                }
            }
        }
        if known.base.is_none() && size < MIN_AHEAD_INLINES {
            known.paused_paragraphs = jobs.iter().map(Vec::len).sum();
            return;
        }
        known.unread_by_end.insert(end, blocks.len());
        known.waiting_inlines += size;
        let base = (known.base).get_or_insert_with(|| Arc::new(self.ts.fork_for_measuring()));
        let prose_box = Arc::new(prose_box.clone());
        for paragraphs in jobs {
            let pending = paragraphs
                .iter()
                .map(|inlines| (Place::of(inlines), Known::Pending));
            known.paragraphs.extend(pending);
            self.queue.push(ProseJob {
                base: Arc::clone(base),
                prose_box: Arc::clone(&prose_box),
                number,
                paragraphs,
                write_glyphs: self.canvas.write_glyphs,
                cancel: self.ctx.cancel_token().cloned(),
                deadline: self.ctx.deadline(),
            });
        }
    }
}
