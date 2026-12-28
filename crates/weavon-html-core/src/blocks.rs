use super::*;
use weavon_ast::slicing::CopyExt as _;

/// Renders the first items of a list that hold only plain text and simple
/// inlines. With `nested`, an item can also hold a bullet list of such
/// items.
pub fn render_simple_list_items(
    out: &mut Sink,
    buf: &mut String,
    tags: Tags<'_>,
    items: &[Vec<Block>],
    nested: bool,
    cfg: FillConfig,
) -> Batch {
    render_batch(out, buf, tags, items, cfg, |fill, item| {
        append_list_item(fill, item, nested)
    })
}

fn append_list_item(fill: &mut Fill<'_>, item: &[Block], nested: bool) -> bool {
    let (inlines, items) = match item {
        [Block::Plain(inlines)] => (inlines, None),
        [Block::Plain(inlines), Block::BulletList(items)] if nested && !items.is_empty() => {
            (inlines, Some(items))
        }
        _ => return false,
    };
    fill.open("<li>");
    if !fill.inlines(inlines) {
        return false;
    }
    if let Some(items) = items {
        fill.close_inlines();
        fill.line("<ul>");
        if !items.iter().all(|item| append_list_item(fill, item, false)) {
            return false;
        }
        fill.open("</ul>");
    }
    fill.close("</li>");
    true
}

/// Renders the first items of a definition list that hold only plain text
/// and simple inlines.
pub fn render_simple_definitions(
    out: &mut Sink,
    buf: &mut String,
    tags: Tags<'_>,
    items: &[(Vec<Inline>, Vec<Vec<Block>>)],
    cfg: FillConfig,
) -> Batch {
    render_batch(out, buf, tags, items, cfg, |fill, (term, definitions)| {
        fill.open("<dt>");
        if definitions.is_empty() || !fill.inlines(term) {
            return false;
        }
        fill.close("</dt>");
        definitions.iter().all(|definition| {
            let [Block::Plain(inlines)] = definition.as_slice() else {
                return false;
            };
            fill.line("<dd>");
            if !fill.inlines(inlines) {
                return false;
            }
            fill.close_inlines();
            fill.line("</dd>");
            true
        })
    })
}

/// Formats `prefix` followed by decimal `n` into a stack buffer.
#[doc(hidden)]
#[inline]
pub fn fmt_prefixed_usize<'a>(buf: &'a mut [u8; 32], prefix: &[u8], mut n: usize) -> &'a str {
    let mut digits = [0u8; 20];
    let mut at = digits.len();
    loop {
        at -= 1;
        *digits.at_mut(at) = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    let dlen = digits.len() - at;
    let plen = prefix.len();
    buf[..plen].copy_from_slice(prefix);
    buf[plen..plen + dlen].copy_all(&digits[at..]);
    std::str::from_utf8(&buf[..plen + dlen]).unwrap_or_default()
}

/// Renders a simple HTML5 header (`<h1>`..`<h6>`) with zero pre-scanning.
///
/// Writes `<hN[ id="..."]>` and runs `fast_plain_inlines_loop` once. If all
/// inlines were rendered, writes `</hN>` and returns `None`; otherwise returns
/// `Some((tag, next_idx))` so the caller finishes `&inlines[next_idx..]` and
/// closes `tag`.
pub fn render_simple_header_fast(
    out: &mut Sink,
    level: i64,
    id: &str,
    inlines: &[Inline],
    cfg: FastInlineConfig,
) -> Option<(&'static str, usize)> {
    let (tag, close_tag) = match level {
        1 => ("h1", "</h1>"),
        2 => ("h2", "</h2>"),
        3 => ("h3", "</h3>"),
        4 => ("h4", "</h4>"),
        5 => ("h5", "</h5>"),
        6 => ("h6", "</h6>"),
        _ => ("h1", "</h1>"),
    };
    if id.is_empty() {
        write_open_empty(out, tag);
    } else {
        write_tag_attrs_str(out, tag, &[("id", id)], "\">");
    }
    let mut i = 0;
    let (hook, closed) =
        fast_plain_inlines_loop_with_close(out, inlines, &mut i, cfg, Some(close_tag));
    if hook.is_none() && i >= inlines.len() {
        if !closed {
            out.text_sized(close_tag, 5);
        }
        return None;
    }
    Some((tag, i))
}

