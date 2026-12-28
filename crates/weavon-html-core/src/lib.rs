//! Hot HTML writer inner loops: plain inline fast path, tag/text emission,
//! and streaming syntax-highlighted code emission.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![forbid(unsafe_code)]

use weavon_ast::slicing::SliceExt as _;

use std::borrow::Cow;

use weavon_ast::{Alignment, Attr, Block, ColSpec, Inline, Row, Target, Text};
use weavon_highlight::{HtmlVersion, Registry, SliceSession, Syntax, TokenType};
use weavon_layout::{FastLine, Sink};

mod blocks;
mod code;
mod escape;
mod fill;
mod inlines;
mod tables;
mod tags;

pub use blocks::{
    fmt_prefixed_usize, render_simple_definitions, render_simple_header_fast,
    render_simple_list_items, render_simple_note_content_fast, render_simple_para_fast,
    write_footnote_li_html5_fast, write_note_backlink_html5_fast, write_note_ref_html5_fast,
};
use code::{CodeHtml, escape_html};
pub use code::{write_highlighted_block_html5_fast, write_plain_code_block_fast};
use escape::{
    CODE_ESCAPE_MASK, TEXT_ONLY_MASK, emit_plain_str, is_plain_ascii_slice, is_plain_attr_val,
    write_plain_slice_checked,
};
pub use escape::{
    TEXT_FLAGS, escape_attribute_borrowed, escape_from, text_flags, with_text_presentation,
    write_text_fast, write_words,
};
pub use fill::{Batch, FillConfig, Tags};
use fill::{Fill, render_batch};
pub use inlines::{FastInlineConfig, fast_plain_inlines_loop};
use inlines::{
    fast_plain_inlines_loop_with_close, is_plain_code, is_plain_link, is_plain_text, plain_element,
};
pub use tables::{cell_open_tag, render_simple_rows};
pub use tags::{
    write_attr_name, write_close, write_open_empty, write_tag_attrs_owned, write_tag_attrs_str,
};

/// Streams highlighted HTML tokens directly into `out`, returning
/// `(all_printable_ascii, last_newline_pos)`.
///
/// # Errors
///
/// Returns any highlighter error message.
#[allow(
    clippy::too_many_arguments,
    reason = "the highlighter registry, the session and the line numbering options are separate inputs"
)]
pub fn stream_html_fast<'s>(
    out: &mut String,
    version: Option<HtmlVersion>,
    line_id_prefix: &str,
    start_number: i64,
    number_lines: bool,
    registry: &'s Registry,
    syntax: Option<&'s Syntax>,
    session: Option<&mut SliceSession<'s>>,
    code: &str,
    depth: usize,
) -> Result<(bool, usize), String> {
    let mut prefix_ascii = true;
    let escaped_prefix: std::borrow::Cow<'_, str> = if line_id_prefix
        .bytes()
        .any(|b| matches!(b, b'&' | b'<' | b'>' | b'"' | b'\''))
    {
        let mut buf = String::with_capacity(line_id_prefix.len() + 8);
        escape_html(&mut buf, line_id_prefix, &mut prefix_ascii);
        std::borrow::Cow::Owned(buf)
    } else {
        prefix_ascii = line_id_prefix.bytes().all(|b| (0x20..=0x7e).contains(&b));
        std::borrow::Cow::Borrowed(line_id_prefix)
    };
    let mut renderer = CodeHtml {
        out,
        escaped_prefix: &escaped_prefix,
        start_number,
        number_lines,
        version,
        line: None,
        token: None,
        all_printable_ascii: prefix_ascii,
        last_nl_pos: 0,
    };
    let line_count = if let Some(syntax) = syntax {
        if let Some(session) = session {
            session
                .tokenize_slices_counted(syntax, code, depth, None, |line, kind, text| {
                    renderer.token(line, kind, text);
                })
                .map_err(|e| e.to_string())?
        } else {
            SliceSession::new(registry)
                .tokenize_slices_counted(syntax, code, depth, None, |line, kind, text| {
                    renderer.token(line, kind, text);
                })
                .map_err(|e| e.to_string())?
        }
    } else {
        let mut count = 0;
        for (line, text) in code.split_terminator('\n').enumerate() {
            renderer.token(line, TokenType::Normal, text);
            count = line + 1;
        }
        count
    };
    if let Some(last) = line_count.checked_sub(1) {
        renderer.advance_to(last);
        renderer.close_line();
    }
    Ok((renderer.all_printable_ascii, renderer.last_nl_pos))
}

#[inline]
fn fmt_i64(buf: &mut [u8; 21], value: i64) -> &[u8] {
    let mut at = buf.len();
    let mut n = value.unsigned_abs();
    loop {
        at -= 1;
        *buf.at_mut(at) = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if value < 0 {
        at -= 1;
        *buf.at_mut(at) = b'-';
    }
    &buf[at..]
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Cell, ColWidth};

    #[test]
    fn a_cell_of_one_space_keeps_the_space_without_wrapping() {
        let row = Row {
            attr: Attr::default(),
            cells: vec![Cell {
                attr: Attr::default(),
                align: Alignment::AlignRight,
                row_span: 1,
                col_span: 1,
                content: vec![Block::Plain(vec![Inline::Space])],
            }],
        };
        let col_specs = [ColSpec {
            align: Alignment::AlignDefault,
            width: ColWidth::ColWidthDefault,
        }];
        let mut sink = Sink::new(None, usize::MAX);
        let mut buf = String::new();
        let inline = FastInlineConfig {
            wraps: false,
            can_nest: true,
            html5: true,
            in_link: false,
            in_cite: false,
            plain_fragment_ok: true,
        };
        let cfg = FillConfig {
            inline,
            limit: usize::MAX,
        };
        let batch = render_simple_rows(&mut sink, &mut buf, ("", ""), &[row], &col_specs, 0, cfg);
        assert_eq!(batch.done, 1);
        assert_eq!(
            sink.finish().as_deref(),
            Some("<tr>\n<td style=\"text-align: right;\"> </td>\n</tr>")
        );
    }

    #[test]
    fn fast_highlighted_block_keeps_following_closing_tag_in_wrap_lookahead() {
        let registry = Registry::embedded();
        let syntax = registry
            .lookup_classes(&["python"])
            .expect("embedded python syntax");
        let mut session = SliceSession::new(registry);
        let mut sink = Sink::new(Some(72), usize::MAX);
        let mut code_buf = String::new();
        sink.text_sized("<td>", 4);
        let res = write_highlighted_block_html5_fast(
            &mut sink,
            &mut code_buf,
            "cb1",
            "python",
            registry,
            syntax,
            &mut session,
            "a = 1\nb = 2",
            64,
        );
        assert!(res.is_ok());
        sink.text_sized("</td>", 5);
        let rendered = sink.finish().unwrap_or_default();
        assert!(
            rendered.starts_with(
                "<td><div class=\"sourceCode\" id=\"cb1\"><pre\nclass=\"sourceCode python\">"
            ),
            "unexpected wrapping: {rendered}"
        );
    }
}
