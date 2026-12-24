//! Reads a long document on more than one thread.
//!
//! A section of the document starts after a blank line. A thread reads it as
//! if it started a top-level block, and the lines of the thread end with
//! [`Ln::past`] soon after the section. A section counts only when its last
//! block ends where the next section starts. The parser must not read
//! [`Ln::past`] or meet text that depends on earlier text (`Parser::doubt`).
//! The parser of the document takes these sections and reads the other lines
//! itself. The inline phase then splits the top-level blocks between the
//! threads.

use super::definitions::part_base;
use super::*;
use std::num::NonZeroUsize;
use std::sync::{Mutex, MutexGuard, PoisonError};
use weavon_ast::SortCold as _;

/// Makes a parser with the options and limits of the caller.
pub type Fork<'r> = dyn Fn() -> Parser + Sync + 'r;

/// The fewest bytes of a text that more than one thread reads.
const LEAST_TEXT: usize = 256 << 10;
const MOST_THREADS: usize = 8;
/// The fewest bytes for each thread.
const THREAD_TEXT: usize = 64 << 10;
/// The bounds of the usual number of bytes of a section.
const SECTION_SIZE: std::ops::RangeInclusive<usize> = 32 << 10..=256 << 10;
/// A thread also gets the text after its section, up to the size of a section
/// divided by this number.
const PART_AFTER: usize = 32;
/// The stack of a thread for each level of nesting, and its bounds.
const LEVEL_STACK: usize = 64 << 10;
const STACK: std::ops::RangeInclusive<usize> = 2 << 20..=1 << 30;

#[cfg(any(test, feature = "test-hooks"))]
thread_local! {
    /// The number of threads and the least size of a section in a test.
    static FORCED: Cell<Option<(usize, usize)>> = const { Cell::new(None) };
    static COUNTS: Cell<[usize; 4]> = const { Cell::new([0; 4]) };
}

/// Lets `threads` threads read each later text of this thread, in sections
/// of `bytes` bytes or more.
#[cfg(any(test, feature = "test-hooks"))]
pub fn force_threads(threads: usize, bytes: usize) {
    FORCED.set(Some((threads, bytes)));
}

/// Returns the numbers of [`Count`] for the texts of this thread.
#[cfg(any(test, feature = "test-hooks"))]
pub fn counts() -> [usize; 4] {
    COUNTS.get()
}

#[derive(Clone, Copy)]
enum Count {
    /// The texts that more than one thread read.
    Tried,
    /// The texts of them whose result counts.
    Read,
    Sections,
    /// The parts of the inline phase.
    Parts,
}

fn count(what: Count, n: usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    {
        let mut counts = COUNTS.get();
        counts[what as usize] += n;
        COUNTS.set(counts);
    }
    #[cfg(not(any(test, feature = "test-hooks")))]
    let _ = (what, n);
}

/// Returns the number of threads for a text of `len` bytes and the least
/// size of a section.
fn thread_count(len: usize) -> (usize, usize) {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(forced) = FORCED.get() {
        return forced;
    }
    // The step counters of a test count the work of one thread.
    if len < LEAST_TEXT || cfg!(any(test, feature = "test-hooks")) {
        return (1, 0);
    }
    let count = std::thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(MOST_THREADS)
        .min(len / THREAD_TEXT);
    let size = (len / (count * 4)).clamp(*SECTION_SIZE.start(), *SECTION_SIZE.end());
    (count, size)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The place of a section in the text. The lines count from 1.
pub(super) struct Span {
    number: usize,
    start: usize,
    end: usize,
    line: u32,
    pub(super) next_line: u32,
}

struct Spans<'t> {
    text: &'t str,
    size: usize,
    next: Span,
}

impl Iterator for Spans<'_> {
    type Item = Span;

    /// A section ends before a line that starts with `#`. A long section with
    /// no such line ends before a line that starts with an ASCII letter.
    fn next(&mut self) -> Option<Span> {
        let Span { start, line, .. } = self.next;
        let (mut at, mut n) = (start, line);
        let mut line_before = "";
        let mut letter = None;
        let mut fence = None;
        let cut = loop {
            let rest = self.text.get(at..)?;
            let Some(&first) = rest.as_bytes().first() else {
                break (at, n);
            };
            let size = at - start;
            if size >= self.size
                && (first == b'#' || first.is_ascii_alphabetic())
                && (fence.is_none() || size >= 4 * self.size)
                && line_before.trim_ascii_end().is_empty()
            {
                if first == b'#' {
                    break (at, n);
                }
                letter = letter.or(Some((at, n)));
            }
            if size >= 2 * self.size
                && let Some(cut) = letter
            {
                break cut;
            }
            let len = rest.find('\n').map_or(rest.len(), |k| k + 1);
            line_before = rest.get(..len)?;
            if matches!(first, b'`' | b'~') {
                let info = line_before.trim_start_matches(char::from(first));
                let marks = len - info.len() >= 3 && !info.contains(char::from(first));
                if marks && fence.is_none_or(|open| open == first) {
                    fence = fence.is_none().then_some(first);
                }
            }
            at += len;
            n = n.saturating_add(1);
        };
        let number = self.next.number;
        self.next = Span {
            number: number + 1,
            start: cut.0,
            end: cut.0,
            line: cut.1,
            next_line: cut.1,
        };
        (cut.0 > start).then_some(Span {
            number,
            start,
            end: cut.0,
            line,
            next_line: cut.1,
        })
    }
}