/// Renders a `<p>...</p>` paragraph with zero pre-scanning.
///
/// Writes `<p>` and runs `fast_plain_inlines_loop` once. If all inlines were
/// rendered, writes `</p>` and returns `None`; otherwise returns `Some(next_idx)`
/// so the caller finishes `&inlines[next_idx..]` and writes `</p>`.
pub fn render_simple_para_fast(
    out: &mut Sink,
    inlines: &[Inline],
    cfg: FastInlineConfig,
) -> Option<usize> {
    out.text_sized("<p>", 3);
    let mut i = 0;
    let (hook, closed) =
        fast_plain_inlines_loop_with_close(out, inlines, &mut i, cfg, Some("</p>"));
    if hook.is_none() && i >= inlines.len() {
        if !closed {
            out.text_sized("</p>", 4);
        }
        return None;
    }
    Some(i)
}

/// Writes an HTML5 footnote reference anchor (`<a href="#fnN" ...>`) in `"s"`.
pub fn write_note_ref_html5_fast(out: &mut Sink, number: usize) {
    let mut num_buf = [0u8; 32];
    let num = fmt_prefixed_usize(&mut num_buf, b"", number);
    let nlen = num.len();
    if let Some(mut fast) = out.try_fast_line() {
        let cp = fast.checkpoint();
        let ok = fast.write_word_space("<a")
            && fast.write_parts_no_space(&["href=\"#fn", num, "\""], 10 + nlen)
            && {
                fast.push_space();
                fast.write_word_space("class=\"footnote-ref\"")
            }
            && fast.write_parts_no_space(&["id=\"fnref", num, "\""], 10 + nlen)
            && {
                fast.push_space();
                fast.write_parts_no_space(
                    &["role=\"doc-noteref\"><sup>", num, "</sup></a>"],
                    34 + nlen,
                )
            };
        if ok {
            return;
        }
        fast.rollback(cp);
    }
    out.text_sized("<a", 2);
    out.space();
    out.text_parts_sized(&["href=\"#fn", num, "\""], 10 + nlen, 10 + nlen);
    out.space();
    out.text_sized("class=\"footnote-ref\"", 20);
    out.space();
    out.text_parts_sized(&["id=\"fnref", num, "\""], 10 + nlen, 10 + nlen);
    out.space();
    let tail_len = 34 + nlen;
    out.text_parts_sized(
        &["role=\"doc-noteref\"><sup>", num, "</sup></a>"],
        tail_len,
        tail_len,
    );
}

/// Writes an HTML5 footnote backlink anchor (`<a href="#fnrefN" ...>`) in `"s"`.
pub fn write_note_backlink_html5_fast(out: &mut Sink, number: usize) {
    let mut href_buf = [0u8; 32];
    let href = fmt_prefixed_usize(&mut href_buf, b"#fnref", number);
    out.text_sized("<a", 2);
    out.space();
    out.text_parts_sized(&["href=\"", href, "\""], 7 + href.len(), 7 + href.len());
    out.space();
    out.text_sized("class=\"footnote-back\"", 21);
    out.space();
    out.text_sized("role=\"doc-backlink\">\u{21A9}\u{FE0E}</a>", 25);
}

/// Writes `<li id="fnN">` + recorded note + `</li>` directly in `"s"`.
pub fn write_footnote_li_html5_fast(out: &mut Sink, number: usize, recorded: &weavon_layout::Tape) {
    let mut id_buf = [0u8; 32];
    let id_str = fmt_prefixed_usize(&mut id_buf, b"fn", number);
    out.cr();
    write_tag_attrs_str(out, "li", &[("id", id_str)], "\">");
    out.append(recorded);
    out.text_sized("</li>", 5);
}

/// Renders a simple single-`Para` HTML5 footnote (`<p>...<a class="footnote-back">...</a></p>`)
/// directly in `weavon-html-core` (`"s"`) with zero pre-scanning.
///
/// Returns `Ok(())` if fully rendered, `Err(Some(next_idx))` if `<p>` was
/// emitted and the caller must finish `&inlines[next_idx..]`, write the
/// backlink, and close `</p>`, or `Err(None)` if untouched (not a single `Para`).
pub fn render_simple_note_content_fast(
    out: &mut Sink,
    blocks: &[Block],
    number: usize,
    cfg: FastInlineConfig,
) -> Result<(), Option<usize>> {
    let [Block::Para(inlines)] = blocks else {
        return Err(None);
    };
    out.text_sized("<p>", 3);
    let mut i = 0;
    if fast_plain_inlines_loop(out, inlines, &mut i, cfg).is_none() && i >= inlines.len() {
        write_note_backlink_html5_fast(out, number);
        out.text_sized("</p>", 4);
        return Ok(());
    }
    Err(Some(i))
}
