//! Helpers below the tree rules: the inline list with the join rules of
//! `pandoc-types`, the conversion of a text token to inlines, attributes and URLs.

use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Inline, QuoteType, Text};
use weavon_core::shared::text_from;
use weavon_core::{Extension, Extensions};
pub(crate) use weavon_html_reader_cold::special::{TextMode, read_integer, style_property};
use weavon_tagsoup::BorrowedAttr;

/// A list of inlines that joins neighbours as the `Inlines` monoid of
/// `pandoc-types` 1.23.1 does (`Text.Pandoc.Builder`, BSD-3-Clause).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Inlines(pub(crate) Vec<Inline>);

impl Inlines {
    #[inline]
    pub(crate) fn new() -> Self {
        Inlines(Vec::new())
    }

    /// Moves the items out directly without copying.
    #[inline]
    pub(crate) fn into_exact(self) -> Vec<Inline> {
        self.0
    }

    /// Drains the items into an exact-capacity vector, leaving `self.0` empty
    /// with its capacity intact for reuse in a scratch pool.
    #[inline]
    pub(crate) fn drain_exact(&mut self) -> Vec<Inline> {
        if self.0.is_empty() {
            return Vec::new();
        }
        let mut exact = Vec::with_capacity(self.0.len());
        exact.append(&mut self.0);
        exact
    }

