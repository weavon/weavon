use super::*;
use std::ops::ControlFlow;

/// Configuration flags for [`fast_plain_inlines_loop`].
#[derive(Clone, Copy)]
pub struct FastInlineConfig {
    /// Whether `--wrap=auto` is active.
    pub wraps: bool,
    /// Whether nesting depth allows inline children (`depth + 2 < max_depth`).
    pub can_nest: bool,
    /// Whether HTML5 rules apply.
    pub html5: bool,
    /// Whether we are already inside an `<a>` element.
    pub in_link: bool,
    /// Whether we are inside a citation span.
    pub in_cite: bool,
    /// Whether `#fragment` URLs need no rewriting (`!revealjs && identifier_prefix.is_empty()`).
    pub plain_fragment_ok: bool,
}

#[inline]
pub(super) fn is_plain_text(text: &str, wraps: bool) -> bool {
    let mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };
    (text_flags(text) & mask) == 0
}

#[inline]
pub(super) fn is_plain_code(code: &(Attr, Text)) -> bool {
    code.0.is_empty() && !code.1.is_empty() && is_plain_text(&code.1, false)
}

#[inline(always)]
pub(super) fn is_plain_link(link: &(Attr, Vec<Inline>, Target), cfg: FastInlineConfig) -> bool {
    let (attr, _, target) = link;
    !cfg.in_link
        && cfg.html5
        && attr.id.is_empty()
        && attr.attributes.is_empty()
        && attr.classes.len() <= 1
        && !target.url.starts_with("mailto:")
        && (!cfg.in_cite || !target.url.starts_with("#ref-"))
        && (!target.url.starts_with('#') || cfg.plain_fragment_ok)
        && is_plain_attr_val(&target.url)
        && is_plain_attr_val(&target.title)
        && attr
            .classes
            .first()
            .is_none_or(|class| is_plain_attr_val(class))
}

#[inline(always)]
pub(super) fn plain_element(inline: &Inline) -> Option<(&'static str, &'static str, &[Inline])> {
    let (open, close, content) = match inline {
        Inline::Emph(content) => ("<em>", "</em>", content),
        Inline::Strong(content) => ("<strong>", "</strong>", content),
        Inline::Underline(content) => ("<u>", "</u>", content),
        Inline::Strikeout(content) => ("<del>", "</del>", content),
        Inline::Superscript(content) => ("<sup>", "</sup>", content),
        Inline::Subscript(content) => ("<sub>", "</sub>", content),
        _ => return None,
    };
    Some((open, close, content))
}

enum InlineStep<'a> {
    Done,
    Escape(&'a str),
    Plain(&'a str, bool),
    SpaceOverflow,
    WrapOverflow(&'static str, &'static str, &'a [Inline]),
    CodeOverflow(&'a str),
    LinkOverflow(&'a str, Option<&'a str>, Option<&'a str>, &'a [Inline]),
    CiteOverflow(&'a str, &'a [Inline]),
}

#[cold]
#[inline(never)]
fn step_without_fast_line<'a>(
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
) -> InlineStep<'a> {
    let wraps = cfg.wraps;
    let can_nest = cfg.can_nest;
    while *i < inlines.len() {
        return match &inlines[*i] {
            Inline::Str(text) => {
                if text.is_empty() {
                    *i += 1;
                    continue;
                }
                let flags = text_flags(text) & TEXT_ONLY_MASK;
                if flags != 0 && !(flags == 4 && !wraps) {
                    InlineStep::Escape(text.as_str())
                } else {
                    let followed_by_space = wraps
                        && matches!(inlines.get(*i + 1), Some(Inline::Space | Inline::SoftBreak));
                    InlineStep::Plain(text.as_str(), followed_by_space)
                }
            }
            Inline::Space => InlineStep::SpaceOverflow,
            Inline::SoftBreak if wraps => InlineStep::SpaceOverflow,
            Inline::Code(b) if can_nest && is_plain_code(b) => {
                InlineStep::CodeOverflow(b.1.as_str())
            }
            Inline::Link(b)
                if can_nest && is_plain_link(b, cfg) && is_plain_ascii_slice(&b.1, wraps) =>
            {
                let class =
                    b.0.classes
                        .first()
                        .map(weavon_ast::Text::as_str)
                        .filter(|c| !c.is_empty());
                let title = (!b.2.title.is_empty()).then_some(b.2.title.as_str());
                InlineStep::LinkOverflow(b.2.url.as_str(), class, title, &b.1)
            }
            Inline::Cite(b)
                if can_nest
                    && cfg.html5
                    && b.0.len() == 1
                    && is_plain_attr_val(&b.0[0].id)
                    && is_plain_ascii_slice(&b.1, wraps) =>
            {
                InlineStep::CiteOverflow(b.0[0].id.as_str(), &b.1)
            }
            other => match plain_element(other) {
                Some((open, close, inner)) if can_nest && is_plain_ascii_slice(inner, wraps) => {
                    InlineStep::WrapOverflow(open, close, inner)
                }
                _ => InlineStep::Done,
            },
        };
    }
    InlineStep::Done
}

/// Runs the hot inline fast loop over `inlines[*i..]`, advancing `*i` across
/// plain text, escaped text, spaces, soft breaks, line-wrap boundaries, and
/// simple `Emph`/`Strong`/`Underline`/`Strikeout`/`Superscript`/`Subscript`/
/// `Code`/`Link`/`Cite` nodes.
///
/// Returns `Some(text)` only if a `Str` contains an arrow that requires the
/// caller's version-specific hook (with `*i` still pointing at that `Str`).
pub fn fast_plain_inlines_loop<'a>(
    out: &mut Sink,
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
) -> Option<&'a str> {
    fast_plain_inlines_loop_with_close(out, inlines, i, cfg, None).0
}

