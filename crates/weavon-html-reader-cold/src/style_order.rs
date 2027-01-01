//! Cold source-order recording for HTML `<style>` collection across reordered
//! figures, `tfoot`-before-`tbody` tables, and surviving endnotes.

use weavon_ast::{Block, SortCold as _, Text};
use weavon_core::shared::css_media::{
    AstVisit, HtmlStyleCollector, push_blocks, push_common_block, push_figure_runs,
    push_table_children,
};
use weavon_core::{
    HtmlStyleEntry, HtmlStyleFingerprint, HtmlStyleOrder, fingerprint_block, fingerprint_blocks,
};

pub struct NoteStyleData {
    pub start_pos: usize,
    pub before_block: usize,
    pub inert: bool,
    pub head_style_slot: usize,
    pub ref_count: u32,
    pub styles: Vec<HtmlStyleEntry>,
    pub styles_truncated: bool,
    pub reordered_figures: Vec<(usize, Text)>,
    pub reordered_tables: Vec<usize>,
    pub fingerprint: Option<HtmlStyleFingerprint>,
    pub container_orders: Vec<HtmlStyleEntry>,
}

#[cold]
#[inline(never)]
pub fn new_note_style(
    start_pos: usize,
    before_block: usize,
    inert: bool,
    head_style_slot: usize,
    head_styles: HtmlStyleCollector,
    reordered_figures: Vec<(usize, Text)>,
    reordered_tables: Vec<usize>,
) -> Box<NoteStyleData> {
    let (styles, styles_truncated) = head_styles.finish();
    Box::new(NoteStyleData {
        start_pos,
        before_block,
        inert,
        head_style_slot,
        ref_count: 0,
        styles,
        styles_truncated,
        reordered_figures,
        reordered_tables,
        fingerprint: None,
        container_orders: Vec::new(),
    })
}

#[cold]
#[inline(never)]
pub fn push_surviving_note(out: &mut Vec<NoteStyleData>, style: Option<Box<NoteStyleData>>) {
    if let Some(style) = style
        && style.ref_count > 0
    {
        out.push(*style);
    }
}

#[cold]
#[inline(never)]
pub fn capture_note_order(style: &mut NoteStyleData, content: &[Block]) {
    style.fingerprint = Some(fingerprint_blocks(content));
    let figs = std::mem::take(&mut style.reordered_figures);
    let tbls = std::mem::take(&mut style.reordered_tables);
    let has_figs = !figs.is_empty();
    let has_tbls = !tbls.is_empty();
    if has_figs || has_tbls {
        collect_container_orders(
            content,
            Some(style.before_block),
            figs,
            tbls,
            has_figs,
            has_tbls,
            &mut style.container_orders,
        );
    }
}

#[cold]
#[inline(never)]
fn collect_container_orders(
    blocks: &[Block],
    fixed_before_block: Option<usize>,
    mut reordered_figures: Vec<(usize, Text)>,
    mut reordered_tables: Vec<usize>,
    record_all_figures: bool,
    record_all_tables: bool,
    out: &mut Vec<HtmlStyleEntry>,
) {
    reordered_figures.sort_cold_by_key(|&(ord, _)| ord);
    reordered_tables.sort_cold();
    let mut fig_ord = 0usize;
    let mut fig_idx = 0usize;
    let mut tbl_ord = 0usize;
    let mut tbl_idx = 0usize;
    let mut stack: Vec<AstVisit<'_>> = Vec::new();
    for (top_idx, top_block) in blocks.iter().enumerate() {
        let before_block = fixed_before_block.unwrap_or(top_idx);
        stack.push(AstVisit::Block(top_block));
        while let Some(node) = stack.pop() {
            let AstVisit::Block(block) = node else {
                continue;
            };
            match block {
                Block::Figure(f) => {
                    let ord = fig_ord;
                    fig_ord += 1;
                    let runs = if reordered_figures
                        .get(fig_idx)
                        .is_some_and(|&(target, _)| target == ord)
                    {
                        let r = std::mem::take(&mut reordered_figures[fig_idx].1);
                        fig_idx += 1;
                        r
                    } else {
                        Text::default()
                    };
                    if !runs.is_empty() {
                        push_figure_runs(&mut stack, &f.1, &f.2, &runs, false);
                    } else {
                        push_blocks(&mut stack, &f.2);
                        push_blocks(&mut stack, &f.1.long);
                    }
                    if record_all_figures {
                        let fp = fingerprint_block(block);
                        if fp.has_style_or_template {
                            out.push(HtmlStyleEntry::order(
                                before_block,
                                HtmlStyleOrder {
                                    exact_hash: fp.exact_hash,
                                    shape_hash: fp.shape_hash,
                                    refs: 0,
                                    kind: HtmlStyleOrder::FIGURE,
                                },
                                runs,
                            ));
                        }
                    }
                }
                Block::Table(t) => {
                    let ord = tbl_ord;
                    tbl_ord += 1;
                    let foot_first = reordered_tables.get(tbl_idx) == Some(&ord);
                    if foot_first {
                        tbl_idx += 1;
                    }
                    if record_all_tables {
                        let fp = fingerprint_block(block);
                        if fp.has_style_or_template {
                            out.push(HtmlStyleEntry::order(
                                before_block,
                                HtmlStyleOrder {
                                    exact_hash: fp.exact_hash,
                                    shape_hash: fp.shape_hash,
                                    refs: 0,
                                    kind: if foot_first {
                                        HtmlStyleOrder::TABLE_FOOT_FIRST
                                    } else {
                                        HtmlStyleOrder::TABLE
                                    },
                                },
                                Text::default(),
                            ));
                        }
                    }
                    push_table_children(&mut stack, t, foot_first, false);
                }
                _ => push_common_block(&mut stack, block, false),
            }
        }
    }
}