    /// Trims leading and trailing spaces/soft breaks and drains the remaining
    /// items into an exact-capacity vector, leaving `self.0` empty with its
    /// capacity intact for reuse in a scratch pool.
    #[inline]
    pub(crate) fn drain_trimmed_exact(&mut self) -> Vec<Inline> {
        weavon_core::shared::drain_trimmed_exact(&mut self.0)
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Appends one inline and joins it with the last one where the monoid does.
    pub(crate) fn push(&mut self, inline: Inline) {
        let Some(last) = self.0.last_mut() else {
            self.0.push(inline);
            return;
        };
        match (last, inline) {
            (Inline::Space, Inline::Space)
            | (Inline::SoftBreak, Inline::Space | Inline::SoftBreak)
            | (Inline::LineBreak, Inline::Space | Inline::SoftBreak) => {}
            (last @ Inline::Space, Inline::SoftBreak) => *last = Inline::SoftBreak,
            (last @ (Inline::Space | Inline::SoftBreak), Inline::LineBreak) => {
                *last = Inline::LineBreak;
            }
            (Inline::Str(a), Inline::Str(b)) => a.push_str(&b),
            (Inline::Emph(a), Inline::Emph(b))
            | (Inline::Underline(a), Inline::Underline(b))
            | (Inline::Strong(a), Inline::Strong(b))
            | (Inline::Subscript(a), Inline::Subscript(b))
            | (Inline::Superscript(a), Inline::Superscript(b))
            | (Inline::Strikeout(a), Inline::Strikeout(b)) => a.extend(b),
            (_, inline) => self.0.push(inline),
        }
    }

    /// Appends a list, draining `other` in place so its buffer can be reused.
    /// Only the two inlines at the border can join.
    #[inline]
    pub(crate) fn append_from(&mut self, other: &mut Inlines) {
        let mut rest = other.0.drain(..);
        if let Some(first) = rest.next() {
            self.push(first);
            self.0.extend(rest);
        }
    }

    /// Moves the space at each end out of an element and appends directly to
    /// `out`, as Pandoc does for emphasis and links: `<b> x </b>` is a space,
    /// `Strong [x]` and a space. Leaves `self.0` empty with capacity intact.
    #[inline]
    pub(crate) fn push_wrapped_from(
        &mut self,
        out: &mut Inlines,
        wrap: impl FnOnce(Vec<Inline>) -> Inline,
    ) {
        let edge = |inline: Option<&Inline>| match inline {
            Some(Inline::Space) => Some(Inline::Space),
            Some(Inline::SoftBreak) => Some(Inline::SoftBreak),
            _ => None,
        };
        let left = edge(self.0.first());
        let right = edge(self.0.last());
        if let Some(left) = left {
            out.push(left);
        }
        out.push(wrap(self.drain_trimmed_exact()));
        if let Some(right) = right {
            out.push(right);
        }
    }

    /// Moves the space at each end out of an element, as Pandoc does for
    /// emphasis and links: `<b> x </b>` is a space, `Strong [x]` and a space.
    #[cfg(test)]
    pub(crate) fn wrap_extracting_spaces(
        mut self,
        wrap: impl FnOnce(Vec<Inline>) -> Inline,
    ) -> Self {
        let mut out = Inlines::new();
        self.push_wrapped_from(&mut out, wrap);
        out
    }
}

/// Returns true when the text has only white space.
#[inline]
pub(crate) fn is_blank(text: &str) -> bool {
    text.bytes().all(is_space_byte)
}

/// Converts a text token to inlines.
pub(crate) fn text_inlines(text: &str, mode: TextMode, extensions: Extensions, out: &mut Inlines) {
    quoted_text_inlines(text, mode, extensions, None, out);
}

/// Converts a text token inside a quotation of the kind `context`. A
/// quotation mark of that kind does not open a quotation there.
pub(crate) fn quoted_text_inlines(
    text: &str,
    mode: TextMode,
    extensions: Extensions,
    context: Option<QuoteType>,
    out: &mut Inlines,
) {
    if mode != TextMode::Pre && !text.is_empty() && is_blank(text) {
        out.push(space_inline(text.as_bytes()));
    } else if plain_gaps(text, mode, extensions).is_none() {
        weavon_html_reader_cold::special::convert_text_cold(
            text, mode, extensions, context, &mut out.0,
        );
    } else if mode == TextMode::Pre {
        push_preserved(text, out);
    } else {
        let bytes = text.as_bytes();
        let first = space_end(bytes, 0);
        if first > 0 {
            out.push(space_inline(bytes.at(..first)));
            push_words(text, first, &mut out.0);
        } else if !text.is_empty() {
            let end = word_end(bytes, 0);
            out.push(Inline::Str(Text::new(text.at(..end))));
            push_words(text, end, &mut out.0);
        }
    }
}

pub(crate) fn is_plain_word(text: &str, extensions: Extensions) -> bool {
    !text.is_empty() && plain_gaps(text, TextMode::Normal, extensions) == Some(0)
}

fn plain_gaps(text: &str, mode: TextMode, extensions: Extensions) -> Option<usize> {
    let bytes = text.as_bytes();
    let (chunks, tail) = bytes.as_chunks::<8>();
    let (mut gaps, mut c2, mut last) = (0, 0, 0);
    for chunk in chunks {
        let lanes = u64::from_le_bytes(*chunk);
        let spaces = bytes_below(lanes, b' ' + 1);
        let starts = spaces & !(spaces << 8 | last >> 56);
        last = spaces;
        gaps += ((starts >> 7).wrapping_mul(LANES) >> 56) as usize;
        c2 |= bytes_below(lanes ^ (0xC2 * LANES), 1);
    }
    for &byte in tail {
        gaps += usize::from(byte <= b' ');
        c2 |= u64::from(byte == 0xC2);
    }
    // The encoding of U+0080 to U+009F starts with C2.
    let is_legacy = |pair: &[u8]| matches!(pair, [0xC2, 0x80..=0x9F]);
    if c2 != 0 && mode != TextMode::Attribute && bytes.windows(2).any(is_legacy) {
        return None;
    }
    let smart = extensions.contains(Extension::Smart);
    let dollars = extensions.contains(Extension::TexMathDollars);
    let backslash = extensions.contains(Extension::TexMathSingleBackslash)
        || extensions.contains(Extension::TexMathDoubleBackslash)
        || extensions.contains(Extension::RawTex);
    let is_special = |index: usize, byte: u8| match byte {
        b'$' => dollars,
        b'\\' => backslash,
        b'\'' | b'"' => smart,
        b'-' => smart && bytes.get(index + 1) == Some(&b'-'),
        b'.' => smart && bytes.get(index + 1..index + 3) == Some(b".."),
        _ => false,
    };
    if (smart || dollars || backslash) && bytes.iter().enumerate().any(|(i, &b)| is_special(i, b)) {
        return None;
    }
    Some(gaps)
}

const LANES: u64 = 0x0101_0101_0101_0101;

#[inline(always)]
fn bytes_below(lanes: u64, limit: u8) -> u64 {
    let high_bits = LANES << 7;
    let not_below = (lanes & !high_bits) + LANES * u64::from(0x80 - limit);
    !(not_below | lanes) & high_bits
}

#[inline]
pub(crate) fn find_any<const N: usize>(
    bytes: &[u8],
    needles: [u8; N],
    accepts: impl Fn(usize) -> bool,
) -> Option<usize> {
    let (chunks, tail) = bytes.as_chunks::<8>();
    for (chunk, start) in chunks.iter().zip((0..).step_by(8)) {
        let lanes = u64::from_le_bytes(*chunk);
        let equal = needles.map(|needle| bytes_below(lanes ^ (LANES * u64::from(needle)), 1));
        let mut found = equal.iter().fold(0, |all, lanes| all | lanes);
        while found != 0 {
            let index = start + found.trailing_zeros() as usize / 8;
            if accepts(index) {
                return Some(index);
            }
            found &= found - 1;
        }
    }
    (bytes.len() - tail.len()..)
        .zip(tail)
        .find(|&(index, byte)| needles.contains(byte) && accepts(index))
        .map(|(index, _)| index)
}

#[inline(always)]
fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

#[inline(always)]
fn word_end(bytes: &[u8], mut index: usize) -> usize {
    while let Some(chunk) = bytes.get(index..).and_then(<[u8]>::first_chunk) {
        let low = bytes_below(u64::from_le_bytes(*chunk), b' ' + 1);
        if low == 0 {
            index += 8;
            continue;
        }
        index += low.trailing_zeros() as usize / 8;
        if bytes.get(index).copied().is_some_and(is_space_byte) {
            return index;
        }
        index += 1;
    }
    while bytes.get(index).is_some_and(|&byte| !is_space_byte(byte)) {
        index += 1;
    }
    index
}

#[inline(always)]
fn space_end(bytes: &[u8], mut index: usize) -> usize {
    while bytes.get(index).copied().is_some_and(is_space_byte) {
        index += 1;
    }
    index
}

#[inline(always)]
fn space_inline(run: &[u8]) -> Inline {
    if run.iter().any(|byte| matches!(byte, b'\n' | b'\r')) {
        Inline::SoftBreak
    } else {
        Inline::Space
    }
}

#[cfg_attr(weavon_dist, optimize(speed))]
fn push_words(text: &str, mut index: usize, out: &mut Vec<Inline>) {
    let bytes = text.as_bytes();
    loop {
        if let Some([b' ', b'!'..=0xFF]) = bytes.get(index..index + 2) {
            out.push(Inline::Space);
            index += 1;
        } else {
            let start = index;
            index = space_end(bytes, start);
            if index > start {
                out.push(space_inline(bytes.at(start..index)));
            }
        }
        let end = word_end(bytes, index);
        match text.get(index..end) {
            Some(word) if !word.is_empty() => out.push(Inline::Str(Text::new(word))),
            _ => return,
        }
        index = end;
    }
}

fn push_preserved(text: &str, out: &mut Inlines) {
    let mut lines = text.split('\n');
    let mut line = lines.next();
    while let Some(words) = line {
        if !words.is_empty() {
            let mut word = Text::with_capacity(words.len());
            for (index, part) in words.split(' ').enumerate() {
                if index > 0 {
                    word.push('\u{a0}');
                }
                word.push_str(part);
            }
            out.push(Inline::Str(word));
        }
        line = lines.next();
        if line.is_some() {
            out.push(Inline::LineBreak);
        }
    }
}

#[cfg_attr(weavon_dist, optimize(speed))]
pub(crate) fn plain_words_trimmed_edges(
    text: &str,
    mode: TextMode,
    extensions: Extensions,
) -> Option<(Option<Inline>, Vec<Inline>, Option<Inline>)> {
    if mode == TextMode::Pre {
        return None;
    }
    let gaps = plain_gaps(text, mode, extensions)?;
    if gaps == 0 && !text.is_empty() {
        return Some((None, vec![Inline::Str(Text::new(text))], None));
    }
    let bytes = text.as_bytes();
    let start = space_end(bytes, 0);
    let mut end = bytes.len();
    while end > start && is_space_byte(bytes.copy_at(end - 1)) {
        end -= 1;
    }
    let edge = |run: &[u8]| (!run.is_empty()).then(|| space_inline(run));
    let left = edge(bytes.at(..start));
    if start == end {
        return Some((left.clone(), Vec::new(), left));
    }
    let mut words = Vec::with_capacity(2 * gaps + 1);
    push_words(text.at(..end), start, &mut words);
    Some((left, words, edge(bytes.at(end..))))
}

/// The attribute names of HTML that keep a `data-` prefix: Pandoc removes the
/// prefix from each other name. The list is sorted. Found with the oracle.
#[rustfmt::skip]
const HTML_ATTRIBUTES: &[&str] = &[
    "abbr", "accept", "accept-charset", "accesskey", "action", "align", "alink", "allow",
    "allowfullscreen", "alt", "archive", "as", "async", "autocapitalize", "autocomplete",
    "autofocus", "autoplay", "axis", "background", "bgcolor", "border", "cellpadding",
    "cellspacing", "char", "charoff", "charset", "checked", "cite", "class", "classid", "clear",
    "code", "codebase", "codetype", "color", "cols", "colspan", "compact", "content",
    "contenteditable", "controls", "coords", "crossorigin", "data", "datetime", "declare",
    "decoding", "default", "defer", "dir", "dirname", "disabled", "download", "draggable",
    "enctype", "enterkeyhint", "face", "for", "form", "formaction", "formenctype", "formmethod",
    "formnovalidate", "formtarget", "frame", "frameborder", "headers", "height", "hidden", "high",
    "href", "hreflang", "hspace", "http-equiv", "id", "inputmode", "integrity", "is", "ismap",
    "itemid", "itemprop", "itemref", "itemscope", "itemtype", "kind", "label", "lang", "language",
    "link", "list", "loading", "longdesc", "loop", "low", "manifest", "marginheight",
    "marginwidth", "max", "maxlength", "media", "method", "min", "minlength", "multiple", "muted",
    "name", "nohref", "nomodule", "nonce", "noresize", "noshade", "novalidate", "nowrap", "object",
    "onabort", "onblur", "onchange", "onclick", "ondblclick", "onerror", "onfocus", "onkeydown",
    "onkeypress", "onkeyup", "onload", "onmousedown", "onmousemove", "onmouseout", "onmouseover",
    "onmouseup", "onreset", "onselect", "onsubmit", "onunload", "open", "optimum", "pattern",
    "ping", "placeholder", "playsinline", "poster", "preload", "profile", "prompt", "readonly",
    "referrerpolicy", "rel", "required", "rev", "reversed", "role", "rows", "rowspan", "rules",
    "sandbox", "scheme", "scope", "scrolling", "selected", "shape", "size", "sizes", "slot",
    "span", "spellcheck", "src", "srcdoc", "srclang", "srcset", "standby", "start", "step",
    "style", "summary", "tabindex", "target", "text", "title", "translate", "type",
    "typemustmatch", "usemap", "valign", "value", "valuetype", "version", "vlink", "vspace",
    "width", "wrap",
];

/// Cleaned attribute `(name, value)` pairs borrowed from the token stream.
///
/// Up to four attributes live inline on the stack with zero heap allocations.
pub(crate) enum CleanAttrs<'a> {
    Inline {
        items: [(&'a str, &'a str); 4],
        len: usize,
    },
    Heap(Vec<(&'a str, &'a str)>),
}

