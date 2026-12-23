use super::{Doc, blankline, cr, literal_static};

/// Makes a document from a pattern.
///
/// A line end in `pattern` is [`cr`], and two line ends are [`blankline`].
/// Each `{}` is the next document of `docs`. The other text is literal.
/// A `{}` after the last document adds nothing.
///
/// ```
/// use weavon_layout::{blankline, cr, literal, pattern, text};
///
/// assert_eq!(
///     pattern("\\start\n{}\n\\stop\n\n", [literal("body")]),
///     text("\\start") + cr() + literal("body") + cr() + text("\\stop") + blankline()
/// );
/// ```
pub fn pattern<const N: usize>(pattern: &'static str, docs: [Doc; N]) -> Doc {
    let mut docs = docs;
    fill(pattern, &mut docs)
}

fn fill(mut rest: &'static str, docs: &mut [Doc]) -> Doc {
    let mut docs = docs.iter_mut();
    let mut out = Doc::default();
    let mut end = 0;
    loop {
        let (mark, doc) = match rest.as_bytes().get(end..).unwrap_or_default() {
            [b'\n', b'\n', ..] => (2, blankline()),
            [b'\n', ..] => (1, cr()),
            [b'{', b'}', ..] => (2, docs.next().map(std::mem::take).unwrap_or_default()),
            [_, _, ..] => {
                end += 1;
                continue;
            }
            _ => return out + literal_static(rest),
        };
        let (text, marked) = rest.split_at(end);
        if !text.is_empty() {
            out += literal_static(text);
        }
        out += doc;
        rest = marked.get(mark..).unwrap_or_default();
        end = 0;
    }
}