#[cold]
#[inline(never)]
pub fn finalize_html_styles(
    blocks: &[Block],
    head_styles: HtmlStyleCollector,
    mut surviving_notes: Vec<NoteStyleData>,
    reordered_figures: Vec<(usize, Text)>,
    reordered_tables: Vec<usize>,
    raw_html: bool,
) -> (Vec<HtmlStyleEntry>, bool) {
    surviving_notes.sort_cold_by_key(|note| note.start_pos);
    if !raw_html {
        let has_note_styles = surviving_notes
            .iter()
            .any(|note| !note.styles.is_empty() || note.styles_truncated);
        if !has_note_styles {
            return head_styles.finish();
        }
        let (base_styles, base_truncated) = head_styles.finish();
        let mut merged = HtmlStyleCollector::with_truncated(base_truncated);
        let mut base_idx = 0usize;
        for note in surviving_notes {
            while base_idx < note.head_style_slot && base_idx < base_styles.len() {
                merged.push_entry(&base_styles[base_idx], 0);
                base_idx += 1;
            }
            merged.push(note.styles, note.styles_truncated, 0);
        }
        for entry in base_styles.get(base_idx..).unwrap_or(&[]) {
            merged.push_entry(entry, 0);
        }
        return merged.finish();
    }
    let (base_styles, base_truncated) = head_styles.finish();
    if surviving_notes.is_empty() && reordered_figures.is_empty() && reordered_tables.is_empty() {
        return (base_styles, base_truncated);
    }
    let mut has_fig_orders = !reordered_figures.is_empty();
    let mut has_tbl_orders = !reordered_tables.is_empty();
    let mut out = Vec::with_capacity(
        base_styles.len()
            + surviving_notes.len()
            + reordered_figures.len()
            + reordered_tables.len(),
    );
    let mut base_iter = base_styles.into_iter();
    let mut base_idx = 0usize;
    for note in surviving_notes {
        while base_idx < note.head_style_slot {
            if let Some(entry) = base_iter.next() {
                out.push(entry);
            }
            base_idx += 1;
        }
        if let Some(fp) = note.fingerprint
            && fp.has_style_or_template
        {
            out.push(HtmlStyleEntry::order(
                note.before_block,
                HtmlStyleOrder {
                    exact_hash: fp.exact_hash,
                    shape_hash: fp.shape_hash,
                    refs: note.ref_count,
                    kind: if note.inert {
                        HtmlStyleOrder::ENDNOTE_INERT
                    } else {
                        HtmlStyleOrder::ENDNOTE
                    },
                },
                Text::default(),
            ));
        }
        for entry in note.container_orders {
            match entry.order.kind {
                HtmlStyleOrder::FIGURE => has_fig_orders = true,
                HtmlStyleOrder::TABLE | HtmlStyleOrder::TABLE_FOOT_FIRST => has_tbl_orders = true,
                _ => {}
            }
            out.push(entry);
        }
    }
    out.extend(base_iter);
    if has_fig_orders || has_tbl_orders {
        collect_container_orders(
            blocks,
            None,
            reordered_figures,
            reordered_tables,
            has_fig_orders,
            has_tbl_orders,
            &mut out,
        );
    }
    (out, base_truncated)
}
