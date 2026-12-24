use super::task::Task;
use super::{Encode, Out, write_string_bytes};
use crate::{Attr, Block, Caption, Inline, Target};

const FIGURE_BLOCKS_ATTR: &str = "weavon-figure-blocks";

enum AltMode {
    Omit,
    Empty,
    Text(String),
}

struct SimpleFigure<'a> {
    img_attr: &'a Attr,
    target: &'a Target,
    caption: &'a [Inline],
    alt: AltMode,
    blocks_mode: Option<&'static str>,
}

/// Converts `inlines` to a plain `alt` string only when `words(&alt)` in the
/// 1.22 compat upgrader reconstructs `inlines` losslessly.
fn lossless_alt_text(inlines: &[Inline]) -> Option<String> {
    let mut out = String::new();
    let mut prev_was_space = false;
    let mut prev_was_str = false;
    for inline in inlines {
        match inline {
            Inline::Space => {
                if prev_was_space {
                    return None;
                }
                out.push(' ');
                prev_was_space = true;
                prev_was_str = false;
            }
            Inline::Str(text) => {
                if prev_was_str || text.is_empty() || text.contains([' ', '\t', '\n', '\r']) {
                    return None;
                }
                out.push_str(text);
                prev_was_space = false;
                prev_was_str = true;
            }
            _ => return None,
        }
    }
    Some(out)
}

/// Checks whether a `Block::Figure` qualifies for a 100% lossless Pandoc 2
/// implicit-figure downgrade.
fn simple_figure_v1_22<'a>(
    fig_attr: &'a Attr,
    caption: &'a Caption,
    body: &'a [Block],
) -> Option<SimpleFigure<'a>> {
    if !fig_attr.classes.is_empty() {
        return None;
    }
    match fig_attr.attributes.as_slice() {
        [] => {}
        [(k, _)] if k == "latex-placement" => {}
        _ => return None,
    }
    if caption.short.is_some() {
        return None;
    }
    let (cap_inlines, cap_is_para): (&'a [Inline], bool) = match caption.long.as_slice() {
        [] => (&[], false),
        [Block::Plain(inlines)] if !inlines.is_empty() => (inlines.as_slice(), false),
        [Block::Para(inlines)] if !inlines.is_empty() => (inlines.as_slice(), true),
        _ => return None,
    };
    let (inlines, body_is_para) = match body {
        [Block::Plain(inlines)] => (inlines, false),
        [Block::Para(inlines)] => (inlines, true),
        _ => return None,
    };
    let [Inline::Image(image)] = inlines.as_slice() else {
        return None;
    };
    let img_attr = &image.0;
    if !img_attr.id.is_empty()
        || img_attr
            .attributes
            .iter()
            .any(|(k, _)| k == "alt" || k == "latex-placement" || k == FIGURE_BLOCKS_ATTR)
    {
        return None;
    }
    let description = image.1.as_slice();
    let alt = if description == cap_inlines {
        AltMode::Omit
    } else if description.is_empty() {
        AltMode::Empty
    } else {
        AltMode::Text(lossless_alt_text(description)?)
    };
    let blocks_mode = match (cap_is_para, body_is_para) {
        (false, false) => None,
        (true, true) => Some("para,para"),
        (true, false) => Some("para,plain"),
        (false, true) => Some("plain,para"),
    };
    Some(SimpleFigure {
        img_attr,
        target: &image.2,
        caption: cap_inlines,
        alt,
        blocks_mode,
    })
}

/// Encodes a `Block::Figure` as Pandoc 1.22 JSON (either a lossless implicit
/// figure `Para([Image(...)])` or a `Div` with class `figure`).
pub(super) fn encode_figure_v1_22<'a>(
    fig_attr: &'a Attr,
    caption: &'a Caption,
    body: &'a [Block],
    stack: &mut Vec<Task<'a>>,
    out: &mut Out,
) {
    if let Some(simple) = simple_figure_v1_22(fig_attr, caption, body) {
        out.extend_from_slice(b"{\"t\":\"Para\",\"c\":[{\"t\":\"Image\",\"c\":[[");
        write_string_bytes(out, &fig_attr.id);
        out.push(b',');
        simple.img_attr.classes.write_to(out);
        out.extend_from_slice(b",[");
        let mut first_kv = true;
        for (k, v) in &simple.img_attr.attributes {
            if !first_kv {
                out.push(b',');
            }
            first_kv = false;
            out.push(b'[');
            write_string_bytes(out, k);
            out.push(b',');
            write_string_bytes(out, v);
            out.push(b']');
        }
        if let Some((_, placement)) = fig_attr.attributes.first() {
            if !first_kv {
                out.push(b',');
            }
            first_kv = false;
            out.extend_from_slice(b"[\"latex-placement\",");
            write_string_bytes(out, placement);
            out.push(b']');
        }
        match &simple.alt {
            AltMode::Omit => {}
            AltMode::Empty => {
                if !first_kv {
                    out.push(b',');
                }
                first_kv = false;
                out.extend_from_slice(b"[\"alt\",\"\"]");
            }
            AltMode::Text(alt) => {
                if !first_kv {
                    out.push(b',');
                }
                first_kv = false;
                out.extend_from_slice(b"[\"alt\",");
                write_string_bytes(out, alt);
                out.push(b']');
            }
        }
        if let Some(blocks_mode) = simple.blocks_mode {
            if !first_kv {
                out.push(b',');
            }
            out.extend_from_slice(b"[\"weavon-figure-blocks\",\"");
            out.extend_from_slice(blocks_mode.as_bytes());
            out.extend_from_slice(b"\"]");
        }
        out.extend_from_slice(b"]],");
        stack.push(Task::Lit(b"]}]}"));
        stack.push(Task::PrefixedTarget(simple.target));
        stack.push(Task::Lit(b","));
        stack.push(Task::Inlines(simple.caption));
    } else {
        out.extend_from_slice(b"{\"t\":\"Div\",\"c\":[[");
        write_string_bytes(out, &fig_attr.id);
        out.extend_from_slice(b",[");
        let mut has_figure_class = false;
        for (i, class) in fig_attr.classes.iter().enumerate() {
            if i > 0 {
                out.push(b',');
            }
            if class == "figure" {
                has_figure_class = true;
            }
            write_string_bytes(out, class);
        }
        if !has_figure_class {
            if !fig_attr.classes.is_empty() {
                out.push(b',');
            }
            out.extend_from_slice(b"\"figure\"");
        }
        out.extend_from_slice(b"],");
        fig_attr.attributes.write_to(out);
        out.extend_from_slice(b"],[");
        let has_body = !body.is_empty();
        let has_long = !caption.long.is_empty();
        stack.push(Task::Lit(b"]]}"));
        if has_long {
            stack.push(Task::BlocksFrom(&caption.long, 0));
            if has_body {
                stack.push(Task::Lit(b","));
            }
        }
        if has_body {
            stack.push(Task::BlocksFrom(body, 0));
        }
    }
}