/// Runs the hot inline fast loop over `inlines[*i..]`, optionally emitting
/// `close_tag` directly on the active `FastLine` when all inlines finish.
/// Returns `(arrow_text, closed_in_fast_line)`.
pub(super) fn fast_plain_inlines_loop_with_close<'a>(
    out: &mut Sink,
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
    close_tag: Option<&str>,
) -> (Option<&'a str>, bool) {
    let len = inlines.len();
    let wraps = cfg.wraps;
    let mut closed = false;

    while *i < len {
        if out.is_stopped() {
            return (None, false);
        }
        let step = if let Some(mut fast) = out.try_fast_line() {
            fast_line_steps(&mut fast, inlines, i, cfg, close_tag, &mut closed)
        } else if out.is_stopped() {
            return (None, false);
        } else {
            step_without_fast_line(inlines, i, cfg)
        };
        if out.is_stopped() {
            return (None, false);
        }
        match step {
            InlineStep::Done => return (None, closed),
            InlineStep::Escape(text) => {
                if !write_text_fast(out, text, wraps) {
                    return (Some(text), false);
                }
                *i += 1;
            }
            InlineStep::Plain(text, followed_by_space) => {
                *i += emit_plain_str(out, text, followed_by_space, wraps);
            }
            InlineStep::SpaceOverflow => {
                if wraps {
                    out.space();
                } else {
                    out.text_sized(" ", 1);
                }
                *i += 1;
            }
            InlineStep::WrapOverflow(open, close, inner) => {
                out.text_sized(open, open.len());
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some(close));
                if !inner_closed {
                    out.text_sized(close, close.len());
                }
                *i += 1;
            }
            InlineStep::CodeOverflow(code) => {
                out.text_sized("<code>", 6);
                out.text(code);
                out.text_sized("</code>", 7);
                *i += 1;
            }
            InlineStep::LinkOverflow(url, class, title, inner) => {
                match (class, title) {
                    (None, None) => write_tag_attrs_str(out, "a", &[("href", url)], "\">"),
                    (None, Some(t)) => {
                        write_tag_attrs_str(out, "a", &[("href", url), ("title", t)], "\">")
                    }
                    (Some(c), None) => {
                        write_tag_attrs_str(out, "a", &[("href", url), ("class", c)], "\">")
                    }
                    (Some(c), Some(t)) => write_tag_attrs_str(
                        out,
                        "a",
                        &[("href", url), ("class", c), ("title", t)],
                        "\">",
                    ),
                }
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some("</a>"));
                if !inner_closed {
                    out.text_sized("</a>", 4);
                }
                *i += 1;
            }
            InlineStep::CiteOverflow(id, inner) => {
                write_tag_attrs_str(
                    out,
                    "span",
                    &[("class", "citation"), ("data-cites", id)],
                    "\">",
                );
                let mut j = 0;
                let (_, inner_closed) =
                    fast_plain_inlines_loop_with_close(out, inner, &mut j, cfg, Some("</span>"));
                if !inner_closed {
                    out.text_sized("</span>", 7);
                }
                *i += 1;
            }
        }
    }
    (None, closed)
}

