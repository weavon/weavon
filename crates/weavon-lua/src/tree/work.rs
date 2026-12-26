use std::collections::HashMap;

use super::{SBlock, SBlockKind, SInline, SInlineKind, SMetaValue, SPandoc, STable};

type WorkMemo = HashMap<usize, (usize, usize)>;

enum Frame<'a> {
    VisitBlock(&'a SBlock),
    FinishBlock(&'a SBlock),
    VisitInline(&'a SInline),
    FinishInline(&'a SInline),
}

pub(super) fn write_work_estimate(doc: &SPandoc) -> (usize, usize) {
    let mut block_memo: WorkMemo = HashMap::new();
    let mut inline_memo: WorkMemo = HashMap::new();
    let mut stack: Vec<Frame<'_>> = Vec::new();

    for block in &doc.data().blocks {
        stack.push(Frame::VisitBlock(block));
    }
    push_meta_frames(&doc.data().meta.0, &mut stack);

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::VisitBlock(block) => {
                if block_memo.contains_key(&block.ptr_id()) {
                    continue;
                }
                stack.push(Frame::FinishBlock(block));
                push_block_children(&mut stack, block);
            }
            Frame::FinishBlock(block) => {
                if block_memo.contains_key(&block.ptr_id()) {
                    continue;
                }
                let result = finish_block(block, &block_memo, &inline_memo);
                block_memo.insert(block.ptr_id(), result);
            }
            Frame::VisitInline(inline) => {
                if inline_memo.contains_key(&inline.ptr_id()) {
                    continue;
                }
                stack.push(Frame::FinishInline(inline));
                push_inline_children(&mut stack, inline);
            }
            Frame::FinishInline(inline) => {
                if inline_memo.contains_key(&inline.ptr_id()) {
                    continue;
                }
                let result = finish_inline(inline, &block_memo, &inline_memo);
                inline_memo.insert(inline.ptr_id(), result);
            }
        }
    }

    sum_root_work(doc, &block_memo, &inline_memo)
}

fn push_meta_frames<'a>(meta: &'a weavon_ast::OrderedMap<SMetaValue>, stack: &mut Vec<Frame<'a>>) {
    let mut meta_stack: Vec<&'a SMetaValue> = meta.values().collect();
    while let Some(mv) = meta_stack.pop() {
        match mv {
            SMetaValue::MetaMap(m) => meta_stack.extend(m.values()),
            SMetaValue::MetaList(list) => meta_stack.extend(list.iter()),
            SMetaValue::MetaBlocks(bs) => {
                for b in bs {
                    stack.push(Frame::VisitBlock(b));
                }
            }
            SMetaValue::MetaInlines(is) => {
                for i in is {
                    stack.push(Frame::VisitInline(i));
                }
            }
            SMetaValue::MetaBool(_) | SMetaValue::MetaString(_) => {}
        }
    }
}

fn push_table_blocks<'a>(stack: &mut Vec<Frame<'a>>, table: &'a STable) {
    for b in &table.caption.data().long {
        stack.push(Frame::VisitBlock(b));
    }
    if let Some(short) = &table.caption.data().short {
        for i in short {
            stack.push(Frame::VisitInline(i));
        }
    }
    for row in table
        .head
        .data()
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| body.data().head.iter().chain(body.data().body.iter())),
        )
        .chain(table.foot.data().rows.iter())
    {
        for cell in &row.data().cells {
            for b in &cell.data().content {
                stack.push(Frame::VisitBlock(b));
            }
        }
    }
}

fn push_block_children<'a>(stack: &mut Vec<Frame<'a>>, block: &'a SBlock) {
    match block.data() {
        SBlockKind::Plain(is) | SBlockKind::Para(is) | SBlockKind::Header(_, _, is) => {
            for i in is {
                stack.push(Frame::VisitInline(i));
            }
        }
        SBlockKind::LineBlock(lines) => {
            for line in lines {
                for i in line {
                    stack.push(Frame::VisitInline(i));
                }
            }
        }
        SBlockKind::BlockQuote(bs) | SBlockKind::Div(_, bs) => {
            for child in bs {
                stack.push(Frame::VisitBlock(child));
            }
        }
        SBlockKind::Figure(_, cap, bs) => {
            if let Some(short) = &cap.data().short {
                for i in short {
                    stack.push(Frame::VisitInline(i));
                }
            }
            for child in cap.data().long.iter().chain(bs.iter()) {
                stack.push(Frame::VisitBlock(child));
            }
        }
        SBlockKind::BulletList(items) | SBlockKind::OrderedList(_, items) => {
            for item in items {
                for child in item {
                    stack.push(Frame::VisitBlock(child));
                }
            }
        }
        SBlockKind::DefinitionList(items) => {
            for (term, defs) in items {
                for i in term {
                    stack.push(Frame::VisitInline(i));
                }
                for def in defs {
                    for child in def {
                        stack.push(Frame::VisitBlock(child));
                    }
                }
            }
        }
        SBlockKind::Table(table) => push_table_blocks(stack, table),
        SBlockKind::CodeBlock(..) | SBlockKind::RawBlock(..) | SBlockKind::HorizontalRule => {}
    }
}

