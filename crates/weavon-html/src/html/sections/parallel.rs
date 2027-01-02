#[cfg(not(target_arch = "wasm32"))]
use std::iter::repeat_with;
#[cfg(not(target_arch = "wasm32"))]
use std::num::NonZeroUsize;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

use weavon_ast::{Block, Inline, Pandoc};
#[cfg(not(target_arch = "wasm32"))]
use weavon_core::parallel::with_helpers;
use weavon_core::{CancelToken, Context, WriterOptions};
#[cfg(not(target_arch = "wasm32"))]
use weavon_core::{Error, LogMessage, ObfuscationMethod, ReferenceLocation, WrapOption};
use weavon_layout::Sink;
#[cfg(not(target_arch = "wasm32"))]
use weavon_layout::Stop;

use super::*;

mod count;
pub(crate) use count::collect_footnote_like_ids;
#[cfg(not(target_arch = "wasm32"))]
use count::count_slice_state;

#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_MIN_BLOCKS: usize = 96;
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_MIN_WEIGHT: usize = 2_048;
#[cfg(not(target_arch = "wasm32"))]
const WORK_PER_THREAD: usize = 1_500;
#[cfg(not(target_arch = "wasm32"))]
const MOST_THREADS: usize = 8;
/// More slices than threads, so that no thread waits long for the last slice.
#[cfg(not(target_arch = "wasm32"))]
const SLICES_PER_THREAD: usize = 3;
const COUNT_MAX_DEPTH: usize = 128;
#[cfg(not(target_arch = "wasm32"))]
const STACK: usize = if cfg!(debug_assertions) {
    8 << 20
} else {
    1 << 20
};

#[derive(Clone)]
pub(crate) struct WorkerLimits {
    pub(crate) max_depth: usize,
    pub(crate) max_table_cells: usize,
    pub(crate) max_output_size: usize,
    pub(crate) strict_html: bool,
    pub(crate) deadline: Option<Instant>,
    pub(crate) cancel: Option<CancelToken>,
}

