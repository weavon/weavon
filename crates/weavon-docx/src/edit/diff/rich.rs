use weavon_core::shared::xml_scan::{self, Kind, Scanner};

use super::super::attribution::Attribution;
use super::super::error::EditResult;
use super::super::index::FreshIds;
use super::super::insert::push_text_elem;
use super::super::output::{concat_parts, push_parts};
use super::super::scan::WordPrefix;
use super::DiffCtx;
use super::comment_emit::{CommentDiffCtx, diff_comment_bearing_inline};
use super::comment_story::StoryCommentPlan;
use super::comments::{carry_missing_namespaces, own_bindings, ref_bindings};
use super::inspect::{NsPair, ParaMeta, RelLookup, local, read_token, slice_utf8, splice_str};
use super::plan::lcs_pairs;
use super::render::{build_ppr_with_change, first_tag_name, push_tracked_wrap, split_paragraph};
use super::rich_atoms::{
    InlineAtom, append_tracked_simple_field, parse_inline_atoms, to_deleted_runs,
};

#[inline(never)]
pub(super) fn render_rich_modified_paragraph(
    ctx: &mut DiffCtx<'_, '_, '_>,
    old_part_idx: usize,
    new_part_idx: usize,
    old_meta: &ParaMeta,
    new_meta: &ParaMeta,
    story_comments: &mut StoryCommentPlan,
) -> EditResult<String> {
    let old_part_path = ctx.old_pkg.parts[old_part_idx].path.clone();
    let old_raw = slice_utf8(
        &ctx.old_pkg.parts[old_part_idx].bytes,
        old_meta.range.clone(),
        &old_part_path,
    )?
    .to_owned();
    let new_raw = slice_utf8(
        &ctx.new_pkg.parts[new_part_idx].bytes,
        new_meta.range.clone(),
        &old_part_path,
    )?
    .to_owned();

    let (old_open, old_ppr_xml, old_inner, old_close) = split_paragraph(&old_part_path, &old_raw)?;
    let (old_open, old_close): (String, String) = if old_close.is_empty() {
        let trimmed = old_open.trim_end();
        let prefix = trimmed.strip_suffix("/>").unwrap_or(trimmed);
        let p_name = first_tag_name(&old_raw).unwrap_or("w:p");
        (
            concat_parts(&[prefix, ">"]),
            concat_parts(&["</", p_name, ">"]),
        )
    } else {
        (old_open.to_owned(), old_close.to_owned())
    };
    let (_, _, new_inner, _) = split_paragraph(&old_part_path, &new_raw)?;
    let word = ctx.old_pkg.parts[old_part_idx]
        .tree
        .word_prefix(old_meta.range.start, "w");

    let ppr_changed = old_meta.ppr_digest != new_meta.ppr_digest
        || ctx.numbering.num_id_changes(
            old_meta.style.num_id.as_deref(),
            new_meta.style.num_id.as_deref(),
        );
    let ppr_out = if !ppr_changed {
        old_ppr_xml.to_owned()
    } else {
        build_ppr_with_change(
            ctx,
            old_part_idx,
            new_part_idx,
            old_meta,
            new_meta,
            old_ppr_xml,
            &word,
        )?
    };

    let old_rels = RelLookup::load(ctx.old_pkg, &old_part_path)?;
    let new_rels = RelLookup::load(ctx.new_pkg, &old_part_path)?;
    let new_bindings = own_bindings(
        ctx.new_pkg.parts[new_part_idx]
            .tree
            .bindings(new_meta.range.start),
    );
    let old_bindings = own_bindings(
        ctx.old_pkg.parts[old_part_idx]
            .tree
            .bindings(old_meta.range.start),
    );
    let new_bind_refs = ref_bindings(&new_bindings);
    let old_bind_refs = ref_bindings(&old_bindings);

    let inner_out = if old_meta.has_comment_range || new_meta.has_comment_range {
        let cctx = CommentDiffCtx {
            part_path: &old_part_path,
            old_inner,
            new_inner,
            old_rels: &old_rels,
            new_rels: &new_rels,
            word: &word,
            new_bindings: &new_bind_refs,
            old_bindings: &old_bind_refs,
        };
        diff_comment_bearing_inline(ctx, &cctx, story_comments)?
    } else {
        let old_atoms = parse_inline_atoms(
            &old_part_path,
            old_inner,
            &old_rels,
            ctx.old_pkg,
            ctx.options.word_level,
        )?;
        let new_atoms = parse_inline_atoms(
            &old_part_path,
            new_inner,
            &new_rels,
            ctx.new_pkg,
            ctx.options.word_level,
        )?;
        let mut emit = RichEmit {
            part_path: &old_part_path,
            word: &word,
            new_bindings: &new_bind_refs,
            old_bindings: &old_bind_refs,
            ctx,
        };
        emit.diff_inline_atoms(&old_atoms, &new_atoms)?
    };

    Ok(concat_parts(&[&old_open, &ppr_out, &inner_out, &old_close]))
}