impl<'a> CleanAttrs<'a> {
    #[inline]
    pub(crate) fn new() -> Self {
        Self::Inline {
            items: [("", ""); 4],
            len: 0,
        }
    }

    #[inline]
    pub(crate) fn as_slice(&self) -> &[(&'a str, &'a str)] {
        match self {
            Self::Inline { items, len } => items.get(..*len).unwrap_or_default(),
            Self::Heap(vec) => vec.as_slice(),
        }
    }

    #[inline]
    fn push(&mut self, item: (&'a str, &'a str)) {
        match self {
            Self::Inline { items, len } => {
                if let Some(slot) = items.get_mut(*len) {
                    *slot = item;
                    *len += 1;
                } else {
                    let mut vec = Vec::with_capacity(8);
                    vec.extend_from_slice(items.at(..*len));
                    vec.push(item);
                    *self = Self::Heap(vec);
                }
            }
            Self::Heap(vec) => vec.push(item),
        }
    }
}

impl<'a> std::ops::Deref for CleanAttrs<'a> {
    type Target = [(&'a str, &'a str)];

    #[inline]
    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

#[inline]
fn clean_attr_key(key: &str) -> &str {
    match key.strip_prefix("data-") {
        Some(rest) if !weavon_ast::is_name!(rest, in HTML_ATTRIBUTES) => rest,
        None if key == "xml:lang" => "lang",
        _ => key,
    }
}

/// Maps the attribute names as Pandoc does and keeps the first of each name.
#[inline]
#[cfg(test)]
pub(crate) fn clean_attributes<'a>(raw: &'a [BorrowedAttr<'a>]) -> CleanAttrs<'a> {
    match raw {
        [] => CleanAttrs::new(),
        [(k, v)] => CleanAttrs::Inline {
            items: [
                (clean_attr_key(k.as_ref()), v.as_ref()),
                ("", ""),
                ("", ""),
                ("", ""),
            ],
            len: 1,
        },
        _ => clean_attributes_iter(raw.iter().map(|(k, v)| (k.as_ref(), v.as_ref()))),
    }
}

/// Maps compact attribute names as Pandoc does and keeps the first of each name.
#[inline]
pub(crate) fn clean_compact_attributes<'a>(
    input: &'a str,
    tokens: &'a weavon_tagsoup::CompactTokens,
    raw: &[weavon_tagsoup::CompactAttr],
) -> CleanAttrs<'a> {
    match raw {
        [] => CleanAttrs::new(),
        [a] => CleanAttrs::Inline {
            items: [
                (
                    clean_attr_key(tokens.resolve(input, a.key)),
                    tokens.resolve(input, a.value),
                ),
                ("", ""),
                ("", ""),
                ("", ""),
            ],
            len: 1,
        },
        _ => clean_attributes_iter(
            raw.iter()
                .map(|a| (tokens.resolve(input, a.key), tokens.resolve(input, a.value))),
        ),
    }
}

