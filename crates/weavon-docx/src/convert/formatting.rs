use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};

use weavon_ast::{Attr, Inline, Target, Text};

use super::Converter;
use super::join::{Joiner, Parts};
use super::runs::{RawInline, RunAtom, make_change_span};
use crate::Result;
use crate::styles::{RunFlag, RunProps, VertAlign};

impl<'a, 'b> Converter<'a, 'b> {
    pub(super) fn joiner(&self) -> Joiner {
        let max_depth = self.context.limits.max_nesting_depth;
        Joiner {
            native: self.context.compat_mode().is_native(),
            depth_left: max_depth.saturating_sub(self.depth),
        }
    }

    pub(super) fn render_raw_inlines(&mut self, items: &mut Vec<RawInline>) -> Result<Parts> {
        let mut atoms = std::mem::take(&mut self.run_atoms);
        let parts = self.render_items(items, &mut atoms, self.joiner());
        self.run_atoms = atoms;
        self.max_inline_depth = self.max_inline_depth.max(parts.depth_bound());
        if parts.depth_bound() > self.context.limits.max_nesting_depth {
            return Err(self.nesting_error().into());
        }
        Ok(parts)
    }

    fn render_items(
        &self,
        items: &mut Vec<RawInline>,
        atoms: &mut [RunAtom],
        joiner: Joiner,
    ) -> Parts {
        let mut out = Parts::default();
        for item in items.drain(..) {
            match item {
                RawInline::Run { props, atoms: run } => {
                    let atoms = atoms.at_mut(run);
                    if !self.wraps_run(&props) {
                        joiner.end_part(&mut out);
                        push_atoms(joiner, atoms, &self.run_text_buf, &mut out);
                    } else {
                        let run = self.render_formatted_run(&props, atoms, joiner);
                        joiner.join(&mut out, run);
                    }
                }
                RawInline::Inline(inline) => joiner.join(&mut out, joiner.parts_one(inline)),
                RawInline::Joined(parts) => joiner.join(&mut out, parts),
                RawInline::Tracked {
                    class,
                    info,
                    mut items,
                } => {
                    let inner = self.render_items(&mut items, atoms, joiner.inside(1));
                    let change = make_change_span(class, &info, Vec::new());
                    joiner.join(&mut out, joiner.wrap(change, inner));
                }
                RawInline::Link {
                    target,
                    title,
                    mut items,
                    ..
                } => {
                    let inner = self.render_items(&mut items, atoms, joiner.inside(1));
                    let target = Target::new(target, title);
                    let link = Inline::link(Attr::default(), Vec::new(), target);
                    joiner.join(&mut out, joiner.wrap(link, inner));
                }
                RawInline::Dir { dir, mut items } => {
                    let inner = self.render_items(&mut items, atoms, joiner.inside(1));
                    let span = Inline::span(
                        Attr::new("", vec![], vec![("dir".into_text(), dir.into_text())]),
                        Vec::new(),
                    );
                    joiner.join(&mut out, joiner.wrap(span, inner));
                }
                RawInline::Group(mut items) => {
                    let inner = self.render_items(&mut items, atoms, joiner);
                    joiner.join(&mut out, inner);
                }
                RawInline::FldBegin
                | RawInline::FldSeparate
                | RawInline::FldEnd
                | RawInline::FldInstr(_) => {}
            }
        }
        joiner.end_part(&mut out);
        out
    }

    #[inline]
    fn wraps_run(&self, props: &RunProps) -> bool {
        props.is_code_char()
            || props.is_on(RunFlag::Underline)
            || props.is_on(RunFlag::Rtl)
            || props.vert_align().is_some()
            || props.is_strikeout()
            || props.is_on(RunFlag::SmallCaps)
            || props.is_on(RunFlag::Highlight)
            || props.is_on(RunFlag::Bold)
            || props.is_on(RunFlag::Italic)
            || self.kept_char_style(props).is_some()
    }

