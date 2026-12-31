#[cfg(not(target_arch = "wasm32"))]
use std::num::NonZeroUsize;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Condvar, Mutex, PoisonError};

use weavon_ast::{Block, Inline, Pandoc};
#[cfg(not(target_arch = "wasm32"))]
use weavon_core::parallel::ThreadSlot;
use weavon_core::{CancelToken, Context, WriterOptions};
#[cfg(not(target_arch = "wasm32"))]
use weavon_core::{Error, LogMessage, ObfuscationMethod, ReferenceLocation, WrapOption};
use weavon_layout::Sink;
#[cfg(not(target_arch = "wasm32"))]
use weavon_layout::{Stop, Tape};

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
    pub(crate) deadline: Option<Instant>,
    pub(crate) cancel: Option<CancelToken>,
}

impl WorkerLimits {
    pub(crate) fn from_context(context: &Context) -> Self {
        Self {
            max_depth: context.limits.max_nesting_depth,
            max_table_cells: context.limits.max_table_cells,
            max_output_size: usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX),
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
#[derive(Clone, Copy)]
struct SlicePlan {
    start: usize,
    end: usize,
    est_bytes: usize,
    open_levels: [i64; 8],
    open_len: usize,
    all_flat: bool,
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
    notes: Vec<(usize, Tape)>,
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
fn plan_slices(
    probe: &Html<'_>,
    blocks: &[Block],
    max_workers: usize,
) -> Option<(Vec<SlicePlan>, bool)> {
    let flat_eligible = probe.html5() && probe.options.identifier_prefix.is_empty();
    let mut all_flat = flat_eligible;
    let mut total_weight = 0usize;
    let mut weights = Vec::with_capacity(blocks.len());
    for block in blocks {
        if let Block::Header(b) = block
            && b.1
                .attributes
                .iter()
                .any(|(key, value)| is_section_key(key, value))
        {
            return None;
        }
        if all_flat && !is_flat_block(block) {
            all_flat = false;
        }
        let w = block_weight(block);
        weights.push(u32::try_from(w).unwrap_or(u32::MAX));
        total_weight = total_weight.saturating_add(w);
    }
    if total_weight < PARALLEL_MIN_WEIGHT || (!all_flat && probe.max_depth < 64) {
        return None;
    }
    let desired = (total_weight / WORK_PER_THREAD).clamp(1, max_workers);
    if desired <= 1 {
        return None;
    }

    let mut plans = Vec::with_capacity(desired);
    let mut open_levels = [0i64; 8];
    let mut open_len = 0usize;
    let mut cur_start = 0usize;
    let mut cur_open_levels = open_levels;
    let mut cur_open_len = open_len;
    let mut cur_flat = all_flat || flat_eligible;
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
                all_flat: cur_flat,
            });
            cur_start = idx;
            cur_open_levels = open_levels;
            cur_open_len = open_len;
            cur_flat = all_flat || flat_eligible;
            cur_weight = 0;
            next_target = total_weight * (plans.len() + 1) / desired;
        }
        if !all_flat && cur_flat && !is_flat_block(block) {
            cur_flat = false;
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
            all_flat: cur_flat,
        });
    }
    if plans.len() <= 1 {
        return None;
    }
    let last_may_be_empty = blocks
        .last()
        .is_some_and(|block| !is_safe_cut_block(probe, block));
    Some((plans, last_may_be_empty))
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

    if plan.all_flat {
        worker.render_flat_sections_with_open(slice, 0, plan.open_levels, plan.open_len)?;
    } else {
        worker.section_blocks(slice, 0)?;
    }
    let html = finish_slice_html(worker)?;
    let actual_code_blocks = worker.code_blocks - start_code;
    Ok(SliceResult {
        html,
        notes: std::mem::take(&mut worker.notes),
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
    let mut total_notes = 0usize;
    for c in &counts {
        total_notes += c.notes;
    }
    let mut chunks = Vec::with_capacity(results.len() + 1);
    let mut notes = Vec::with_capacity(total_notes);
    let mut warnings = Vec::new();
    let mut taken_note_ids = Vec::new();
    let mut total_bytes = 0usize;
    let mut mismatch = results.len() != counts.len();

    for (slot, expected) in results.into_iter().zip(counts) {
        let slice_res = match slot {
            Some(Ok(res)) => res,
            Some(Err(err)) => return Err(err),
            None => {
                mismatch = true;
                continue;
            }
        };
        if mismatch
            || slice_res.notes.len() != expected.notes
            || slice_res.actual_code_blocks != expected.code_blocks
        {
            mismatch = true;
            continue;
        }
        taken_note_ids.extend(expected.taken_note_ids);
        warnings.extend(slice_res.warnings);
        notes.extend(slice_res.notes);
        if !slice_res.html.is_empty() {
            if !chunks.is_empty() {
                total_bytes = total_bytes.saturating_add(1);
            }
            total_bytes = total_bytes.saturating_add(slice_res.html.len());
            chunks.push(slice_res.html);
        }
    }
    if mismatch {
        return Ok(None);
    }
    if !notes.is_empty() {
        let mut end_writer = Html::new(options, version, context, 1);
        end_writer.note_source = blocks;
        if end_writer.native {
            end_writer.taken_note_ids = Some(taken_note_ids);
        }
        let note_count = notes.len();
        end_writer.notes = notes;
        end_writer.out = Sink::with_stop(width, limit, context.layout_stop());
        end_writer.out.reserve(note_count.saturating_mul(128));
        end_writer.footnote_section(ReferenceLocation::EndOfDocument, &[])?;
        let end_html = finish_slice_html(&mut end_writer)?;
        if !end_html.is_empty() {
            let sep = usize::from(!chunks.is_empty());
            total_bytes = total_bytes.saturating_add(sep + end_html.len());
            chunks.push(end_html);
        }
        warnings.extend(end_writer.warnings.take());
    }
    if total_bytes > limit {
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
struct GateState {
    counts: Vec<SliceCounts>,
    arrived: usize,
    total: Option<usize>,
}

#[cfg(not(target_arch = "wasm32"))]
struct PhaseGate {
    state: Mutex<GateState>,
    cv: Condvar,
}

#[cfg(not(target_arch = "wasm32"))]
impl PhaseGate {
    #[inline(never)]
    fn arrive_or_abort(&self, total: usize) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.total = Some(total);
        st.arrived += 1;
        if st.arrived >= total {
            self.cv.notify_all();
        }
        while st.arrived < total {
            st = self.cv.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
    }

    #[inline(never)]
    fn set_total(&self, total: usize) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.total = Some(total);
        if st.arrived >= total {
            self.cv.notify_all();
        }
    }
}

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
    gate: PhaseGate,
}

#[cfg(not(target_arch = "wasm32"))]
impl ParallelJob<'_> {
    #[inline(never)]
    fn run_worker(&self, idx: usize, out_slot: &mut Option<Result<SliceResult>>) {
        let plan = self.plans[idx];
        let slice = &self.blocks[plan.start..plan.end];
        let mut worker = Html::new_with_limits(self.options, self.version, self.limits.clone(), 1);
        worker.note_source = self.blocks;

        let local_counts = count_slice_state(&worker, slice);
        if !local_counts.ok {
            self.fallback_serial.store(true, Relaxed);
        }

        let skip_wait = idx == 0 && !self.last_is_raw_or_div;
        let (start_notes, start_code) = {
            let mut st = self
                .gate
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            st.counts[idx] = local_counts;
            st.arrived += 1;
            if st.total.is_some_and(|total| st.arrived >= total) {
                self.gate.cv.notify_all();
            }
            if !skip_wait {
                while st.total.is_none_or(|total| st.arrived < total) {
                    st = self
                        .gate
                        .cv
                        .wait(st)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            }
            if self.fallback_serial.load(Relaxed) || self.abort.load(Relaxed) {
                return;
            }
            if skip_wait {
                (0, 0)
            } else {
                let mut sn = 0usize;
                let mut sc = 0usize;
                let mut tn = 0usize;
                for (k, c) in st.counts.iter().enumerate() {
                    if k < idx {
                        sn += c.notes;
                        sc += c.code_blocks;
                    }
                    tn += c.notes;
                }
                if self.last_is_raw_or_div && tn > 0 {
                    self.fallback_serial.store(true, Relaxed);
                    return;
                }
                (sn, sc)
            }
        };

        let outcome = render_slice(
            &mut worker,
            slice,
            plan,
            self.width,
            &self.limits,
            start_notes,
            start_code,
        );
        if outcome.is_err() {
            self.abort.store(true, Relaxed);
        }
        *out_slot = Some(outcome);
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
    let Some((plans, last_is_raw_or_div)) = plan_slices(&probe, blocks, cores.min(MOST_THREADS))
    else {
        return Ok(None);
    };
    let mut slots = Vec::with_capacity(plans.len() - 1);
    while slots.len() + 1 < plans.len() {
        let Some(slot) = ThreadSlot::take(cores - 1) else {
            break;
        };
        slots.push(slot);
    }
    if slots.is_empty() {
        return Ok(None);
    }
    let (plans, last_is_raw_or_div) = if slots.len() + 1 < plans.len() {
        match plan_slices(&probe, blocks, slots.len() + 1) {
            Some(re_planned) => re_planned,
            None => return Ok(None),
        }
    } else {
        (plans, last_is_raw_or_div)
    };
    let worker_total = plans.len();
    let width = match options.wrap_text {
        WrapOption::WrapAuto => usize::try_from(options.columns).ok(),
        WrapOption::WrapNone | WrapOption::WrapPreserve => None,
    };
    let mut counts = Vec::with_capacity(worker_total);
    let mut results = Vec::with_capacity(worker_total);
    for _ in 0..worker_total {
        counts.push(SliceCounts::default());
        results.push(None);
    }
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
        gate: PhaseGate {
            state: Mutex::new(GateState {
                counts,
                arrived: 0,
                total: None,
            }),
            cv: Condvar::new(),
        },
    };

    let spawn_failed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let (first_res, rest_res) = results.split_at_mut(1);
        let mut spawned = 0usize;
        for (offset, res_slot) in rest_res.iter_mut().enumerate() {
            let idx = offset + 1;
            let job = &job;
            let builder = std::thread::Builder::new().stack_size(STACK);
            if builder
                .spawn_scoped(scope, move || job.run_worker(idx, res_slot))
                .is_ok()
            {
                spawned += 1;
            } else {
                spawn_failed.store(true, Relaxed);
                job.fallback_serial.store(true, Relaxed);
                break;
            }
        }
        if spawned + 1 == worker_total {
            job.gate.set_total(worker_total);
            job.run_worker(0, &mut first_res[0]);
        } else {
            job.gate.arrive_or_abort(spawned + 1);
        }
    });
    drop(slots);

    if spawn_failed.load(Relaxed) || job.fallback_serial.load(Relaxed) {
        context.check_deadline()?;
        return Ok(None);
    }
    context.check_deadline()?;

    let counts = job
        .gate
        .state
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .counts;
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
                    all_flat: false,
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
