use std::sync::Arc;
use weavon_ast::slicing::EditExt as _;

use crate::VecResult;
use crate::scene::{ClipPath, Item, TextAnchor, TextChunk, TextItem, TextSpan, Transform};

use super::style::{BaselineAlign, StyleState, apply_properties, parse_first_length};
use super::{Child, SvgParser, is_none, limit_err};

struct RawTextSpan {
    span: TextSpan,
    preserve_space: bool,
}

struct TextChunkBuilder {
    chunk_x: f64,
    chunk_y: f64,
    chunk_anchor: TextAnchor,
    cur_dy: f64,
    pending_dx: f64,
    spans: Vec<RawTextSpan>,
    prev_ws: bool,
    has_text: bool,
}

fn baseline_align_offset(style: &StyleState) -> f64 {
    match style.dominant_baseline {
        BaselineAlign::Auto => 0.0,
        BaselineAlign::Central => style.font_size * 0.35,
        BaselineAlign::Hanging => style.font_size * 0.8,
        BaselineAlign::TextAfterEdge => -style.font_size * 0.2,
    }
}

fn normalize_chunk_text(
    raw: &str,
    preserve_space: bool,
    strip_leading: bool,
    mut prev_ws: bool,
    max_bytes: usize,
) -> VecResult<String> {
    if raw.is_empty() {
        return Ok(String::new());
    }
    let mut out = String::with_capacity(raw.len().min(max_bytes.min(4096)));
    if preserve_space {
        let mut chars = raw.chars().peekable();
        while let Some(ch) = chars.next() {
            let mapped = if ch == '\r' {
                if chars.peek() == Some(&'\n') {
                    let _ = chars.next();
                }
                ' '
            } else if ch == '\n' || ch == '\t' {
                ' '
            } else {
                ch
            };
            if out.len().saturating_add(mapped.len_utf8()) > max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(mapped);
        }
        return Ok(out);
    }
    let mut started = !strip_leading;
    for ch in raw.chars() {
        if ch.is_ascii_whitespace() {
            if !started || prev_ws {
                continue;
            }
            if out.len() >= max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(' ');
            prev_ws = true;
        } else {
            if out.len().saturating_add(ch.len_utf8()) > max_bytes {
                return Err(limit_err("max_text_bytes"));
            }
            out.push(ch);
            started = true;
            prev_ws = false;
        }
    }
    Ok(out)
}

