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

#[derive(Clone, Copy)]
struct SlicePlan {
    start: usize,
    end: usize,
    est_bytes: usize,
    open_levels: [i64; 8],
    open_len: usize,
    all_flat: bool,
}

#[derive(Clone, Copy, Default)]
struct SliceCounts {
    notes: usize,
    code_blocks: usize,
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

fn count_slice_state(writer: &Html<'_>, blocks: &[Block]) -> SliceCounts {
    let mut notes = 0usize;
    let mut code_blocks = 0usize;
    let ok = count_blocks(writer, blocks, false, 0, &mut notes, &mut code_blocks);
    SliceCounts {
        notes,
        code_blocks,
        ok,
    }
}

fn count_blocks(
    writer: &Html<'_>,
    blocks: &[Block],
    in_note: bool,
    depth: usize,
    notes: &mut usize,
    code_blocks: &mut usize,
) -> bool {
    if depth >= COUNT_MAX_DEPTH {
        return false;
    }
    for block in blocks {
        match block {
            Block::Para(xs) | Block::Plain(xs) => {
                if writer.block_present(block)
                    && !count_inlines(writer, xs, in_note, depth + 1, notes, code_blocks)
                {
                    return false;
                }
            }
            Block::Header(b) => {
                if !count_inlines(writer, &b.2, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Block::LineBlock(lines) => {
                for line in lines {
                    if !count_inlines(writer, line, in_note, depth + 1, notes, code_blocks) {
                        return false;
                    }
                }
            }
            Block::CodeBlock(b) => {
                *code_blocks += usize::from(b.0.id.is_empty());
            }
            Block::RawBlock(_) | Block::HorizontalRule => {}
            Block::BlockQuote(bs) => {
                if !count_blocks(writer, bs, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Block::Div(b) => {
                if !count_blocks(writer, &b.1, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Block::BulletList(items) => {
                for item in items {
                    if !count_blocks(writer, item, in_note, depth + 1, notes, code_blocks) {
                        return false;
                    }
                }
            }
            Block::OrderedList(b) => {
                for item in &b.1 {
                    if !count_blocks(writer, item, in_note, depth + 1, notes, code_blocks) {
                        return false;
                    }
                }
            }
            Block::DefinitionList(items) => {
                for (term, defs) in items {
                    if !count_inlines(writer, term, in_note, depth + 1, notes, code_blocks) {
                        return false;
                    }
                    for def in defs {
                        if !count_blocks(writer, def, in_note, depth + 1, notes, code_blocks) {
                            return false;
                        }
                    }
                }
            }
            Block::Figure(b) => {
                if !count_blocks(writer, &b.2, in_note, depth + 1, notes, code_blocks)
                    || !count_blocks(writer, &b.1.long, in_note, depth + 1, notes, code_blocks)
                {
                    return false;
                }
            }
            Block::Table(table) => {
                if !count_blocks(
                    writer,
                    &table.caption.long,
                    in_note,
                    depth + 1,
                    notes,
                    code_blocks,
                ) {
                    return false;
                }
                for row in &table.head.rows {
                    for cell in &row.cells {
                        if !count_blocks(
                            writer,
                            &cell.content,
                            in_note,
                            depth + 1,
                            notes,
                            code_blocks,
                        ) {
                            return false;
                        }
                    }
                }
                for body in &table.bodies {
                    for row in body.head.iter().chain(&body.body) {
                        for cell in &row.cells {
                            if !count_blocks(
                                writer,
                                &cell.content,
                                in_note,
                                depth + 1,
                                notes,
                                code_blocks,
                            ) {
                                return false;
                            }
                        }
                    }
                }
                for row in &table.foot.rows {
                    for cell in &row.cells {
                        if !count_blocks(
                            writer,
                            &cell.content,
                            in_note,
                            depth + 1,
                            notes,
                            code_blocks,
                        ) {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

fn count_inlines(
    writer: &Html<'_>,
    inlines: &[Inline],
    in_note: bool,
    depth: usize,
    notes: &mut usize,
    code_blocks: &mut usize,
) -> bool {
    if depth >= COUNT_MAX_DEPTH {
        return false;
    }
    for inline in inlines {
        match inline {
            Inline::Note(bs) => {
                if !in_note {
                    *notes += 1;
                }
                if !count_blocks(writer, bs, true, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Inline::Emph(xs)
            | Inline::Underline(xs)
            | Inline::Strong(xs)
            | Inline::Strikeout(xs)
            | Inline::Superscript(xs)
            | Inline::Subscript(xs)
            | Inline::SmallCaps(xs)
            | Inline::Quoted(_, xs) => {
                if !count_inlines(writer, xs, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Inline::Span(b) => {
                if !count_inlines(writer, &b.1, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Inline::Cite(b) => {
                if !count_inlines(writer, &b.1, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Inline::Link(b) => {
                if !count_inlines(writer, &b.1, in_note, depth + 1, notes, code_blocks) {
                    return false;
                }
            }
            Inline::Image(_)
            | Inline::Str(_)
            | Inline::Code(_)
            | Inline::Space
            | Inline::SoftBreak
            | Inline::LineBreak
            | Inline::Math(..)
            | Inline::RawInline(..) => {}
        }
    }
    true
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
    if total_weight < PARALLEL_MIN_WEIGHT {
        return None;
    }
    if !all_flat && probe.max_depth < 64 {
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
            let done = plans.len();
            next_target = total_weight.saturating_mul(done + 1) / desired;
        }
        if cur_flat && !is_flat_block(block) {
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
    let max_workers = cores.min(MOST_THREADS);
    let Some((plans, last_is_raw_or_div)) = plan_slices(&probe, blocks, max_workers) else {
        return Ok(None);
    };
    let needed_extra = plans.len() - 1;
    let slots: Vec<ThreadSlot> = (0..needed_extra)
        .map_while(|_| ThreadSlot::take(cores - 1))
        .collect();
    if slots.is_empty() {
        return Ok(None);
    }
    // If fewer slots were available than planned, re-plan for `slots.len() + 1` threads.
    let worker_total = slots.len() + 1;
    let (plans, last_is_raw_or_div) = if worker_total < plans.len() {
        match plan_slices(&probe, blocks, worker_total) {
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
    let limit = usize::try_from(context.limits.max_output_size).unwrap_or(usize::MAX);
    let max_depth = context.limits.max_nesting_depth;
    let max_table_cells = context.limits.max_table_cells;
    let deadline = context.deadline();
    let cancel = context.cancel_token().cloned();
    let prefer_ascii = options.prefer_ascii;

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
        while !st.1.is_some_and(|total| st.0 >= total) {
            st = gate_cv.wait(st).unwrap_or_else(PoisonError::into_inner);
        }
    };

    let make_stop =
        |cancel: Option<&CancelToken>, deadline: Option<Instant>| match (cancel, deadline) {
            (Some(token), Some(deadline)) => Some(Stop::flag_and_deadline(token.flag(), deadline)),
            (Some(token), None) => Some(Stop::flag(token.flag())),
            (None, Some(deadline)) => Some(Stop::at(deadline)),
            (None, None) => None,
        };

    let run_worker = |idx: usize| {
        let plan = plans[idx];
        let slice = &blocks[plan.start..plan.end];
        let mut worker = Html::new_with_limits(
            options,
            version,
            max_depth,
            max_table_cells,
            limit,
            deadline,
            cancel.clone(),
            1,
        );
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
            let c = *slot.lock().unwrap_or_else(PoisonError::into_inner);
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

        worker.flushed = start_notes;
        worker.code_blocks = start_code;
        worker.out = Sink::with_stop(width, limit, make_stop(cancel.as_ref(), deadline));
        worker.out.reserve(plan.est_bytes);

        let rendered = if plan.all_flat {
            worker.render_flat_sections_with_open(slice, 0, plan.open_levels, plan.open_len)
        } else {
            worker.section_blocks(slice, 0)
        };
        let outcome = match rendered {
            Ok(()) => {
                let out = std::mem::replace(&mut worker.out, Sink::recorder());
                let text = out.finish();
                match worker.check_deadline() {
                    Err(err) => {
                        abort.store(true, Relaxed);
                        Err(err)
                    }
                    Ok(()) => match text {
                        Some(mut html) => {
                            if prefer_ascii {
                                html = ascii_references(&html);
                            }
                            let actual_notes = worker.notes.len();
                            let actual_code_blocks = worker.code_blocks - start_code;
                            Ok(SliceResult {
                                html,
                                notes: worker.notes,
                                warnings: worker.warnings.take(),
                                actual_notes,
                                actual_code_blocks,
                            })
                        }
                        None => {
                            abort.store(true, Relaxed);
                            Err(
                                Error::App("The HTML output exceeds the output limit.".into_text())
                                    .into(),
                            )
                        }
                    },
                }
            }
            Err(err) => {
                abort.store(true, Relaxed);
                Err(err)
            }
        };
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

    let mut chunks = Vec::with_capacity(worker_total + 1);
    let mut all_notes: Vec<(usize, Tape)> = Vec::new();
    let mut all_warnings: Vec<LogMessage> = Vec::new();
    let mut total_bytes = 0usize;

    for (idx, slot) in results.into_iter().enumerate() {
        let Some(outcome) = slot.into_inner().unwrap_or_else(PoisonError::into_inner) else {
            return Ok(None);
        };
        let slice_res = outcome?;
        let expected = *counts[idx].lock().unwrap_or_else(PoisonError::into_inner);
        if slice_res.actual_notes != expected.notes
            || slice_res.actual_code_blocks != expected.code_blocks
        {
            return Ok(None);
        }
        all_warnings.extend(slice_res.warnings);
        all_notes.extend(slice_res.notes);
        if !slice_res.html.is_empty() {
            if !chunks.is_empty() {
                total_bytes = total_bytes.saturating_add(1);
            }
            total_bytes = total_bytes.saturating_add(slice_res.html.len());
            chunks.push(slice_res.html);
        }
    }

    if !all_notes.is_empty() {
        let mut end_writer = Html::new(options, version, context, 1);
        end_writer.note_source = blocks;
        end_writer.notes = all_notes;
        end_writer.out = Sink::with_stop(width, limit, context.layout_stop());
        end_writer.end_notes(ReferenceLocation::EndOfDocument, &[])?;
        let end_out = std::mem::replace(&mut end_writer.out, Sink::recorder());
        let end_text = end_out.finish();
        context.check_deadline()?;
        let Some(mut end_html) = end_text else {
            return Err(Error::App("The HTML output exceeds the output limit.".into_text()).into());
        };
        if prefer_ascii {
            end_html = ascii_references(&end_html);
        }
        // `end_notes` emits a leading `\n` before `<section ...>`; strip that single
        // leading `\n` when joining as a separate chunk after non-empty body chunks,
        // or keep exact length accounting against `limit`.
        let end_body = if !chunks.is_empty() {
            if let Some(stripped) = end_html.strip_prefix('\n') {
                total_bytes = total_bytes.saturating_add(1 + stripped.len());
                stripped.to_owned()
            } else {
                total_bytes = total_bytes.saturating_add(1 + end_html.len());
                end_html
            }
        } else {
            let trimmed = end_html.strip_prefix('\n').unwrap_or(&end_html);
            total_bytes = total_bytes.saturating_add(trimmed.len());
            trimmed.to_owned()
        };
        if !end_body.is_empty() {
            chunks.push(end_body);
        }
        all_warnings.extend(end_writer.warnings.take());
    }

    if total_bytes > limit {
        return Err(Error::App("The HTML output exceeds the output limit.".into_text()).into());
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

    for warning in all_warnings {
        context.report(warning);
    }

    Ok(Some(chunks))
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
                blocks.push(Block::div(
                    Attr::new(format!("box-{i}"), vec!["callout".into()], vec![]),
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

            // Serial via recorder
            let mut serial_ctx = Context::pure();
            let serial = crate::html::write(&doc, &opts, &mut serial_ctx, Version::Html5).unwrap();

            // Parallel via forced live sink + chunks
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