/// Maps attribute names from an iterator as Pandoc does and keeps the first of each name.
pub(crate) fn clean_attributes_iter<'a>(
    raw: impl Iterator<Item = (&'a str, &'a str)>,
) -> CleanAttrs<'a> {
    let mut out = CleanAttrs::new();
    let mut seen_bits = 0u64;
    let mut seen: Option<std::collections::HashSet<&'a str>> = None;
    for (key, value) in raw {
        let name = clean_attr_key(key);
        let first = name.bytes().next().unwrap_or_default();
        let bit = 1u64 << ((usize::from(first) + name.len() * 7) % 64);
        let is_new = match &mut seen {
            Some(set) => set.insert(name),
            None => {
                let known = out.as_slice();
                let is_new = seen_bits & bit == 0 || known.iter().all(|(known, _)| *known != name);
                if is_new && known.len() >= 8 {
                    let mut set: std::collections::HashSet<_> =
                        known.iter().map(|(known, _)| *known).collect();
                    set.insert(name);
                    seen = Some(set);
                }
                is_new
            }
        };
        if is_new {
            seen_bits |= bit;
            out.push((name, value));
        }
    }
    out
}

/// Key/value access for raw or cleaned attribute slices.
pub(crate) trait AttrPair {
    fn key(&self) -> &str;
    fn value(&self) -> &str;
}