    /// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> ignores a style that the style sheet does not have.
    pub(super) fn kept_char_style<'p>(&self, props: &'p RunProps) -> Option<&'p str> {
        let is_kept = self.context.compat_mode().is_native() || !props.has_undefined_style();
        props
            .style_name()
            .filter(|name| is_kept && self.keep_styles() && !is_default_char_style(name))
    }

    /// Wraps the inlines of a run in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->'s nesting order (innermost -> outermost).
    fn render_formatted_run(
        &self,
        props: &RunProps,
        atoms: &mut [RunAtom],
        joiner: Joiner,
    ) -> Parts {
        let text_buf = &self.run_text_buf;
        if props.is_code_char() {
            return render_code_run(joiner, props, atoms, text_buf);
        }
        let mut parts = Parts::default();
        push_atoms(joiner, atoms, text_buf, &mut parts);
        if props.is_on(RunFlag::Underline) {
            parts = joiner.wrap(Inline::Underline(Vec::new()), parts);
        }
        match props.vert_align() {
            Some(VertAlign::Superscript) => {
                parts = joiner.wrap(Inline::Superscript(Vec::new()), parts)
            }
            Some(VertAlign::Subscript) => parts = joiner.wrap(Inline::Subscript(Vec::new()), parts),
            _ => {}
        }
        if props.is_on(RunFlag::Rtl) {
            let attr = Attr::new("", vec![], vec![("dir".into(), "rtl".into())]);
            parts = joiner.wrap(Inline::span(attr, Vec::new()), parts);
        }
        if props.is_strikeout() {
            parts = joiner.wrap(Inline::Strikeout(Vec::new()), parts);
        }
        if props.is_on(RunFlag::SmallCaps) {
            parts = joiner.wrap(Inline::SmallCaps(Vec::new()), parts);
        }
        if props.is_on(RunFlag::Highlight) {
            parts = joiner.wrap(mark_span(), parts);
        }
        if props.is_on(RunFlag::Bold) {
            parts = joiner.wrap(Inline::Strong(Vec::new()), parts);
        }
        if props.is_on(RunFlag::Italic) {
            parts = joiner.wrap(Inline::Emph(Vec::new()), parts);
        }
        if let Some(name) = self.kept_char_style(props) {
            parts = joiner.wrap(char_style_span(name, Vec::new()), parts);
        }
        parts
    }
}

fn mark_span() -> Inline {
    Inline::span(Attr::new("", vec!["mark".into_text()], vec![]), Vec::new())
}

#[inline(always)]
fn take_atom(atom: &mut RunAtom) -> RunAtom {
    std::mem::replace(atom, RunAtom::Tab)
}

fn render_code_run(
    joiner: Joiner,
    props: &RunProps,
    atoms: &mut [RunAtom],
    text_buf: &str,
) -> Parts {
    let mut text = Text::default();
    let mut images = Vec::new();
    for atom in atoms {
        match take_atom(atom) {
            RunAtom::Text(r) => text.push_str(text_buf.at(r)),
            RunAtom::Tab => text.push('\t'),
            RunAtom::LineBreak => text.push('\n'),
            RunAtom::Inline(inl) => images.push(*inl),
        }
    }
    if !text.is_empty() {
        images.insert(0, Inline::code(Attr::default(), text));
    }
    let mut parts = joiner.parts_iter(&mut images.into_iter());
    match props.vert_align() {
        Some(VertAlign::Superscript) => {
            parts = joiner.wrap(Inline::Superscript(Vec::new()), parts);
        }
        Some(VertAlign::Subscript) => parts = joiner.wrap(Inline::Subscript(Vec::new()), parts),
        _ => {}
    }
    if props.is_on(RunFlag::Highlight) {
        parts = joiner.wrap(mark_span(), parts);
    }
    parts
}

pub(super) fn push_run_text(
    joiner: Joiner,
    mut text: &str,
    out: &mut Vec<Inline>,
    floor: usize,
) -> bool {
    if !joiner.native && matches!(out.last(), Some(Inline::LineBreak)) {
        text = text.trim_start_matches([' ', '\t', '\n', '\r']);
    }
    push_text_tokens(text, out, floor)
}

fn push_atoms(joiner: Joiner, atoms: &mut [RunAtom], text_buf: &str, out: &mut Parts) {
    for atom in atoms {
        match take_atom(atom) {
            RunAtom::Text(r) => out.edit_plain(|plain| {
                push_run_text(joiner, text_buf.at(r), plain, 0);
            }),
            RunAtom::Tab => out.edit_plain(|plain| joiner.push(plain, Inline::Space)),
            RunAtom::LineBreak => out.edit_plain(|plain| joiner.push(plain, Inline::LineBreak)),
            RunAtom::Inline(inline) => out.extend(joiner.parts_one(*inline)),
        }
    }
}

pub(super) fn tokenize_plain_inlines(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    for (idx, word) in text.split_whitespace().enumerate() {
        if idx > 0 {
            out.push(Inline::Space);
        }
        out.push(Inline::Str(text_from(word)));
    }
    out
}

pub(super) fn tokenize_text_preserving_edges(text: &str) -> Vec<Inline> {
    let mut out = Vec::new();
    push_text_tokens(text, &mut out, 0);
    out
}