pub(super) fn wrap_inline_xml_tracked(
    path: &str,
    inner_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
) -> EditResult<String> {
    wrap_inline_xml_tracked_with_ns(
        path,
        inner_xml,
        tag,
        word,
        attribution,
        ids,
        NsPair(&[], &[]),
    )
}

#[inline(never)]
pub(super) fn wrap_inline_xml_tracked_with_ns(
    path: &str,
    inner_xml: &str,
    tag: &str,
    word: &WordPrefix,
    attribution: &Attribution,
    ids: &mut FreshIds,
    ns: NsPair<'_>,
) -> EditResult<String> {
    let convert_to_del_text = tag == "del";
    let mut scanner = Scanner::new(inner_xml.as_bytes());
    let mut depth = 0usize;
    let mut elem_start = 0usize;
    let mut elem_open_end = 0usize;
    let mut elem_local = "";
    let mut out = String::with_capacity(inner_xml.len() + 128);
    let mut run_batch = String::new();

    let flush_batch =
        |batch: &mut String, out: &mut String, ids: &mut FreshIds| -> EditResult<()> {
            if batch.is_empty() {
                return Ok(());
            }
            push_tracked_wrap(out, tag, batch, word, attribution, ids)?;
            batch.clear();
            Ok(())
        };

    loop {
        let start = scanner.position();
        let token = read_token(&mut scanner, path)?;
        let end = scanner.position();
        let body = inner_xml.get(token.body).unwrap_or_default();
        match token.kind {
            Kind::Eof => break,
            Kind::Start => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    elem_start = start;
                    elem_open_end = end;
                    elem_local = local(qname);
                }
                depth += 1;
            }
            Kind::Empty => {
                if depth == 0 {
                    let (qname, _) = xml_scan::split_name(body);
                    let loc = local(qname);
                    let raw = &inner_xml[start..end];
                    if loc == "fldSimple" {
                        append_tracked_simple_field(
                            path,
                            raw,
                            "",
                            convert_to_del_text,
                            word,
                            ns,
                            &mut run_batch,
                        )?;
                    } else {
                        let carried = carry_missing_namespaces(path, raw, ns.0, ns.1)?;
                        if matches!(loc, "bookmarkStart" | "bookmarkEnd" | "proofErr") {
                            flush_batch(&mut run_batch, &mut out, ids)?;
                            out.push_str(&carried);
                        } else {
                            run_batch.push_str(&carried);
                        }
                    }
                }
            }
            Kind::End => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if elem_local == "hyperlink" {
                        flush_batch(&mut run_batch, &mut out, ids)?;
                        let open_raw = &inner_xml[elem_start..elem_open_end];
                        let child_raw = &inner_xml[elem_open_end..start];
                        let close_raw = &inner_xml[start..end];
                        let open_carried = carry_missing_namespaces(
                            path,
                            &concat_parts(&[open_raw, close_raw]),
                            ns.0,
                            ns.1,
                        )?;
                        let (open_part, close_part) = open_carried
                            .rsplit_once("</")
                            .map_or((open_carried.as_str(), ""), |(a, b)| {
                                (a, &open_carried[a.len()..a.len() + 2 + b.len()])
                            });
                        let inner_tracked = wrap_inline_xml_tracked_with_ns(
                            path,
                            child_raw,
                            tag,
                            word,
                            attribution,
                            ids,
                            ns,
                        )?;
                        push_parts(&mut out, &[open_part, &inner_tracked, close_part]);
                    } else if elem_local == "fldSimple" {
                        append_tracked_simple_field(
                            path,
                            &inner_xml[elem_start..elem_open_end],
                            &inner_xml[elem_open_end..start],
                            convert_to_del_text,
                            word,
                            ns,
                            &mut run_batch,
                        )?;
                    } else {
                        let raw = &inner_xml[elem_start..end];
                        let carried = carry_missing_namespaces(path, raw, ns.0, ns.1)?;
                        let transformed = if convert_to_del_text {
                            to_deleted_runs(path, &carried)?
                        } else {
                            carried
                        };
                        run_batch.push_str(&transformed);
                    }
                }
            }
            _ => {}
        }
    }
    flush_batch(&mut run_batch, &mut out, ids)?;
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AtomMode {
    Keep,
    Delete,
    Insert,
}