impl AttrPair for BorrowedAttr<'_> {
    #[inline]
    fn key(&self) -> &str {
        self.0.as_ref()
    }

    #[inline]
    fn value(&self) -> &str {
        self.1.as_ref()
    }
}

impl AttrPair for (&str, &str) {
    #[inline]
    fn key(&self) -> &str {
        self.0
    }

    #[inline]
    fn value(&self) -> &str {
        self.1
    }
}

/// Returns the value of an attribute.
pub(crate) fn attribute<'a, P: AttrPair>(attributes: &'a [P], name: &str) -> Option<&'a str> {
    attributes
        .iter()
        .find(|pair| pair.key() == name)
        .map(AttrPair::value)
}

/// Makes the attributes of a tree element from cleaned attributes.
pub(crate) fn to_attr(attributes: &[(&str, &str)]) -> Attr {
    to_attr_excluding(attributes, &[])
}

/// Makes the attributes of a tree element from cleaned attributes, skipping any
/// key listed in `exclude` without allocating or cloning it.
pub(crate) fn to_attr_excluding(attributes: &[(&str, &str)], exclude: &[&str]) -> Attr {
    if attributes.is_empty() {
        return Attr::default();
    }
    let mut id: Option<&str> = None;
    let mut name: Option<&str> = None;
    let mut classes: Vec<Text> = Vec::new();
    let mut epub_types: Option<&str> = None;
    let mut rest = Vec::new();
    for (index, &(key, value)) in attributes.iter().enumerate() {
        match key {
            "id" => id = Some(value),
            "name" => name = Some(value),
            "class" => classes = class_list(value),
            _ => {
                if key == "epub:type" {
                    epub_types = Some(value);
                }
                if !exclude.contains(&key) {
                    if rest.is_empty() {
                        rest = Vec::with_capacity(attributes.len() - index);
                    }
                    rest.push((text_from(key), text_from(value)));
                }
            }
        }
    }
    if let Some(types) = epub_types {
        classes.extend(types.split_whitespace().map(Text::new));
    }
    Attr::new(id.or(name).unwrap_or_default(), classes, rest)
}