/// The budgets for splits, labels, citation groups and expansions.
pub(super) type Budgets = [u64; 4];

/// What one parser of a thread gives to the parser of the document.
struct Part {
    pending: Pending,
    later: Vec<(usize, Text, u32, Definition)>,
    log: Vec<LogMessage>,
    meta: Meta,
    top_headers: Vec<usize>,
    top_resolve: Vec<usize>,
    used_notes: Vec<Text>,
    note_number: i64,
    graphicspath_texts: Vec<(Text, bool)>,
    raw_tex: bool,
    defines_macros: bool,
    kept_html: bool,
    has_escaped_period: bool,
    /// How much of each budget the thread used.
    used: Budgets,
    doubtful: bool,
}

pub(super) struct Section {
    span: Span,
    blocks: Vec<Block>,
    part: Part,
}

/// The top-level blocks from the index `base` on, and the ones of them that
/// the inline phase reads.
struct Chunk<'b> {
    base: usize,
    blocks: &'b mut [Block],
    top: &'b [usize],
}

fn chunks<'b>(mut blocks: &'b mut [Block], top: &'b [usize], size: usize) -> Vec<Chunk<'b>> {
    let mut base = 0;
    let mut out = Vec::new();
    for top in top.chunks(size) {
        let end = top.last().map_or(base, |k| k + 1);
        let Some((head, tail)) = blocks.split_at_mut_checked(end - base) else {
            break;
        };
        out.push(Chunk {
            base,
            blocks: head,
            top,
        });
        blocks = tail;
        base = end;
    }
    out
}

impl Chunk<'_> {
    fn each(&mut self, mut f: impl FnMut(usize, &mut Block)) {
        for &k in self.top {
            if let Some(block) = self.blocks.get_mut(k - self.base) {
                f(k, block);
            }
        }
    }
}

pub(super) struct Threads<'r> {
    count: usize,
    section_size: usize,
    stack: usize,
    fork: &'r Fork<'r>,
}

impl<'r> Threads<'r> {
    /// Returns `None` when one thread must read the text of `len` bytes.
    pub(super) fn new(parser: &Parser, len: usize, fork: &'r Fork<'r>) -> Option<Self> {
        let (count, section_size) = thread_count(len);
        let supported = part_base(1).is_some() && u32::try_from(len).is_ok();
        (count > 1 && supported && !parser.track_spans && parser.max_depth > 0).then(|| Threads {
            count,
            section_size,
            stack: parser
                .max_depth
                .saturating_mul(LEVEL_STACK)
                .clamp(*STACK.start(), *STACK.end()),
            fork,
        })
    }

    /// Runs `job` on each thread. The job must take its work from a shared
    /// queue, because the system can refuse to start a thread.
    fn run(&self, job: &(dyn Fn() + Sync)) {
        std::thread::scope(|scope| {
            for _ in 1..self.count {
                let thread = std::thread::Builder::new().stack_size(self.stack);
                if thread.spawn_scoped(scope, job).is_err() {
                    break;
                }
            }
            job();
        });
    }

    /// Returns `None` when one parser must read the whole text.
    pub(super) fn read(&self, text: &str) -> Option<(Parser, Pandoc)> {
        let spans = Mutex::new(Spans {
            text,
            size: self.section_size,
            next: Span {
                number: 1,
                start: 0,
                end: 0,
                line: 1,
                next_line: 1,
            },
        });
        let done = Mutex::new(Vec::new());
        let after = self.section_size / PART_AFTER;
        self.run(&|| {
            loop {
                let span = lock(&spans).next();
                let Some(span) = span else { break };
                if let Some(section) = (self.fork)().read_section(text, span, after) {
                    lock(&done).push(section);
                }
            }
        });
        let mut parser = (self.fork)();
        parser.start_document(text.len());
        parser.ready = done.into_inner().unwrap_or_else(PoisonError::into_inner);
        parser
            .ready
            .sort_cold_by_key(|section| std::cmp::Reverse(section.span.number));
        let sections = parser.ready.first().map_or(0, |last| last.span.number);
        parser
            .defs
            .pending
            .resize_with(sections + 1, Pending::default);
        count(Count::Tried, 1);
        let mut blocks = Vec::with_capacity(parser.ready.iter().map(|s| s.blocks.len()).sum());
        let (mut at, mut line) = (0, 1);
        while let Some(span) = parser.take_section(line, &mut blocks) {
            (at, line) = (span.end, span.next_line);
        }
        if at < text.len() {
            parser.top_blocks = blocks;
            blocks = parser.read_lines(text.get(at..)?, line, true).ok()?;
        }
        let doc = parser.finish_document(blocks, Some(self)).ok()?;
        if parser.doubtful {
            return None;
        }
        count(Count::Read, 1);
        Some((parser, doc))
    }