struct RichEmit<'a, 'b, 'o, 'n> {
    part_path: &'a str,
    word: &'a WordPrefix,
    new_bindings: &'a [(&'a str, &'a str)],
    old_bindings: &'a [(&'a str, &'a str)],
    ctx: &'a mut DiffCtx<'b, 'o, 'n>,
}

impl RichEmit<'_, '_, '_, '_> {
    fn push_xml_for_mode(&self, mode: AtomMode, xml: &str, dst: &mut String) -> EditResult<()> {
        if mode == AtomMode::Insert && !xml.is_empty() {
            dst.push_str(&carry_missing_namespaces(
                self.part_path,
                xml,
                self.new_bindings,
                self.old_bindings,
            )?);
        } else {
            dst.push_str(xml);
        }
        Ok(())
    }

    #[inline(never)]
    fn diff_inline_atoms(
        &mut self,
        old_atoms: &[InlineAtom],
        new_atoms: &[InlineAtom],
    ) -> EditResult<String> {
        let matches = lcs_pairs(old_atoms.len(), new_atoms.len(), &|i, j| {
            old_atoms[i].same(&new_atoms[j])
        });

        let mut out = String::with_capacity(256);
        let (mut oi, mut ni, mut m_idx) = (0usize, 0usize, 0usize);
        while m_idx <= matches.len() {
            let (om, nm) = if m_idx < matches.len() {
                matches[m_idx]
            } else {
                (old_atoms.len(), new_atoms.len())
            };
            if oi < om {
                self.emit_atom_hunk(&old_atoms[oi..om], AtomMode::Delete, &mut out)?;
            }
            if ni < nm {
                self.emit_atom_hunk(&new_atoms[ni..nm], AtomMode::Insert, &mut out)?;
            }
            if m_idx == matches.len() {
                break;
            }
            let mut keep_len = 1usize;
            while m_idx + keep_len < matches.len()
                && matches[m_idx + keep_len].0 == om + keep_len
                && matches[m_idx + keep_len].1 == nm + keep_len
            {
                keep_len += 1;
            }
            self.emit_atom_hunk(&old_atoms[om..om + keep_len], AtomMode::Keep, &mut out)?;
            oi = om + keep_len;
            ni = nm + keep_len;
            m_idx += keep_len;
        }
        Ok(out)
    }

    #[inline(never)]
    fn emit_atom_hunk(
        &mut self,
        atoms: &[InlineAtom],
        mode: AtomMode,
        out: &mut String,
    ) -> EditResult<()> {
        let tag = match mode {
            AtomMode::Keep => "",
            AtomMode::Delete => "del",
            AtomMode::Insert => "ins",
        };
        let mut run_batch = String::new();
        let mut idx = 0usize;

        while idx < atoms.len() {
            match &atoms[idx] {
                InlineAtom::Text { .. } | InlineAtom::Leaf { .. } => {
                    idx = self.emit_text_run_group(atoms, idx, mode, &mut run_batch)?;
                }
                InlineAtom::Math { raw_xml, .. } => {
                    self.push_xml_for_mode(mode, raw_xml, &mut run_batch)?;
                    idx += 1;
                }
                InlineAtom::Image {
                    raw_xml,
                    embed_val_range,
                    target_path,
                    digest,
                } => {
                    if mode == AtomMode::Insert {
                        let rid = self.ctx.media.bind_image(
                            self.ctx.old_pkg,
                            self.ctx.new_pkg,
                            self.part_path,
                            target_path,
                            *digest,
                        )?;
                        let rewritten = splice_str(raw_xml, embed_val_range.clone(), &rid);
                        self.push_xml_for_mode(mode, &rewritten, &mut run_batch)?;
                    } else {
                        run_batch.push_str(raw_xml);
                    }
                    idx += 1;
                }
                InlineAtom::Hyperlink {
                    open_tag,
                    close_tag,
                    rid_val_range,
                    target,
                    inner_xml,
                    ..
                } => {
                    self.flush_atom_batch(&mut run_batch, mode, tag, out)?;
                    let mut open = open_tag.clone();
                    if mode == AtomMode::Insert
                        && let Some(range) = rid_val_range
                        && let Some(rid) = self.ctx.media.bind_hyperlink(
                            self.ctx.old_pkg,
                            self.part_path,
                            target,
                        )?
                    {
                        open = splice_str(&open, range.clone(), &rid);
                    }
                    self.emit_container_atom(open, close_tag, inner_xml, mode, out)?;
                    idx += 1;
                }
                InlineAtom::SimpleField {
                    open_tag,
                    close_tag,
                    inner_xml,
                    ..
                } => {
                    if mode == AtomMode::Keep {
                        self.flush_atom_batch(&mut run_batch, mode, tag, out)?;
                        push_parts(out, &[open_tag, inner_xml, close_tag]);
                    } else {
                        let ns = if mode == AtomMode::Insert {
                            NsPair(self.new_bindings, self.old_bindings)
                        } else {
                            NsPair(&[], &[])
                        };
                        append_tracked_simple_field(
                            self.part_path,
                            open_tag,
                            inner_xml,
                            mode == AtomMode::Delete,
                            self.word,
                            ns,
                            &mut run_batch,
                        )?;
                    }
                    idx += 1;
                }
                InlineAtom::Bookmark { raw_xml } => {
                    if mode == AtomMode::Keep {
                        self.flush_atom_batch(&mut run_batch, mode, tag, out)?;
                        out.push_str(raw_xml);
                    }
                    idx += 1;
                }
            }
        }
        self.flush_atom_batch(&mut run_batch, mode, tag, out)
    }