impl WorkerLimits {
    pub(crate) fn from_context(context: &Context) -> Self {
        Self {
            max_depth: context.limits.max_nesting_depth,
            max_table_cells: context.limits.max_table_cells,
            max_output_size: usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX),
            strict_html: context.compat_mode().is_native() || context.is_sandboxed(),
            deadline: context.deadline(),
            cancel: context.cancel_token().cloned(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn stop(&self) -> Option<Stop> {
        match (self.cancel.as_ref(), self.deadline) {
            (Some(token), Some(deadline)) => Some(Stop::flag_and_deadline(token.flag(), deadline)),
            (Some(token), None) => Some(Stop::flag(token.flag())),
            (None, Some(deadline)) => Some(Stop::at(deadline)),
            (None, None) => None,
        }
    }
}

impl<'a> Html<'a> {
    #[inline(never)]
    pub(crate) fn new_with_limits(
        options: &'a WriterOptions,
        version: Version,
        limits: WorkerLimits,
        min_level: i64,
    ) -> Html<'a> {
        Html {
            options,
            version,
            max_depth: limits.max_depth,
            max_table_cells: limits.max_table_cells,
            deadline: limits.deadline,
            cancel: limits.cancel,
            slides: None,
            slide_group_depth: 0,
            group_ends: None,
            incremental_flags: Vec::new(),
            out: Sink::recorder(),
            notes: Vec::new(),
            pending_from: 0,
            section_numbers: SectionCounters::new(
                if matches!(version, Version::Epub2 | Version::Epub3) {
                    &[]
                } else {
                    &options.number_offset
                },
                limits.max_output_size,
            ),
            flushed: 0,
            note_groups: 0,
            block_level: 0,
            plain_paragraphs: false,
            trailing: Attrs::new(),
            incremental: options.incremental,
            in_link: false,
            in_cite: false,
            obfuscating: false,
            may_be_indented: false,
            min_level,
            warnings: RefCell::new(Vec::new()),
            leading_levels: RefCell::new(HashMap::new()),
            toc_entries: Vec::new(),
            writing_toc: false,
            toc_hidden: false,
            toc_open: Vec::new(),
            wrote_q_tags: false,
            wrote_math: false,
            wrote_bibliography: false,
            registry: None,
            code_blocks: 0,
            wrote_highlighting: false,
            native: options.native_features,
            strict_html: limits.strict_html || options.native_features,
            note_source: &[],
            taken_note_ids: None,
            math_buf: String::new(),
            code_buf: String::new(),
            highlight_session: None,
            last_highlight_syntax: None,
            last_unknown_class: None,
        }
    }
}

pub(crate) fn write_chunks(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    version: Version,
) -> Result<Vec<String>> {
    if let Some(chunks) = try_write_parallel_chunks(doc, options, context, version)? {
        return Ok(chunks);
    }
    let text = write_with_slides_serial(doc, options, context, version, None)?;
    if text.is_empty() {
        Ok(Vec::new())
    } else {
        Ok(vec![text.into_string()])
    }
}

pub(super) fn is_flat_block(block: &Block) -> bool {
    match block {
        Block::Header(b) => {
            heading_tag(b.0).is_some() && b.1.classes.is_empty() && b.1.attributes.is_empty()
        }
        Block::Para(xs) | Block::Plain(xs) => xs
            .first()
            .is_some_and(|x| matches!(x, Inline::Str(s) if !s.is_empty())),
        Block::Div(_) | Block::RawBlock(_) => false,
        _ => true,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_flat(writer: &Html<'_>, blocks: &[Block]) -> bool {
    writer.html5()
        && writer.options.identifier_prefix.is_empty()
        && blocks.iter().all(is_flat_block)
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy)]
struct SlicePlan {
    start: usize,
    end: usize,
    est_bytes: usize,
    open_levels: [i64; 8],
    open_len: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct SliceCounts {
    notes: usize,
    code_blocks: usize,
    taken_note_ids: Vec<Text>,
    ok: bool,
}

#[cfg(not(target_arch = "wasm32"))]
struct SliceResult {
    html: String,
    /// The list items of the notes of the slice, and the number of them.
    note_html: String,
    notes: usize,
    warnings: Vec<LogMessage>,
    actual_code_blocks: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[inline]
fn block_weight(block: &Block) -> usize {
    match block {
        Block::Para(xs) | Block::Plain(xs) => xs.len() + 4,
        Block::Header(b) => b.2.len() + 6,
        Block::CodeBlock(b) => b.1.len() / 8 + 48,
        Block::BulletList(items) => items.len() * 16 + 8,
        Block::OrderedList(b) => b.1.len() * 16 + 8,
        Block::DefinitionList(items) => items.len() * 24 + 8,
        Block::BlockQuote(bs) => bs.len() * 12 + 8,
        Block::Div(b) => b.1.len() * 12 + 8,
        Block::Table(t) => {
            let mut rows = 0usize;
            for body in &t.bodies {
                rows = rows.saturating_add(body.body.len());
            }
            rows.saturating_mul(24) + 32
        }
        Block::Figure(b) => b.2.len() * 16 + 16,
        Block::RawBlock(b) => b.1.len() / 32 + 4,
        Block::LineBlock(ls) => ls.len() * 8 + 4,
        Block::HorizontalRule => 2,
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn is_safe_cut_block(writer: &Html<'_>, block: &Block) -> bool {
    !matches!(block, Block::RawBlock(_) | Block::Div(_) | Block::Plain(_))
        && writer.block_present(block)
}

#[cfg(not(target_arch = "wasm32"))]
fn is_safe_cut(writer: &Html<'_>, prev: &Block, next: &Block) -> bool {
    is_safe_cut_block(writer, prev) && is_safe_cut_block(writer, next)
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn plan_slices(
    probe: &Html<'_>,
    blocks: &[Block],
    most_threads: usize,
) -> Option<(Vec<SlicePlan>, usize, bool)> {
    let mut total_weight = 0usize;
    let mut weights = Vec::with_capacity(blocks.len());
    for block in blocks {
        let w = block_weight(block);
        weights.push(u32::try_from(w).unwrap_or(u32::MAX));
        total_weight = total_weight.saturating_add(w);
    }
    if total_weight < PARALLEL_MIN_WEIGHT || (probe.max_depth < 64 && !is_flat(probe, blocks)) {
        return None;
    }
    let threads = (total_weight / WORK_PER_THREAD).clamp(1, most_threads);
    if threads <= 1 {
        return None;
    }
    let desired = threads * SLICES_PER_THREAD;

    let mut plans = Vec::with_capacity(desired);
    let mut open_levels = [0i64; 8];
    let mut open_len = 0usize;
    let mut cur_start = 0usize;
    let mut cur_open_levels = open_levels;
    let mut cur_open_len = open_len;
    let mut cur_weight = 0usize;
    let mut acc_weight = 0usize;
    let mut next_target = total_weight / desired;

    for (idx, (block, &w)) in blocks.iter().zip(&weights).enumerate() {
        if plans.len() + 1 < desired
            && idx > cur_start
            && acc_weight >= next_target
            && is_safe_cut(probe, &blocks[idx - 1], block)
        {
            plans.push(SlicePlan {
                start: cur_start,
                end: idx,
                est_bytes: cur_weight.saturating_mul(16).max(4096),
                open_levels: cur_open_levels,
                open_len: cur_open_len,
            });
            cur_start = idx;
            cur_open_levels = open_levels;
            cur_open_len = open_len;
            cur_weight = 0;
            next_target = total_weight * (plans.len() + 1) / desired;
        }
        if let Block::Header(b) = block {
            let level = b.0;
            while open_len > 0 && open_levels[open_len - 1] >= level {
                open_len -= 1;
            }
            if open_len < open_levels.len() {
                open_levels[open_len] = level;
                open_len += 1;
            }
        }
        let w = w as usize;
        cur_weight = cur_weight.saturating_add(w);
        acc_weight = acc_weight.saturating_add(w);
    }

    if cur_start < blocks.len() {
        plans.push(SlicePlan {
            start: cur_start,
            end: blocks.len(),
            est_bytes: cur_weight.saturating_mul(16).max(4096),
            open_levels: cur_open_levels,
            open_len: cur_open_len,
        });
    }
    if plans.len() <= 1 {
        return None;
    }
    let last_may_be_empty = blocks
        .last()
        .is_some_and(|block| !is_safe_cut_block(probe, block));
    Some((plans, threads, last_may_be_empty))
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn try_write_parallel_chunks(
    _doc: &Pandoc,
    _options: &WriterOptions,
    _context: &mut Context,
    _version: Version,
) -> Result<Option<Vec<String>>> {
    Ok(None)
}

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
fn output_limit_err() -> weavon_core::error::BoxError {
    Error::App("The HTML output exceeds the output limit.".into_text()).into()
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
fn finish_slice_html(writer: &mut Html<'_>) -> Result<String> {
    let out = std::mem::replace(&mut writer.out, Sink::recorder());
    let text = out.finish();
    writer.check_deadline()?;
    let Some(mut html) = text else {
        return Err(output_limit_err());
    };
    if writer.options.prefer_ascii {
        html = ascii_references(&html);
    }
    Ok(html)
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn render_slice(
    worker: &mut Html<'_>,
    slice: &[Block],
    plan: SlicePlan,
    width: Option<usize>,
    limits: &WorkerLimits,
    start_notes: usize,
    start_code: usize,
) -> Result<SliceResult> {
    worker.flushed = start_notes;
    worker.code_blocks = start_code;
    worker.out = Sink::with_stop(width, limits.max_output_size, limits.stop());
    worker.out.reserve(plan.est_bytes);

    if is_flat(worker, slice) {
        worker.render_flat_sections_with_open(slice, 0, plan.open_levels, plan.open_len)?;
    } else {
        worker.section_blocks(slice, 0)?;
    }
    let html = finish_slice_html(worker)?;
    let actual_code_blocks = worker.code_blocks - start_code;
    let notes = worker.notes.len();
    let mut note_html = String::new();
    if notes > 0 {
        worker.out = Sink::with_stop(width, limits.max_output_size, limits.stop());
        worker.out.reserve(notes.saturating_mul(128));
        worker.note_items(0, notes);
        note_html = finish_slice_html(worker)?;
    }
    Ok(SliceResult {
        html,
        note_html,
        notes,
        warnings: worker.warnings.take(),
        actual_code_blocks,
    })
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
fn finish_parallel_chunks(
    results: Vec<Option<Result<SliceResult>>>,
    counts: Vec<SliceCounts>,
    blocks: &[Block],
    options: &WriterOptions,
    context: &mut Context,
    version: Version,
    width: Option<usize>,
) -> Result<Option<Vec<String>>> {
    let limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let mut chunks = Vec::with_capacity(2 * results.len() + 2);
    let mut notes = Vec::with_capacity(results.len());
    let mut warnings = Vec::new();
    let mut taken_note_ids = Vec::new();

    for (slot, expected) in results.into_iter().zip(counts) {
        let Some(slice) = slot.transpose()? else {
            return Ok(None);
        };
        if slice.notes != expected.notes || slice.actual_code_blocks != expected.code_blocks {
            return Ok(None);
        }
        taken_note_ids.extend(expected.taken_note_ids);
        warnings.extend(slice.warnings);
        chunks.push(slice.html);
        notes.push(slice.note_html);
    }
    if notes.iter().any(|html| !html.is_empty()) {
        let mut section = Html::new(options, version, context, 1);
        section.note_source = blocks;
        if section.native {
            section.taken_note_ids = Some(taken_note_ids);
        }
        section.out = Sink::with_stop(width, limit, context.layout_stop());
        section.footnote_section(ReferenceLocation::EndOfDocument, &[])?;
        let mut start = finish_slice_html(&mut section)?;
        let end = start.split_off(start.rfind("</ol>").unwrap_or(start.len()));
        start.truncate(start.trim_end_matches('\n').len());
        chunks.push(start);
        chunks.append(&mut notes);
        chunks.push(end);
    }
    chunks.retain(|html| !html.is_empty());
    let bytes: usize = chunks.iter().map(|html| html.len() + 1).sum();
    if bytes.saturating_sub(1) > limit {
        return Err(output_limit_err());
    }
    while let Some(last) = chunks.last_mut() {
        let trimmed = last.trim_end_matches('\n').len();
        last.truncate(trimmed);
        if last.is_empty() {
            chunks.pop();
        } else {
            break;
        }
    }
    for warning in warnings {
        context.report(warning);
    }
    Ok(Some(chunks))
}

#[cfg(not(target_arch = "wasm32"))]
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The work of all threads. Each thread first counts slices and then renders
/// slices, because a slice needs the numbers of the notes before it.
#[cfg(not(target_arch = "wasm32"))]
struct ParallelJob<'a> {
    blocks: &'a [Block],
    options: &'a WriterOptions,
    version: Version,
    width: Option<usize>,
    limits: WorkerLimits,
    plans: Vec<SlicePlan>,
    last_is_raw_or_div: bool,
    abort: AtomicBool,
    fallback_serial: AtomicBool,
    next_count: AtomicUsize,
    next_slice: AtomicUsize,
    /// The number of counted slices, and the counts of each slice.
    counts: Mutex<(usize, Vec<SliceCounts>)>,
    all_counted: Condvar,
    results: Mutex<Vec<Option<Result<SliceResult>>>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ParallelJob<'_> {
    /// A writer without the state of another slice, so that the output does
    /// not depend on which thread renders a slice.
    fn writer(&self) -> Html<'_> {
        let mut writer = Html::new_with_limits(self.options, self.version, self.limits.clone(), 1);
        writer.note_source = self.blocks;
        writer
    }

    fn count_slices(&self) {
        let writer = self.writer();
        loop {
            let idx = self.next_count.fetch_add(1, Relaxed);
            let Some(plan) = self.plans.get(idx) else {
                return;
            };
            let counts = count_slice_state(&writer, &self.blocks[plan.start..plan.end]);
            self.fallback_serial.fetch_or(!counts.ok, Relaxed);
            let mut all = lock(&self.counts);
            all.1[idx] = counts;
            all.0 += 1;
            if all.0 == self.plans.len() {
                self.all_counted.notify_all();
            }
        }
    }

    /// The numbers of notes and of code blocks before a slice. The first slice
    /// waits for no count, except when a note decides how the document ends.
    fn counts_before(&self, idx: usize) -> (usize, usize) {
        if idx == 0 && !self.last_is_raw_or_div {
            return (0, 0);
        }
        let mut all = lock(&self.counts);
        while all.0 < self.plans.len() {
            all = self
                .all_counted
                .wait(all)
                .unwrap_or_else(PoisonError::into_inner);
        }
        let notes = |counts: &[SliceCounts]| counts.iter().map(|c| c.notes).sum::<usize>();
        if self.last_is_raw_or_div && notes(&all.1) > 0 {
            self.fallback_serial.store(true, Relaxed);
        }
        let before = &all.1[..idx];
        (notes(before), before.iter().map(|c| c.code_blocks).sum())
    }

    #[inline(never)]
    fn work(&self) {
        self.count_slices();
        loop {
            let idx = self.next_slice.fetch_add(1, Relaxed);
            let Some(&plan) = self.plans.get(idx) else {
                return;
            };
            let (notes, code) = self.counts_before(idx);
            if self.fallback_serial.load(Relaxed) || self.abort.load(Relaxed) {
                return;
            }
            let slice = &self.blocks[plan.start..plan.end];
            let mut writer = self.writer();
            let result = render_slice(
                &mut writer,
                slice,
                plan,
                self.width,
                &self.limits,
                notes,
                code,
            );
            self.abort.fetch_or(result.is_err(), Relaxed);
            lock(&self.results)[idx] = Some(result);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[inline(never)]
pub(crate) fn try_write_parallel_chunks(
    doc: &Pandoc,
    options: &WriterOptions,
    context: &mut Context,
    version: Version,
) -> Result<Option<Vec<String>>> {
    #[cfg(test)]
    if !is_forcing_live_sink() {
        return Ok(None);
    }
    let blocks = &doc.blocks;
    if options.template.is_some()
        || options.section_divs
        || options.number_sections
        || options.reference_location != ReferenceLocation::EndOfDocument
        || options.email_obfuscation == ObfuscationMethod::JavascriptObfuscation
        || !options.syntax_definitions.is_empty()
        || matches!(version, Version::Epub2 | Version::Epub3)
        || blocks.len() < PARALLEL_MIN_BLOCKS
    {
        return Ok(None);
    }
    let cores = std::thread::available_parallelism().map_or(1, NonZeroUsize::get);
    if cores <= 1 {
        return Ok(None);
    }
    context.check_deadline()?;
    let probe = Html::new(options, version, context, 1);
    let Some((plans, threads, last_is_raw_or_div)) =
        plan_slices(&probe, blocks, cores.min(MOST_THREADS))
    else {
        return Ok(None);
    };
    let width = match options.wrap_text {
        WrapOption::WrapAuto => usize::try_from(options.columns).ok(),
        WrapOption::WrapNone | WrapOption::WrapPreserve => None,
    };
    let count = plans.len();
    let job = ParallelJob {
        blocks,
        options,
        version,
        width,
        limits: WorkerLimits::from_context(context),
        plans,
        last_is_raw_or_div,
        abort: AtomicBool::new(false),
        fallback_serial: AtomicBool::new(false),
        next_count: AtomicUsize::new(0),
        next_slice: AtomicUsize::new(0),
        counts: Mutex::new((0, repeat_with(SliceCounts::default).take(count).collect())),
        all_counted: Condvar::new(),
        results: Mutex::new(repeat_with(|| None).take(count).collect()),
    };
    with_helpers(threads - 1, STACK, &|| job.work(), &mut |_| job.work());
    context.check_deadline()?;
    if job.fallback_serial.load(Relaxed) {
        return Ok(None);
    }
    let results = job
        .results
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    let (_, counts) = job
        .counts
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    finish_parallel_chunks(results, counts, blocks, options, context, version, width)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Attr, Block, Inline, Pandoc};
    use weavon_core::{CancelToken, Context, WriterOptions};

    #[test]
    fn parallel_html_matches_serial_with_nested_notes_code_blocks_divs_and_id_prefix() {
        let mut blocks = Vec::new();
        for i in 0..160 {
            blocks.push(Block::header(
                if i % 4 == 0 { 2 } else { 3 },
                Attr::new(format!("sec-{i}"), vec![], vec![]),
                vec![Inline::Str(format!("Heading {i}").into())],
            ));
            if i % 7 == 0 {
                blocks.push(Block::raw_block(
                    weavon_ast::Format::new("latex"),
                    "\\newpage".into(),
                ));
                continue;
            }
            if i % 11 == 0 {
                blocks.push(Block::Para(vec![]));
                continue;
            }
            blocks.push(Block::Para(vec![
                Inline::Str("Some ".into()),
                Inline::Emph(vec![
                    Inline::Str("italic".into()),
                    Inline::Note(vec![Block::Para(vec![
                        Inline::Str(format!("Outer note {i} ").into()),
                        Inline::Note(vec![Block::Para(vec![Inline::Str(
                            "Inner dropped note".into(),
                        )])]),
                    ])]),
                ]),
                Inline::Space,
                Inline::Str(
                    "prose with enough words to exceed the parallel threshold cleanly.".into(),
                ),
            ]));
            if i % 5 == 0 {
                blocks.push(Block::code_block(
                    Attr::new("", vec!["rust".into()], vec![]),
                    format!("fn f_{i}() -> usize {{ {i} }}\n").into(),
                ));
            }
            if i % 10 == 0 {
                let div_id = if i == 20 {
                    "footnotes".to_owned()
                } else if i == 40 {
                    "footnotes-1".to_owned()
                } else {
                    format!("box-{i}")
                };
                blocks.push(Block::div(
                    Attr::new(div_id, vec!["callout".into()], vec![]),
                    vec![Block::Para(vec![Inline::Str("Inside div".into())])],
                ));
            }
        }
        let doc = Pandoc {
            blocks,
            ..Default::default()
        };

        for (prefix, native) in [("", false), ("p-", false), ("", true)] {
            let mut opts = WriterOptions::default();
            opts.identifier_prefix = prefix.into();
            opts.native_features = native;
            opts.highlight_style = Some("pygments".into());

            let mut serial_ctx = Context::pure();
            let serial = crate::html::write(&doc, &opts, &mut serial_ctx, Version::Html5).unwrap();

            let mut par_ctx = Context::pure();
            let chunks = with_forced_live_sink(|| {
                try_write_parallel_chunks(&doc, &opts, &mut par_ctx, Version::Html5)
            })
            .unwrap()
            .expect("parallel path should activate");
            assert!(chunks.len() >= 2, "expected multiple parallel chunks");
            assert_eq!(chunks.join("\n"), serial.as_str());
        }

        let mut cut_blocks = Vec::new();
        for i in 0..18 {
            cut_blocks.push(Block::header(
                if i % 3 == 0 { 1 } else { 2 },
                Attr::new(format!("c-{i}"), vec![], vec![]),
                vec![Inline::Str(format!("Cut {i}").into())],
            ));
            match i % 6 {
                0 => cut_blocks.push(Block::raw_block(
                    weavon_ast::Format::new("latex"),
                    "\\newpage".into(),
                )),
                1 => cut_blocks.push(Block::Para(vec![])),
                2 => {
                    cut_blocks.push(Block::raw_block(
                        weavon_ast::Format::new("latex"),
                        "\\newpage".into(),
                    ));
                    cut_blocks.push(Block::Para(vec![Inline::Str("After raw".into())]));
                }
                3 => cut_blocks.push(Block::Plain(vec![Inline::Str("".into())])),
                4 => cut_blocks.push(Block::div(
                    Attr::new("", vec!["box".into()], vec![]),
                    vec![Block::Para(vec![Inline::Str("In div".into())])],
                )),
                _ => cut_blocks.push(Block::Para(vec![
                    Inline::Str("Body ".into()),
                    Inline::Note(vec![Block::Para(vec![Inline::Str("Note".into())])]),
                ])),
            }
        }
        let cut_doc = Pandoc {
            blocks: cut_blocks,
            ..Default::default()
        };
        let opts = WriterOptions::default();
        let mut serial_ctx = Context::pure();
        let serial = crate::html::write(&cut_doc, &opts, &mut serial_ctx, Version::Html5).unwrap();
        let probe_ctx = Context::pure();
        let probe = Html::new(&opts, Version::Html5, &probe_ctx, 1);
        let limits = WorkerLimits::from_context(&probe_ctx);
        let width = Some(usize::try_from(opts.columns).unwrap_or(72));
        let mut tested_cuts = 0usize;
        for cut in 1..cut_doc.blocks.len() {
            if !is_safe_cut(&probe, &cut_doc.blocks[cut - 1], &cut_doc.blocks[cut]) {
                continue;
            }
            tested_cuts += 1;
            let slices = [&cut_doc.blocks[..cut], &cut_doc.blocks[cut..]];
            let mut counts = Vec::with_capacity(2);
            for slice in slices {
                counts.push(count_slice_state(&probe, slice));
            }
            let mut results = Vec::with_capacity(2);
            let mut start_notes = 0usize;
            let mut start_code = 0usize;
            for (idx, slice) in slices.into_iter().enumerate() {
                let mut worker = Html::new_with_limits(&opts, Version::Html5, limits.clone(), 1);
                worker.note_source = &cut_doc.blocks;
                let plan = SlicePlan {
                    start: if idx == 0 { 0 } else { cut },
                    end: if idx == 0 { cut } else { cut_doc.blocks.len() },
                    est_bytes: 4096,
                    open_levels: [0; 8],
                    open_len: 0,
                };
                results.push(Some(render_slice(
                    &mut worker,
                    slice,
                    plan,
                    width,
                    &limits,
                    start_notes,
                    start_code,
                )));
                start_notes += counts[idx].notes;
                start_code += counts[idx].code_blocks;
            }
            let mut par_ctx = Context::pure();
            let chunks = finish_parallel_chunks(
                results,
                counts,
                &cut_doc.blocks,
                &opts,
                &mut par_ctx,
                Version::Html5,
                width,
            )
            .unwrap()
            .expect("cut should join cleanly");
            assert_eq!(chunks.join("\n"), serial.as_str(), "mismatch at cut {cut}");
        }
        assert!(tested_cuts >= 4, "expected safe cut points to be exercised");

        let mut heading_raw_blocks = Vec::with_capacity(800);
        for i in 0..400 {
            heading_raw_blocks.push(Block::header(
                1,
                Attr::new(format!("a-{i}"), vec![], vec![]),
                vec![Inline::Str(format!("a {i}").into())],
            ));
            heading_raw_blocks.push(Block::raw_block(
                weavon_ast::Format::new("latex"),
                "\\newpage".into(),
            ));
        }
        let heading_raw_doc = Pandoc {
            blocks: heading_raw_blocks,
            ..Default::default()
        };
        let mut s_ctx = Context::pure();
        let serial_hr =
            crate::html::write(&heading_raw_doc, &opts, &mut s_ctx, Version::Html5).unwrap();
        let mut p_ctx = Context::pure();
        let chunks_hr = with_forced_live_sink(|| {
            write_chunks(&heading_raw_doc, &opts, &mut p_ctx, Version::Html5)
        })
        .unwrap();
        assert_eq!(chunks_hr.join("\n"), serial_hr.as_str());
        assert_eq!(chunks_hr.join("\n").lines().count(), 799);
    }

    #[test]
    fn parallel_html_respects_cancel_token_and_output_limit() {
        let mut blocks = Vec::new();
        for i in 0..250 {
            blocks.push(Block::Para(vec![
                Inline::Str(format!("Paragraph-{i}").into()),
                Inline::Space,
                Inline::Str("with".into()),
                Inline::Space,
                Inline::Str("repeated".into()),
                Inline::Space,
                Inline::Str("words".into()),
                Inline::Space,
                Inline::Str("for".into()),
                Inline::Space,
                Inline::Str("parallel".into()),
                Inline::Space,
                Inline::Str("cancellation".into()),
                Inline::Space,
                Inline::Str("testing.".into()),
            ]));
        }
        let doc = Pandoc {
            blocks,
            ..Default::default()
        };
        let opts = WriterOptions::default();

        let token = CancelToken::new();
        token.cancel();
        let mut ctx = Context::pure();
        ctx.set_cancel_token(Some(token));
        let err = with_forced_live_sink(|| {
            try_write_parallel_chunks(&doc, &opts, &mut ctx, Version::Html5)
        })
        .unwrap_err();
        assert!(matches!(&*err, Error::Cancelled), "got {err}");

        let mut lim_ctx = Context::pure();
        lim_ctx.limits.max_output_size = 500;
        let err = with_forced_live_sink(|| {
            try_write_parallel_chunks(&doc, &opts, &mut lim_ctx, Version::Html5)
        })
        .unwrap_err();
        assert!(err.to_string().contains("output limit"), "got {err}");
    }
}