fn push_inline_children<'a>(stack: &mut Vec<Frame<'a>>, inline: &'a SInline) {
    match inline.data() {
        SInlineKind::Emph(cs)
        | SInlineKind::Underline(cs)
        | SInlineKind::Strong(cs)
        | SInlineKind::Strikeout(cs)
        | SInlineKind::Superscript(cs)
        | SInlineKind::Subscript(cs)
        | SInlineKind::SmallCaps(cs)
        | SInlineKind::Quoted(_, cs)
        | SInlineKind::Link(_, cs, _)
        | SInlineKind::Image(_, cs, _)
        | SInlineKind::Span(_, cs) => {
            for c in cs {
                stack.push(Frame::VisitInline(c));
            }
        }
        SInlineKind::Cite(cits, cs) => {
            for cit in cits {
                for c in cit.data().prefix.iter().chain(cit.data().suffix.iter()) {
                    stack.push(Frame::VisitInline(c));
                }
            }
            for c in cs {
                stack.push(Frame::VisitInline(c));
            }
        }
        SInlineKind::Note(bs) => {
            for b in bs {
                stack.push(Frame::VisitBlock(b));
            }
        }
        SInlineKind::Str(_)
        | SInlineKind::Space
        | SInlineKind::SoftBreak
        | SInlineKind::LineBreak
        | SInlineKind::Code(..)
        | SInlineKind::Math(..)
        | SInlineKind::RawInline(..) => {}
    }
}

fn sum_inlines(is: &[SInline], memo: &WorkMemo) -> (usize, usize) {
    is.iter().fold((0usize, 0usize), |(w, p), i| {
        let (iw, ip) = memo.get(&i.ptr_id()).copied().unwrap_or((0, 0));
        (w.saturating_add(iw), p.saturating_add(ip))
    })
}

fn sum_nested_blocks(bs: &[SBlock], memo: &WorkMemo) -> (usize, usize) {
    bs.iter().fold((0usize, 0usize), |(w, p), c| {
        let (cw, cp) = memo.get(&c.ptr_id()).copied().unwrap_or((0, 0));
        (
            w.saturating_add(cw)
                .saturating_add(c.stats().expanded_nodes),
            p.saturating_add(cp),
        )
    })
}

fn sum_nested_inlines(cs: &[SInline], memo: &WorkMemo) -> (usize, usize) {
    cs.iter().fold((0usize, 0usize), |(w, p), c| {
        let (cw, cp) = memo.get(&c.ptr_id()).copied().unwrap_or((0, 0));
        (
            w.saturating_add(cw)
                .saturating_add(c.stats().expanded_nodes),
            p.saturating_add(cp),
        )
    })
}

fn finish_block(block: &SBlock, block_memo: &WorkMemo, inline_memo: &WorkMemo) -> (usize, usize) {
    match block.data() {
        SBlockKind::Plain(is) | SBlockKind::Para(is) | SBlockKind::Header(_, _, is) => {
            sum_inlines(is, inline_memo)
        }
        SBlockKind::LineBlock(lines) => lines.iter().fold((0usize, 0usize), |(w, p), line| {
            let (lw, lp) = sum_inlines(line, inline_memo);
            (w.saturating_add(lw), p.saturating_add(lp))
        }),
        SBlockKind::BlockQuote(bs) | SBlockKind::Div(_, bs) => sum_nested_blocks(bs, block_memo),
        SBlockKind::Figure(_, cap, bs) => {
            let (sw, sp) = cap
                .data()
                .short
                .as_deref()
                .map_or((0, 0), |is| sum_inlines(is, inline_memo));
            let (lw, lp) = sum_nested_blocks(&cap.data().long, block_memo);
            let (bw, bp) = sum_nested_blocks(bs, block_memo);
            (
                sw.saturating_add(lw).saturating_add(bw),
                sp.saturating_add(lp).saturating_add(bp),
            )
        }
        SBlockKind::BulletList(items) | SBlockKind::OrderedList(_, items) => {
            items.iter().fold((0usize, 0usize), |(w, p), item| {
                let (iw, ip) = sum_nested_blocks(item, block_memo);
                (w.saturating_add(iw), p.saturating_add(ip))
            })
        }
        SBlockKind::DefinitionList(items) => {
            items.iter().fold((0usize, 0usize), |(w, p), (term, defs)| {
                let (tw, tp) = sum_inlines(term, inline_memo);
                let (dw, dp) = defs.iter().fold((0usize, 0usize), |(aw, ap), def| {
                    let (bw, bp) = sum_nested_blocks(def, block_memo);
                    (aw.saturating_add(bw), ap.saturating_add(bp))
                });
                (
                    w.saturating_add(tw).saturating_add(dw),
                    p.saturating_add(tp).saturating_add(dp),
                )
            })
        }
        SBlockKind::Table(table) => finish_table(table, block_memo, inline_memo),
        SBlockKind::CodeBlock(..) | SBlockKind::RawBlock(..) | SBlockKind::HorizontalRule => (0, 0),
    }
}