/// Returns `true` if at least one non-whitespace `Inline::Str` token was emitted.
#[inline]
#[cfg_attr(weavon_dist, optimize(speed))]
pub(super) fn push_text_tokens(text: &str, out: &mut Vec<Inline>, floor: usize) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() == 1 && bytes[0] == b' ' {
        push_merging_space_after(out, floor, Inline::Space);
        return false;
    }
    let len = bytes.len();
    let mut i = 0;
    let mut pushed_word = false;
    let mut can_merge_prev_str = out.len() > floor && matches!(out.last(), Some(Inline::Str(_)));
    while i < len {
        let start = i;
        while i < len {
            let b = bytes[i];
            if b <= b' ' && matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
            i += 1;
        }
        if i > start {
            pushed_word = true;
            let word = text.at(start..i);
            if can_merge_prev_str {
                can_merge_prev_str = false;
                if let Some(Inline::Str(prev)) = out.last_mut() {
                    prev.push_str(word);
                }
            } else {
                out.push(Inline::Str(text_from(word)));
            }
            // Fast path: single ASCII space between two non-whitespace words.
            if i + 1 < len && bytes.copy_at(i) == b' ' && bytes[i + 1] > b' ' {
                out.push(Inline::Space);
                i += 1;
                continue;
            }
        }
        can_merge_prev_str = false;
        if i < len {
            let ws_start = i;
            let mut is_soft = false;
            while i < len {
                let b = bytes[i];
                if b > b' ' {
                    break;
                }
                if b == b'\n' || b == b'\r' {
                    is_soft = true;
                } else if b != b' ' && b != b'\t' {
                    break;
                }
                i += 1;
            }
            let space = if is_soft {
                Inline::SoftBreak
            } else {
                Inline::Space
            };
            if ws_start == 0 {
                push_merging_space_after(out, floor, space);
            } else {
                out.push(space);
            }
        }
    }
    pushed_word
}

#[inline(always)]
pub(super) fn is_space(inline: &Inline) -> bool {
    matches!(inline, Inline::Space | Inline::SoftBreak)
}

/// Pushes `inline` and merges adjacent white space, as Pandoc does: a
/// `SoftBreak` takes the place of a `Space`.
#[inline(always)]
pub(super) fn push_merging_space(out: &mut Vec<Inline>, inline: Inline) {
    push_merging_space_after(out, 0, inline);
}

/// As [`push_merging_space`] for the list `out[floor..]`.
#[inline(always)]
fn push_merging_space_after(out: &mut Vec<Inline>, floor: usize, inline: Inline) {
    if out.len() > floor
        && is_space(&inline)
        && let Some(last) = out.last_mut()
        && is_space(last)
    {
        if matches!(inline, Inline::SoftBreak) {
            *last = inline;
        }
        return;
    }
    out.push(inline);
}

pub(super) fn flatten_code_inlines(
    items: &[RawInline],
    atoms: &[RunAtom],
    text_buf: &str,
) -> Vec<Inline> {
    let mut text = Text::default();
    fn collect(items: &[RawInline], atoms: &[RunAtom], text_buf: &str, out: &mut Text) {
        for item in items {
            match item {
                RawInline::Run { atoms: range, .. } => {
                    for atom in atoms.at(range.clone()) {
                        match atom {
                            RunAtom::Text(r) => out.push_str(text_buf.at(r.clone())),
                            RunAtom::Tab => out.push('\t'),
                            RunAtom::LineBreak => out.push('\n'),
                            RunAtom::Inline(_) => {}
                        }
                    }
                }
                RawInline::Tracked { items, .. }
                | RawInline::Link { items, .. }
                | RawInline::Dir { items, .. }
                | RawInline::Group(items) => {
                    collect(items, atoms, text_buf, out);
                }
                _ => {}
            }
        }
    }
    collect(items, atoms, text_buf, &mut text);
    if text.is_empty() {
        Vec::new()
    } else {
        vec![Inline::Str(text)]
    }
}

#[inline]
pub(super) fn trim_para_edges_in_place(inlines: &mut Vec<Inline>) {
    if let Some(first) = inlines.first()
        && matches!(first, Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    {
        let start = inlines
            .iter()
            .take_while(|i| matches!(i, Inline::Space | Inline::SoftBreak | Inline::LineBreak))
            .count();
        inlines.drain(..start);
    }
    while matches!(
        inlines.last(),
        Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    ) {
        inlines.pop();
    }
}

pub(super) fn trim_para_edges(mut inlines: Vec<Inline>) -> Vec<Inline> {
    trim_para_edges_in_place(&mut inlines);
    inlines
}

pub(super) fn char_style_span(name: &str, inlines: Vec<Inline>) -> Inline {
    Inline::span(
        Attr::new(
            "",
            vec![],
            vec![("custom-style".into_text(), text_from(name))],
        ),
        inlines,
    )
}

fn is_default_char_style(name: &str) -> bool {
    weavon_ast::is_name!(
        name.to_ascii_lowercase().as_str(),
        "default paragraph font" | "hyperlink" | "footnote reference" | "endnote reference"
    )
}