    /// Does the work of `Parser::resolve_document` for the blocks `top` of
    /// `blocks`.
    pub(super) fn resolve(&self, parser: &mut Parser, blocks: &mut [Block], top: &[usize]) {
        let size = top.len().div_ceil(self.count * 8).max(1);
        let shared = Arc::new(std::mem::take(&mut parser.defs));
        let jobs = chunks(blocks, top, size);
        let share = jobs.len().max(1) as u64;
        let budgets = parser.budgets().map(|left| left / share);
        let jobs = Mutex::new(jobs.into_iter());
        let done = Mutex::new(Vec::new());
        self.run(&|| {
            let mut thread = (self.fork)();
            thread.shared = Some(Arc::clone(&shared));
            thread.depth = 1;
            loop {
                let job = lock(&jobs).next();
                let Some(mut chunk) = job else { break };
                thread.start_part(budgets);
                let mut cited = Vec::new();
                chunk.each(|k, block| {
                    if thread.can_read() {
                        thread.numbers_cites = false;
                        thread.resolve_block_in_place(block);
                        if thread.numbers_cites {
                            cited.push(k);
                        }
                    }
                });
                let part = thread.take_part(budgets);
                lock(&done).push((chunk.base, cited, part));
            }
        });
        let mut parts = done.into_inner().unwrap_or_else(PoisonError::into_inner);
        parts.sort_cold_by_key(|(base, ..)| *base);
        count(Count::Parts, parts.len());
        // The note numbers of a part count from zero.
        let mut cited = Vec::new();
        let mut shifts = Vec::with_capacity(parts.len());
        for (base, cites, part) in parts {
            if parser.note_number != 0 {
                cited.extend(cites);
            }
            shifts.push((base, parser.note_number));
            parser.doubtful |= part.doubtful || part.defines_macros;
            parser.absorb(part, 0);
        }
        if cited.is_empty() {
            return;
        }
        let size = cited.len().div_ceil(self.count * 8);
        let jobs = Mutex::new(chunks(blocks, &cited, size).into_iter());
        self.run(&|| {
            loop {
                let job = lock(&jobs).next();
                let Some(mut chunk) = job else { break };
                chunk.each(|k, block| {
                    let next = shifts.partition_point(|(base, _)| *base <= k);
                    let part = shifts.get(..next).and_then(<[_]>::last);
                    let shift = part.map_or(0, |(_, shift)| *shift);
                    weavon_ast::walk::walk_inlines_mut(block, |x| {
                        if let Inline::Cite(b) = x {
                            b.0.iter_mut().for_each(|cite| cite.note_num += shift);
                        }
                    });
                });
            }
        });
    }
}

impl Parser {
    /// Records that the result of this thread can differ from the one of a
    /// parser that reads the whole document.
    pub fn doubt(&mut self) {
        self.doubtful |= self.later.is_some();
    }

    pub fn last_line(&mut self) -> u32 {
        if self.end_line == 0 {
            self.doubt();
        }
        self.end_line
    }

    pub fn defer_raw_tex(&mut self, raw: &str) {
        self.phase2_extra += 1;
        self.may_define(raw);
    }

    /// Records whether the raw TeX `raw` can define a macro for the text
    /// after it.
    pub fn may_define(&mut self, raw: &str) {
        self.defines_macros |= ["def", "let", "ommand", "nvironment", "Operator"]
            .iter()
            .any(|part| raw.contains(part));
    }

    /// Returns what is left of the limits on repeated work.
    pub(super) fn budgets(&self) -> Budgets {
        [
            self.split_budget as u64,
            self.label_budget as u64,
            self.failed_cite_budget as u64,
            self.expansion_left,
        ]
    }

    fn set_budgets(&mut self, [split, label, cite, expansion]: Budgets) {
        self.split_budget = split as usize;
        self.label_budget = label as usize;
        self.failed_cite_budget = cite as usize;
        self.expansion_left = expansion;
    }