fn finish_table(table: &STable, block_memo: &WorkMemo, inline_memo: &WorkMemo) -> (usize, usize) {
    let (mut work, mut pad) = table
        .caption
        .data()
        .short
        .as_deref()
        .map_or((0, 0), |is| sum_inlines(is, inline_memo));
    let (lw, lp) = sum_nested_blocks(&table.caption.data().long, block_memo);
    work = work.saturating_add(lw);
    pad = pad.saturating_add(lp);
    let mut total_rows = 0usize;
    let mut max_cell_bytes = 0usize;
    for row in table
        .head
        .data()
        .rows
        .iter()
        .chain(
            table
                .bodies
                .iter()
                .flat_map(|body| body.data().head.iter().chain(body.data().body.iter())),
        )
        .chain(table.foot.data().rows.iter())
    {
        total_rows = total_rows.saturating_add(1);
        for cell in &row.data().cells {
            max_cell_bytes = max_cell_bytes.max(cell.stats().expanded_bytes);
            let (cw, cp) = sum_nested_blocks(&cell.data().content, block_memo);
            work = work.saturating_add(cw);
            pad = pad.saturating_add(cp);
        }
    }
    (
        work,
        pad.saturating_add(total_rows.saturating_mul(max_cell_bytes)),
    )
}

fn finish_inline(
    inline: &SInline,
    block_memo: &WorkMemo,
    inline_memo: &WorkMemo,
) -> (usize, usize) {
    match inline.data() {
        SInlineKind::Emph(cs)
        | SInlineKind::Underline(cs)
        | SInlineKind::Strong(cs)
        | SInlineKind::Strikeout(cs)
        | SInlineKind::Superscript(cs)
        | SInlineKind::Subscript(cs)
        | SInlineKind::SmallCaps(cs)
        | SInlineKind::Quoted(_, cs)
        | SInlineKind::Link(_, cs, _)
        | SInlineKind::Image(_, cs, _)
        | SInlineKind::Span(_, cs) => sum_nested_inlines(cs, inline_memo),
        SInlineKind::Cite(cits, cs) => {
            let (mut w, mut p) = sum_nested_inlines(cs, inline_memo);
            for cit in cits {
                let (pw, pp) = sum_nested_inlines(&cit.data().prefix, inline_memo);
                let (sw, sp) = sum_nested_inlines(&cit.data().suffix, inline_memo);
                w = w.saturating_add(pw).saturating_add(sw);
                p = p.saturating_add(pp).saturating_add(sp);
            }
            (w, p)
        }
        SInlineKind::Note(bs) => sum_nested_blocks(bs, block_memo),
        SInlineKind::Str(_)
        | SInlineKind::Space
        | SInlineKind::SoftBreak
        | SInlineKind::LineBreak
        | SInlineKind::Code(..)
        | SInlineKind::Math(..)
        | SInlineKind::RawInline(..) => (0, 0),
    }
}

fn sum_root_work(doc: &SPandoc, block_memo: &WorkMemo, inline_memo: &WorkMemo) -> (usize, usize) {
    let mut total_work = 0usize;
    let mut total_pad = 0usize;
    for b in &doc.data().blocks {
        let (w, p) = block_memo.get(&b.ptr_id()).copied().unwrap_or((0, 0));
        total_work = total_work.saturating_add(w);
        total_pad = total_pad.saturating_add(p);
    }
    let mut meta_walk: Vec<&SMetaValue> = doc.data().meta.0.values().collect();
    while let Some(mv) = meta_walk.pop() {
        match mv {
            SMetaValue::MetaMap(m) => meta_walk.extend(m.values()),
            SMetaValue::MetaList(list) => meta_walk.extend(list.iter()),
            SMetaValue::MetaBlocks(bs) => {
                for b in bs {
                    let (w, p) = block_memo.get(&b.ptr_id()).copied().unwrap_or((0, 0));
                    total_work = total_work.saturating_add(w);
                    total_pad = total_pad.saturating_add(p);
                }
            }
            SMetaValue::MetaInlines(is) => {
                for i in is {
                    let (w, p) = inline_memo.get(&i.ptr_id()).copied().unwrap_or((0, 0));
                    total_work = total_work.saturating_add(w);
                    total_pad = total_pad.saturating_add(p);
                }
            }
            SMetaValue::MetaBool(_) | SMetaValue::MetaString(_) => {}
        }
    }
    (total_work, total_pad)
}