    fn flush_atom_batch(
        &mut self,
        batch: &mut String,
        mode: AtomMode,
        tag: &str,
        out: &mut String,
    ) -> EditResult<()> {
        if batch.is_empty() {
            return Ok(());
        }
        if mode == AtomMode::Keep {
            out.push_str(batch);
        } else {
            push_tracked_wrap(
                out,
                tag,
                batch,
                self.word,
                &self.ctx.options.attribution,
                self.ctx.ids,
            )?;
        }
        batch.clear();
        Ok(())
    }

    fn emit_text_run_group(
        &self,
        atoms: &[InlineAtom],
        mut idx: usize,
        mode: AtomMode,
        run_batch: &mut String,
    ) -> EditResult<usize> {
        let (rpr_xml, group_key) = match &atoms[idx] {
            InlineAtom::Text {
                rpr_xml, rpr_key, ..
            }
            | InlineAtom::Leaf {
                rpr_xml, rpr_key, ..
            } => (rpr_xml.as_str(), *rpr_key),
            _ => return Ok(idx),
        };
        push_parts(run_batch, &["<", &self.word.prefix, "r>"]);
        self.push_xml_for_mode(mode, rpr_xml, run_batch)?;
        let mut text_acc = String::new();
        let flush_text = |acc: &mut String, dst: &mut String| {
            if acc.is_empty() {
                return;
            }
            let t_name = if mode == AtomMode::Delete {
                "delText"
            } else {
                "t"
            };
            push_text_elem(&self.word.prefix, t_name, acc, dst);
            acc.clear();
        };
        while idx < atoms.len() {
            match &atoms[idx] {
                InlineAtom::Text {
                    rpr_key: k, text, ..
                } if *k == group_key => {
                    text_acc.push_str(text);
                    idx += 1;
                }
                InlineAtom::Leaf {
                    rpr_key: k,
                    raw_tag,
                    ..
                } if *k == group_key => {
                    flush_text(&mut text_acc, run_batch);
                    self.push_xml_for_mode(mode, raw_tag, run_batch)?;
                    idx += 1;
                }
                _ => break,
            }
        }
        flush_text(&mut text_acc, run_batch);
        push_parts(run_batch, &["</", &self.word.prefix, "r>"]);
        Ok(idx)
    }

    fn emit_container_atom(
        &mut self,
        mut open: String,
        close_tag: &str,
        inner_xml: &str,
        mode: AtomMode,
        out: &mut String,
    ) -> EditResult<()> {
        if mode == AtomMode::Insert {
            let combined = carry_missing_namespaces(
                self.part_path,
                &concat_parts(&[&open, close_tag]),
                self.new_bindings,
                self.old_bindings,
            )?;
            if let Some((o, _)) = combined.rsplit_once("</") {
                open = o.to_owned();
            }
        }
        if mode == AtomMode::Keep {
            push_parts(out, &[&open, inner_xml, close_tag]);
        } else {
            let (tag, ns) = if mode == AtomMode::Delete {
                ("del", NsPair(&[], &[]))
            } else {
                ("ins", NsPair(self.new_bindings, self.old_bindings))
            };
            let marked = wrap_inline_xml_tracked_with_ns(
                self.part_path,
                inner_xml,
                tag,
                self.word,
                &self.ctx.options.attribution,
                self.ctx.ids,
                ns,
            )?;
            push_parts(out, &[&open, &marked, close_tag]);
        }
        Ok(())
    }
}