#[inline(always)]
fn fast_line_steps<'a>(
    fast: &mut FastLine<'_>,
    inlines: &'a [Inline],
    i: &mut usize,
    cfg: FastInlineConfig,
    close_tag: Option<&str>,
    closed: &mut bool,
) -> InlineStep<'a> {
    let len = inlines.len();
    let wraps = cfg.wraps;
    let can_nest = cfg.can_nest;
    let text_mask = if wraps {
        TEXT_ONLY_MASK
    } else {
        TEXT_ONLY_MASK & !4
    };

    loop {
        if *i >= len {
            if let Some(tag) = close_tag
                && fast.write_word_no_space(tag)
            {
                *closed = true;
            }
            break InlineStep::Done;
        }
        match &inlines[*i] {
            Inline::Str(text) => {
                if text.is_empty() {
                    *i += 1;
                    continue;
                }
                if (text_flags(text) & text_mask) != 0 {
                    break InlineStep::Escape(text.as_str());
                }
                let followed_by_space =
                    wraps && matches!(inlines.get(*i + 1), Some(Inline::Space | Inline::SoftBreak));
                let wrote = if followed_by_space {
                    fast.write_word_space(text)
                } else {
                    fast.write_word_no_space(text)
                };
                if wrote {
                    *i += 1 + usize::from(followed_by_space);
                    continue;
                }
                break InlineStep::Plain(text.as_str(), followed_by_space);
            }
            Inline::Space => {
                if wraps {
                    fast.push_space();
                    *i += 1;
                    continue;
                }
                if fast.write_word_no_space(" ") {
                    *i += 1;
                    continue;
                }
                break InlineStep::SpaceOverflow;
            }
            Inline::SoftBreak if wraps => {
                fast.push_space();
                *i += 1;
                continue;
            }
            Inline::Code(b) if can_nest && is_plain_code(b) => {
                let code = b.1.as_str();
                if !fast.write_parts_no_space(&["<code>", code, "</code>"], 13 + code.len()) {
                    break InlineStep::CodeOverflow(code);
                }
                *i += 1;
                continue;
            }
            Inline::Link(b) if can_nest && is_plain_link(b, cfg) => {
                if let ControlFlow::Break(step) = fast_line_link(fast, b, wraps) {
                    break step;
                }
                *i += 1;
                continue;
            }
            Inline::Cite(b)
                if can_nest && cfg.html5 && b.0.len() == 1 && is_plain_attr_val(&b.0[0].id) =>
            {
                let cp = fast.checkpoint();
                let id = b.0[0].id.as_str();
                let ok = fast.write_word_space("<span")
                    && fast.write_word_space("class=\"citation\"")
                    && fast.write_parts_no_space(&["data-cites=\"", id, "\">"], 14 + id.len())
                    && write_plain_slice_checked(fast, &b.1, wraps)
                    && fast.write_word_no_space("</span>");
                if !ok {
                    fast.rollback(cp);
                    if is_plain_ascii_slice(&b.1, wraps) {
                        break InlineStep::CiteOverflow(id, &b.1);
                    }
                    break InlineStep::Done;
                }
                *i += 1;
                continue;
            }
            other => {
                let Some((open, close, inner)) = plain_element(other).filter(|_| can_nest) else {
                    break InlineStep::Done;
                };
                let cp = fast.checkpoint();
                if !fast.write_word_no_space(open)
                    || !write_plain_slice_checked(fast, inner, wraps)
                    || !fast.write_word_no_space(close)
                {
                    fast.rollback(cp);
                    if is_plain_ascii_slice(inner, wraps) {
                        break InlineStep::WrapOverflow(open, close, inner);
                    }
                    break InlineStep::Done;
                }
                *i += 1;
            }
        }
    }
}

#[inline(always)]
fn fast_line_link<'a>(
    fast: &mut FastLine<'_>,
    b: &'a (weavon_ast::Attr, Vec<Inline>, weavon_ast::Target),
    wraps: bool,
) -> ControlFlow<InlineStep<'a>> {
    let cp = fast.checkpoint();
    let class =
        b.0.classes
            .first()
            .map(weavon_ast::Text::as_str)
            .filter(|c| !c.is_empty());
    let title = (!b.2.title.is_empty()).then_some(b.2.title.as_str());
    let url = b.2.url.as_str();
    let open_ok = if !fast.write_word_space("<a") {
        false
    } else {
        match (class, title) {
            (None, None) => fast.write_parts_no_space(&["href=\"", url, "\">"], 8 + url.len()),
            (None, Some(t)) => {
                fast.write_parts_no_space(&["href=\"", url, "\""], 7 + url.len()) && {
                    fast.push_space();
                    fast.write_parts_no_space(&["title=\"", t, "\">"], 9 + t.len())
                }
            }
            (Some(c), None) => {
                fast.write_parts_no_space(&["href=\"", url, "\""], 7 + url.len()) && {
                    fast.push_space();
                    fast.write_parts_no_space(&["class=\"", c, "\">"], 9 + c.len())
                }
            }
            (Some(c), Some(t)) => {
                fast.write_parts_no_space(&["href=\"", url, "\""], 7 + url.len())
                    && {
                        fast.push_space();
                        fast.write_parts_no_space(&["class=\"", c, "\""], 8 + c.len())
                    }
                    && {
                        fast.push_space();
                        fast.write_parts_no_space(&["title=\"", t, "\">"], 9 + t.len())
                    }
            }
        }
    };
    if !open_ok
        || !write_plain_slice_checked(fast, &b.1, wraps)
        || !fast.write_word_no_space("</a>")
    {
        fast.rollback(cp);
        if is_plain_ascii_slice(&b.1, wraps) {
            return ControlFlow::Break(InlineStep::LinkOverflow(url, class, title, &b.1));
        }
        return ControlFlow::Break(InlineStep::Done);
    }
    ControlFlow::Continue(())
}