/// Makes the attributes of a heading. Its `name` is no identifier, and its
/// `epub:type` values are no classes.
pub(crate) fn to_heading_attr(attributes: &[(&str, &str)]) -> Attr {
    let rest = attributes
        .iter()
        .filter(|(key, _)| !weavon_ast::is_name!(*key, "id" | "class"))
        .map(|(key, value)| (text_from(key), text_from(value)));
    Attr::new(
        attribute(attributes, "id").unwrap_or_default(),
        class_list(attribute(attributes, "class").unwrap_or_default()),
        rest.collect(),
    )
}

fn class_list(value: &str) -> Vec<Text> {
    if !value.is_ascii() {
        return value.split_whitespace().map(Text::new).collect();
    }
    if value.is_empty() {
        return Vec::new();
    }
    let mut classes = Vec::with_capacity(4);
    let mut rest = value;
    loop {
        // The white space characters of ASCII, as `char::is_whitespace` has them.
        let end = rest.bytes().position(|b| matches!(b, b'\t'..=b'\r' | b' '));
        let (class, after) = rest.split_at(end.unwrap_or(rest.len()));
        if !class.is_empty() {
            classes.push(text_from(class));
        }
        match after.get(1..) {
            Some(after) => rest = after,
            None => return classes,
        }
    }
}

const URL_BYTES: [u64; 4] = {
    let mut kept = [0; 4];
    let mut byte = 0x21;
    while byte < 0x80 {
        if !matches!(
            byte as u8,
            b'<' | b'>' | b'|' | b'"' | b'{' | b'}' | b'[' | b']' | b'^' | b'`'
        ) {
            kept[byte / 64] |= 1 << (byte % 64);
        }
        byte += 1;
    }
    kept
};