    fn start_part(&mut self, budgets: Budgets) {
        self.set_budgets(budgets);
        self.later = Some(Vec::new());
    }

    /// Returns the part that this parser read with `budgets`.
    fn take_part(&mut self, budgets: Budgets) -> Part {
        let left = self.budgets();
        Part {
            used: std::array::from_fn(|k| budgets[k].saturating_sub(left[k])),
            doubtful: self.doubtful || self.read_error.is_some(),
            raw_tex: self.phase2_extra > 0,
            pending: std::mem::take(&mut self.pending),
            later: self.later.take().unwrap_or_default(),
            log: std::mem::take(&mut self.log),
            meta: std::mem::take(&mut self.meta),
            top_headers: std::mem::take(&mut self.top_header_blocks),
            top_resolve: std::mem::take(&mut self.top_resolve_blocks),
            used_notes: std::mem::take(&mut self.used_notes),
            note_number: std::mem::take(&mut self.note_number),
            graphicspath_texts: std::mem::take(&mut self.graphicspath_texts),
            defines_macros: self.defines_macros,
            kept_html: self.kept_html,
            has_escaped_period: self.has_escaped_period,
        }
    }

    /// Adds what a thread read after the text of this parser. The blocks of
    /// the thread come after `blocks` other blocks.
    fn absorb(&mut self, mut part: Part, blocks: usize) {
        let mut log = part.log.into_iter();
        let mut done = 0;
        for (messages, label, line, definition) in part.later {
            self.log.extend(log.by_ref().take(messages - done));
            done = messages;
            self.define(label, line, definition);
        }
        self.log.extend(log);
        let left = self.budgets();
        self.set_budgets(std::array::from_fn(|k| {
            left[k].saturating_sub(part.used[k])
        }));
        for (key, value) in part.meta.0 {
            self.meta.insert(key, value);
        }
        for (own, more) in [
            (&mut self.top_header_blocks, &mut part.top_headers),
            (&mut self.top_resolve_blocks, &mut part.top_resolve),
        ] {
            more.iter_mut().for_each(|k| *k += blocks);
            own.append(more);
        }
        self.used_notes.append(&mut part.used_notes);
        self.note_number += part.note_number;
        self.graphicspath_texts.append(&mut part.graphicspath_texts);
        self.defines_macros |= part.defines_macros;
        self.kept_html |= part.kept_html;
        self.has_escaped_period |= part.has_escaped_period;
    }

    fn read_section(mut self, text: &str, span: Span, after: usize) -> Option<Section> {
        let len = (span.end - span.start) as u64;
        let budgets = [4 * len, len, 8 * len, 32 * len];
        self.start_part(budgets);
        self.pending_base = part_base(span.number)?;
        let mut end = span.end;
        while end < text.len().min(span.end + after) {
            let rest = text.get(end..)?;
            end += rest.find('\n').map_or(rest.len(), |k| k + 1);
        }
        let last = span.end == text.len();
        if !last {
            self.stop_line = span.next_line;
        }
        let lines = text.get(span.start..end)?;
        let blocks = self.read_lines(lines, span.line, end == text.len()).ok()?;
        let whole = last || self.stopped_at == span.next_line;
        let part = self.take_part(budgets);
        (whole && !part.doubtful).then_some(Section { span, blocks, part })
    }

    /// Takes the section that starts on line `line`, when a thread read it,
    /// and drops the sections before it.
    pub(super) fn take_section(&mut self, line: u32, out: &mut Vec<Block>) -> Option<Span> {
        let mut taken = None;
        while taken.is_none()
            && let Some(mut section) = self.ready.pop_if(|section| section.span.line <= line)
        {
            // A spent budget stops some searches. With `latex_macros`, the
            // parser keeps each raw block after a `\graphicspath`.
            if section.span.line == line
                && std::iter::zip(section.part.used, self.budgets()).all(|(used, left)| used < left)
                && !(section.part.raw_tex && !self.graphicspath_texts.is_empty())
            {
                if let Some(pending) = self.defs.pending.get_mut(section.span.number) {
                    *pending = std::mem::take(&mut section.part.pending);
                }
                self.defs.has_sections = true;
                self.absorb(section.part, out.len());
                out.append(&mut section.blocks);
                taken = Some(section.span);
                count(Count::Sections, 1);
            }
        }
        self.stop_line = self
            .ready
            .last()
            .map_or(u32::MAX, |section| section.span.line);
        taken
    }

    /// Tells whether the inline phase reads each block with the same result
    /// in any order.
    pub(super) fn inlines_have_no_order(&self) -> bool {
        !self.strip_comments
            && !self.defines_macros
            && !self.defs.ordered_lookups
            && self.finished_headers == self.defs.header_count()
    }
}