impl SvgParser<'_> {
    pub(super) fn emit_text_element(
        &mut self,
        node_id: usize,
        style: &StyleState,
        xform: Transform,
        depth: usize,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let Some(node) = self.nodes.get(node_id) else {
            return Ok(());
        };
        let [x, y, dx, dy] = self
            .axis_lengths(
                node,
                ["x", "y", "dx", "dy"],
                style.font_size,
                parse_first_length,
            )
            .map(|len| len.unwrap_or(0.0));
        let mut builder = TextChunkBuilder {
            chunk_x: x + dx,
            chunk_y: y + dy,
            chunk_anchor: style.text_anchor,
            cur_dy: 0.0,
            pending_dx: 0.0,
            spans: Vec::new(),
            prev_ws: false,
            has_text: false,
        };
        self.visit_text_children(node_id, style, depth, &mut builder, xform, items)?;
        self.flush_text_chunk(&mut builder, style.clip.clone(), xform, items)
    }

    fn visit_text_children(
        &mut self,
        node_id: usize,
        style: &StyleState,
        depth: usize,
        builder: &mut TextChunkBuilder,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        self.ancestors.push(node_id);
        let res = self.visit_text_nodes(node_id, style, depth, builder, xform, items);
        self.ancestors.pop();
        res
    }

    fn visit_text_nodes(
        &mut self,
        node_id: usize,
        style: &StyleState,
        depth: usize,
        builder: &mut TextChunkBuilder,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        for child_idx in 0.. {
            let Some(child) = self
                .nodes
                .get(node_id)
                .and_then(|n| n.children.get(child_idx))
            else {
                break;
            };
            let cid = match child {
                Child::Text(raw) => {
                    if !style.visible {
                        continue;
                    }
                    let normalized = normalize_chunk_text(
                        raw,
                        style.preserve_space,
                        !builder.has_text,
                        builder.prev_ws,
                        self.remaining_text_bytes(),
                    )?;
                    if !normalized.is_empty() {
                        self.push_text_span(normalized, style, depth, builder)?;
                    }
                    continue;
                }
                Child::Element(id) => *id,
            };
            let is_inline_text = self
                .nodes
                .get(cid)
                .is_some_and(|n| matches!(n.tag.as_str(), "tspan" | "a"));
            if !is_inline_text {
                continue;
            }
            if depth + 1 > self.limits.max_depth {
                return Err(limit_err("max_depth"));
            }
            self.charge_visit()?;
            let tprops = self.collect_properties(cid);
            if is_none(&tprops, "display") {
                continue;
            }
            let tstyle = apply_properties(style, &tprops);
            let Some(tnode) = self.nodes.get(cid) else {
                continue;
            };
            let [x, y, dx, dy] = self.axis_lengths(
                tnode,
                ["x", "y", "dx", "dy"],
                tstyle.font_size,
                parse_first_length,
            );
            let (dx, dy) = (dx.unwrap_or(0.0), dy.unwrap_or(0.0));
            if x.is_some() || y.is_some() {
                self.flush_text_chunk(builder, style.clip.clone(), xform, items)?;
                builder.chunk_x = x.unwrap_or(builder.chunk_x) + dx;
                builder.chunk_y = y.unwrap_or(builder.chunk_y + builder.cur_dy) + dy;
                builder.chunk_anchor = tstyle.text_anchor;
                builder.cur_dy = 0.0;
                builder.pending_dx = 0.0;
                builder.has_text = false;
                builder.prev_ws = false;
            } else {
                builder.pending_dx += dx;
                builder.cur_dy += dy;
            }
            self.visit_text_children(cid, &tstyle, depth + 1, builder, xform, items)?;
        }
        Ok(())
    }

    fn push_text_span(
        &mut self,
        text: String,
        style: &StyleState,
        depth: usize,
        builder: &mut TextChunkBuilder,
    ) -> VecResult<()> {
        let mut fill = self.resolve_fill(style, depth)?;
        let mut stroke = self.resolve_stroke(style, depth)?;
        if let Some(f) = &mut fill {
            f.opacity *= style.opacity;
        }
        if let Some(s) = &mut stroke {
            s.opacity *= style.opacity;
        }
        builder.has_text = true;
        builder.prev_ws = !style.preserve_space && text.ends_with(' ');
        builder.spans.push(RawTextSpan {
            span: TextSpan {
                text,
                dx: std::mem::take(&mut builder.pending_dx),
                y_offset: builder.cur_dy + baseline_align_offset(style) + style.baseline_shift,
                font_family: style.font_family.clone(),
                font_size: style.font_size,
                bold: style.bold,
                italic: style.italic,
                fill,
                stroke,
            },
            preserve_space: style.preserve_space,
        });
        Ok(())
    }

    fn flush_text_chunk(
        &mut self,
        builder: &mut TextChunkBuilder,
        clip: Option<Arc<[ClipPath]>>,
        xform: Transform,
        items: &mut Vec<Item>,
    ) -> VecResult<()> {
        let mut raw_spans = std::mem::take(&mut builder.spans);
        // Trim trailing collapsible whitespace at the end of the text chunk.
        while let Some(last) = raw_spans.last_mut() {
            if last.preserve_space {
                break;
            }
            let trimmed_len = last
                .span
                .text
                .trim_end_matches(|c: char| c.is_ascii_whitespace())
                .len();
            if trimmed_len == 0 {
                raw_spans.pop();
            } else {
                last.span.text.truncate_at(trimmed_len);
                break;
            }
        }
        if raw_spans.is_empty() {
            return Ok(());
        }
        self.charge_item()?;
        for raw in &raw_spans {
            self.charge_text_bytes(raw.span.text.len())?;
        }
        if raw_spans.len() == 1 {
            let single = raw_spans.remove_at(0).span;
            items.push(Item::Text(TextItem {
                text: single.text,
                x: builder.chunk_x + single.dx,
                y: builder.chunk_y + single.y_offset,
                font_family: single.font_family,
                font_size: single.font_size,
                bold: single.bold,
                italic: single.italic,
                anchor: builder.chunk_anchor,
                fill: single.fill,
                stroke: single.stroke,
                transform: xform,
                clip,
            }));
        } else {
            items.push(Item::TextChunk(TextChunk {
                x: builder.chunk_x,
                y: builder.chunk_y,
                anchor: builder.chunk_anchor,
                spans: raw_spans.into_iter().map(|r| r.span).collect(),
                transform: xform,
                clip,
            }));
        }
        Ok(())
    }
}