/// Escapes the characters that Pandoc escapes in a URL.
pub(crate) fn escape_uri(url: &str) -> Text {
    let is_kept = |byte: u8| URL_BYTES.copy_at(usize::from(byte / 64)) >> (byte % 64) & 1 != 0;
    if url.bytes().all(is_kept) {
        return text_from(url);
    }
    weavon_html_reader_cold::special::escape_uri_cold(url)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inlines(text: &str, extensions: &[Extension]) -> Vec<Inline> {
        let mut out = Inlines::new();
        text_inlines(
            text,
            TextMode::Normal,
            Extensions::from_list(extensions),
            &mut out,
        );
        out.into_exact()
    }

    fn word(text: &str) -> Inline {
        Inline::Str(weavon_ast::Text::new(text))
    }

    fn short_texts() -> Vec<String> {
        let pieces = [
            "a", "é", " ", "\t", "\n", "\r", "\u{1}", "\u{a0}", "\u{85}", "\"", "--", "...", "$",
            "\\",
        ];
        let add = |text: &String| pieces.map(|piece| format!("{text}{piece}"));
        let mut layer = vec![String::new()];
        let mut texts = layer.clone();
        for _ in 0..4 {
            layer = layer.iter().flat_map(add).collect();
            texts.extend_from_slice(&layer);
        }
        let long: Vec<String> = texts.iter().map(|text| format!("abcdefgh{text}")).collect();
        texts.extend(long);
        texts
    }

    const MODES: [TextMode; 3] = [TextMode::Normal, TextMode::Pre, TextMode::Attribute];

    fn extension_sets() -> [Extensions; 4] {
        let set = Extensions::from_list;
        [
            set(&[]),
            set(&[Extension::Smart]),
            set(&[Extension::TexMathDollars]),
            set(&[Extension::RawTex]),
        ]
    }

    /// Pandoc reads a carriage return as a soft break in a plain text and as a
    /// space in a text that the general conversion must read.
    #[test]
    fn plain_text_gives_the_inlines_of_the_general_conversion() {
        for text in short_texts() {
            for mode in MODES {
                if mode != TextMode::Pre && text.contains('\r') {
                    continue;
                }
                for extensions in extension_sets() {
                    let mut out = Inlines::new();
                    text_inlines(&text, mode, extensions, &mut out);
                    let mut general = Vec::new();
                    weavon_html_reader_cold::special::convert_text_cold(
                        &text,
                        mode,
                        extensions,
                        None,
                        &mut general,
                    );
                    assert_eq!(out.0, general, "{text:?}");
                }
            }
        }
    }

    #[test]
    fn the_text_of_an_element_keeps_the_space_at_each_end_apart() {
        for text in short_texts() {
            for mode in MODES {
                for extensions in extension_sets() {
                    let Some((left, words, right)) =
                        plain_words_trimmed_edges(&text, mode, extensions)
                    else {
                        continue;
                    };
                    let mut whole = Inlines::new();
                    text_inlines(&text, mode, extensions, &mut whole);
                    let mut expected = Inlines::new();
                    whole.push_wrapped_from(&mut expected, Inline::Emph);
                    let found: Vec<Inline> = left
                        .into_iter()
                        .chain([Inline::Emph(words)])
                        .chain(right)
                        .collect();
                    assert_eq!(found, expected.0, "{text:?}");
                }
            }
        }
    }

    #[test]
    fn splits_text_at_spaces_and_newlines() {
        assert_eq!(
            inlines("tab\there  nl\n\n  two \u{c} \u{a0}", &[]),
            vec![
                word("tab"),
                Inline::Space,
                word("here"),
                Inline::Space,
                word("nl"),
                Inline::SoftBreak,
                word("two"),
                Inline::Space,
                word("\u{c}"),
                Inline::Space,
                word("\u{a0}"),
            ]
        );
    }

    #[test]
    fn joins_neighbours_as_the_builder_does() {
        let mut list = Inlines::new();
        for inline in [
            word("a"),
            word("b"),
            Inline::Space,
            Inline::LineBreak,
            Inline::Space,
            Inline::Strikeout(vec![word("s")]),
            Inline::Strikeout(vec![word("k")]),
            Inline::SoftBreak,
            Inline::Space,
        ] {
            list.push(inline);
        }
        assert_eq!(
            list.0,
            vec![
                word("ab"),
                Inline::LineBreak,
                Inline::Strikeout(vec![word("s"), word("k")]),
                Inline::SoftBreak,
            ]
        );
    }

    #[test]
    fn extracts_spaces_from_an_element() {
        let content = Inlines(vec![Inline::Space, word("x"), Inline::SoftBreak]);
        assert_eq!(
            content.wrap_extracting_spaces(Inline::Strong).0,
            vec![
                Inline::Space,
                Inline::Strong(vec![word("x")]),
                Inline::SoftBreak
            ]
        );
        let only_space = Inlines(vec![Inline::Space]);
        assert_eq!(
            only_space.wrap_extracting_spaces(Inline::Emph).0,
            vec![Inline::Space, Inline::Emph(vec![]), Inline::Space]
        );
    }

    #[test]
    fn cleans_attributes() {
        let raw: Vec<BorrowedAttr<'_>> = [
            ("data-foo", "1"),
            ("data-id", "2"),
            ("xml:lang", "en"),
            ("lang", "de"),
            ("id", "a"),
            ("id", "b"),
            ("class", " x  y "),
        ]
        .iter()
        .map(|&(key, value)| {
            (
                std::borrow::Cow::Borrowed(key),
                std::borrow::Cow::Borrowed(value),
            )
        })
        .collect();
        let clean = clean_attributes(&raw);
        let attr = to_attr(&clean);
        assert_eq!(attr.id, "a");
        assert_eq!(attr.classes, vec!["x", "y"]);
        assert_eq!(
            attr.attributes,
            vec![
                (Text::new("foo"), Text::new("1")),
                (Text::new("data-id"), Text::new("2")),
                (Text::new("lang"), Text::new("en")),
            ]
        );
    }
}
