use std::num::NonZeroUsize;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Condvar, Mutex, PoisonError};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::parallel::ThreadSlot;
use weavon_core::{
    CancelToken, Context, Error, LogMessage, ObfuscationMethod, ReferenceLocation, WrapOption,
    WriterOptions,
};
use weavon_layout::{Sink, Stop, Tape};

use super::*;

mod count;
use count::count_slice_state;

const PARALLEL_MIN_BLOCKS: usize = 96;
const PARALLEL_MIN_WEIGHT: usize = 2_048;
const WORK_PER_THREAD: usize = 1_500;
const MOST_THREADS: usize = 8;
const COUNT_MAX_DEPTH: usize = 128;
const STACK: usize = if cfg!(debug_assertions) {
    8 << 20
} else {
    2 << 20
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

#[derive(Clone, Copy)]
struct SlicePlan {
    start: usize,
    end: usize,
    est_bytes: usize,
    open_levels: [i64; 8],
    open_len: usize,
    all_flat: bool,
}

#[derive(Default)]
struct SliceCounts {
    notes: usize,
    code_blocks: usize,
    taken_note_ids: Vec<Text>,
    ok: bool,
}

struct SliceResult {
    html: String,
    notes: Vec<(usize, Tape)>,
    warnings: Vec<LogMessage>,
    actual_notes: usize,
    actual_code_blocks: usize,
}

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
            t.bodies
                .iter()
                .map(|b| b.body.len())
                .sum::<usize>()
                .saturating_mul(24)
                + 32
        }
        Block::Figure(b) => b.2.len() * 16 + 16,
        Block::RawBlock(b) => b.1.len() / 32 + 4,
        Block::LineBlock(ls) => ls.len() * 8 + 4,
        Block::HorizontalRule => 2,
    }
}

fn is_flat_block(block: &Block) -> bool {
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

fn is_safe_cut_predecessor(writer: &Html<'_>, block: &Block) -> bool {
    !matches!(block, Block::RawBlock(_) | Block::Div(_)) && writer.block_present(block)
}

fn plan_slices(
    probe: &Html<'_>,
    blocks: &[Block],
    max_workers: usize,
) -> Option<(Vec<SlicePlan>, bool)> {
    let flat_eligible = probe.html5() && probe.options.identifier_prefix.is_empty();
    let mut all_flat = flat_eligible;
    let mut weights = Vec::with_capacity(blocks.len());
    let mut total_weight = 0usize;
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
        total_weight = total_weight.saturating_add(w);
        weights.push(w);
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
    let mut cur_flat = flat_eligible;
    let mut cur_weight = 0usize;
    let mut acc_weight = 0usize;
    let mut next_target = total_weight / desired;

    for (idx, block) in blocks.iter().enumerate() {
        if plans.len() + 1 < desired
            && idx > cur_start
            && acc_weight >= next_target
            && is_safe_cut_predecessor(probe, &blocks[idx - 1])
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
            cur_flat = flat_eligible;
            cur_weight = 0;
            next_target = total_weight * (plans.len() + 1) / desired;
        }
        if cur_flat && !is_flat_block(block) {
            cur_flat = false;
        }
        if let Block::Header(b) = block {
            if let Some(level) = probe.section_level(block) {
                while open_len > 0 && open_levels[open_len - 1] >= level {
                    open_len -= 1;
                }
                if open_len < open_levels.len() {
                    open_levels[open_len] = level;
                    open_len += 1;
                }
            } else if heading_tag(b.0).is_some() {
                open_len = 0;
            }
        }
        let w = weights[idx];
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
    let last_is_raw_or_div = matches!(blocks.last(), Some(Block::RawBlock(_) | Block::Div(_)));
    Some((plans, last_is_raw_or_div))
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
    let out = std::mem::replace(&mut worker.out, Sink::recorder());
    let text = out.finish();
    worker.check_deadline()?;
    let Some(mut html) = text else {
        return Err(Error::App("The HTML output exceeds the output limit.".into_text()).into());
    };
    if worker.options.prefer_ascii {
        html = ascii_references(&html);
    }
    let actual_notes = worker.notes.len();
    let actual_code_blocks = worker.code_blocks - start_code;
    Ok(SliceResult {
        html,
        notes: std::mem::take(&mut worker.notes),
        warnings: worker.warnings.take(),
        actual_notes,
        actual_code_blocks,
    })
}

#[cfg(not(target_arch = "wasm32"))]
struct CollectedSlices {
    chunks: Vec<String>,
    notes: Vec<(usize, Tape)>,
    warnings: Vec<LogMessage>,
    taken_note_ids: Vec<Text>,
    total_bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
fn collect_slice_results(
    results: Vec<Mutex<Option<Result<SliceResult>>>>,
    counts: Vec<Mutex<SliceCounts>>,
) -> Result<Option<CollectedSlices>> {
    let mut chunks = Vec::with_capacity(results.len() + 1);
    let mut notes = Vec::new();
    let mut warnings = Vec::new();
    let mut taken_note_ids = Vec::new();
    let mut total_bytes = 0usize;

    for (slot, count_slot) in results.into_iter().zip(counts) {
        let Some(outcome) = slot.into_inner().unwrap_or_else(PoisonError::into_inner) else {
            return Ok(None);
        };
        let slice_res = outcome?;
        let expected = count_slot
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        if slice_res.actual_notes != expected.notes
            || slice_res.actual_code_blocks != expected.code_blocks
        {
            return Ok(None);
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
    Ok(Some(CollectedSlices {
        chunks,
        notes,
        warnings,
        taken_note_ids,
        total_bytes,
    }))
}

#[cfg(not(target_arch = "wasm32"))]
fn append_parallel_end_notes(
    collected: &mut CollectedSlices,
    blocks: &[Block],
    options: &WriterOptions,
    context: &mut Context,
    version: Version,
    width: Option<usize>,
    limit: usize,
) -> Result<()> {
    if collected.notes.is_empty() {
        return Ok(());
    }
    let mut end_writer = Html::new(options, version, context, 1);
    end_writer.note_source = blocks;
    if end_writer.native {
        end_writer.taken_note_ids = Some(std::mem::take(&mut collected.taken_note_ids));
    }
    end_writer.notes = std::mem::take(&mut collected.notes);
    end_writer.out = Sink::with_stop(width, limit, context.layout_stop());
    end_writer.end_notes(ReferenceLocation::EndOfDocument, &[])?;
    let end_out = std::mem::replace(&mut end_writer.out, Sink::recorder());
    let end_text = end_out.finish();
    context.check_deadline()?;
    let Some(mut end_html) = end_text else {
        return Err(Error::App("The HTML output exceeds the output limit.".into_text()).into());
    };
    if options.prefer_ascii {
        end_html = ascii_references(&end_html);
    }
    let end_body = if !collected.chunks.is_empty() {
        if let Some(stripped) = end_html.strip_prefix('\n') {
            collected.total_bytes = collected.total_bytes.saturating_add(1 + stripped.len());
            stripped.to_owned()
        } else {
            collected.total_bytes = collected.total_bytes.saturating_add(1 + end_html.len());
            end_html
        }
    } else {
        let trimmed = end_html.strip_prefix('\n').unwrap_or(&end_html);
        collected.total_bytes = collected.total_bytes.saturating_add(trimmed.len());
        trimmed.to_owned()
    };
    if !end_body.is_empty() {
        collected.chunks.push(end_body);
    }
    collected.warnings.extend(end_writer.warnings.take());
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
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
    let slots: Vec<ThreadSlot> = (0..plans.len() - 1)
        .map_while(|_| ThreadSlot::take(cores - 1))
        .collect();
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
    let limits = WorkerLimits::from_context(context);

    let counts: Vec<Mutex<SliceCounts>> = (0..worker_total)
        .map(|_| Mutex::new(SliceCounts::default()))
        .collect();
    let results: Vec<Mutex<Option<Result<SliceResult>>>> =
        (0..worker_total).map(|_| Mutex::new(None)).collect();
    let abort = AtomicBool::new(false);
    let fallback_serial = AtomicBool::new(false);
    let gate_state = Mutex::new((0usize, None::<usize>));
    let gate_cv = Condvar::new();

    let wait_phase = || {
        let mut st = gate_state.lock().unwrap_or_else(PoisonError::into_inner);
        st.0 += 1;
        if st.1.is_some_and(|total| st.0 >= total) {
            gate_cv.notify_all();
        }
        while st.1.is_none_or(|total| st.0 < total) {
            st = gate_cv.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
    };

    let run_worker = |idx: usize| {
        let plan = plans[idx];
        let slice = &blocks[plan.start..plan.end];
        let mut worker = Html::new_with_limits(options, version, limits.clone(), 1);
        worker.note_source = blocks;

        let local_counts = count_slice_state(&worker, slice);
        if !local_counts.ok {
            fallback_serial.store(true, Relaxed);
        }
        *counts[idx].lock().unwrap_or_else(PoisonError::into_inner) = local_counts;

        wait_phase();

        if fallback_serial.load(Relaxed) || abort.load(Relaxed) {
            return;
        }
        let mut start_notes = 0usize;
        let mut start_code = 0usize;
        let mut total_notes = 0usize;
        for (k, slot) in counts.iter().enumerate() {
            let c = slot.lock().unwrap_or_else(PoisonError::into_inner);
            if k < idx {
                start_notes += c.notes;
                start_code += c.code_blocks;
            }
            total_notes += c.notes;
        }
        if last_is_raw_or_div && total_notes > 0 {
            fallback_serial.store(true, Relaxed);
            return;
        }

        let outcome = render_slice(
            &mut worker,
            slice,
            plan,
            width,
            &limits,
            start_notes,
            start_code,
        );
        if outcome.is_err() {
            abort.store(true, Relaxed);
        }
        *results[idx].lock().unwrap_or_else(PoisonError::into_inner) = Some(outcome);
    };

    let spawn_failed = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let mut spawned = 0usize;
        for idx in 1..worker_total {
            let builder = std::thread::Builder::new().stack_size(STACK);
            if builder.spawn_scoped(scope, move || run_worker(idx)).is_ok() {
                spawned += 1;
            } else {
                spawn_failed.store(true, Relaxed);
                fallback_serial.store(true, Relaxed);
                break;
            }
        }
        {
            let mut st = gate_state.lock().unwrap_or_else(PoisonError::into_inner);
            st.1 = Some(spawned + 1);
            if st.0 > spawned {
                gate_cv.notify_all();
            }
        }
        if spawned + 1 == worker_total {
            run_worker(0);
        } else {
            wait_phase();
        }
    });
    drop(slots);

    if spawn_failed.load(Relaxed) || fallback_serial.load(Relaxed) {
        context.check_deadline()?;
        return Ok(None);
    }
    context.check_deadline()?;

    let Some(mut collected) = collect_slice_results(results, counts)? else {
        return Ok(None);
    };
    append_parallel_end_notes(
        &mut collected,
        blocks,
        options,
        context,
        version,
        width,
        limits.max_output_size,
    )?;
    if collected.total_bytes > limits.max_output_size {
        return Err(Error::App("The HTML output exceeds the output limit.".into_text()).into());
    }
    while let Some(last) = collected.chunks.last_mut() {
        let trimmed = last.trim_end_matches('\n').len();
        last.truncate(trimmed);
        if last.is_empty() {
            collected.chunks.pop();
        } else {
            break;
        }
    }
    for warning in collected.warnings {
        context.report(warning);
    }
    Ok(Some(collected.chunks))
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
