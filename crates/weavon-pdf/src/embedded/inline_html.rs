//! Inline HTML in the embedded engine.
//!
//! The layout reads the raw HTML inlines of each inline list as style
//! changes: an open tag changes the style of the inlines after it, and the
//! matching close tag restores it. The supported tags are `<sup>`, `<sub>`,
//! `<u>`, `<ins>`, `<b>`, `<strong>`, `<i>`, `<em>`, `<s>`, `<del>`,
//! `<strike>`, `<mark>`, `<small>`, `<kbd>`, `<code>`, `<a href>` and
//! `<span style="...">`, `<br>` is a line break, and `<img src alt width
//! height>` is an image. Other raw HTML gives the warning
//! `W_PDF_RAW_HTML_IGNORED`. The pass needs no copy of the document.

use weavon_ast::{Attr, Text};
use weavon_tagsoup::{TokenKind, escape_into, tokenize};

/// Returns `true` for a raw format that is HTML.
pub(super) fn is_html(format: &str) -> bool {
    matches!(
        format.to_ascii_lowercase().as_str(),
        "html" | "html4" | "html5"
    )
}

/// The style change of a supported tag.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Tag {
    Sup,
    Sub,
    Underline,
    Bold,
    Italic,
    Strike,
    /// `<ruby>` container for East Asian phonetic annotations.
    Ruby,
    /// `<rb>` ruby base segment.
    RubyBase,
    /// `<rt>` ruby annotation text drawn above the base.
    RubyText,
    /// `<rp>` fallback parentheses hidden when ruby rendering is supported.
    RubyParen,
    /// A span with classes and a `style` attribute, for example `mark`.
    Span(Attr),
    /// `<a href>` link.
    Link(String),
}

/// One event of raw HTML.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Event {
    /// A supported open tag, by its lowercase name.
    Open(String, Tag),
    Close(String),
    Break,
    Text(Text),
    /// `<img src alt width height>`.
    Image {
        attr: Attr,
        alt: String,
        src: String,
    },
    /// A tag that the engine does not support.
    Ignored(String),
}

/// A paragraph-sized part of a raw HTML block.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum BlockPart {
    /// Inline HTML of a paragraph.
    Para(String),
    /// Inline HTML of a caption paragraph.
    Caption(String),
}

impl BlockPart {
    /// The inline HTML of this part.
    pub(super) fn html(&self) -> &str {
        match self {
            BlockPart::Para(html) | BlockPart::Caption(html) => html,
        }
    }

    /// Returns `true` for a caption paragraph.
    pub(super) fn is_caption(&self) -> bool {
        matches!(self, BlockPart::Caption(_))
    }
}

fn classify(name: &str, attrs: &[(Text, Text)]) -> Option<Tag> {
    let class = |name: &str| Tag::Span(Attr::new("", vec![name.into()], vec![]));
    Some(match name {
        "sup" => Tag::Sup,
        "sub" => Tag::Sub,
        "u" | "ins" => Tag::Underline,
        "b" | "strong" => Tag::Bold,
        "i" | "em" | "cite" | "var" => Tag::Italic,
        "s" | "del" | "strike" => Tag::Strike,
        "ruby" => Tag::Ruby,
        "rb" => Tag::RubyBase,
        "rt" => Tag::RubyText,
        "rp" => Tag::RubyParen,
        "mark" => class("mark"),
        "small" => class("small"),
        "kbd" | "code" | "samp" | "tt" => class("kbd"),
        "a" => Tag::Link(
            attrs
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case("href"))
                .map(|(_, value)| value.to_string())
                .unwrap_or_default(),
        ),
        "span" => {
            let mut attr = Attr::default();
            for (key, value) in attrs {
                match key.to_ascii_lowercase().as_str() {
                    "class" => attr
                        .classes
                        .extend(value.split_whitespace().map(Text::from)),
                    "style" => attr.attributes.push(("style".into(), value.clone())),
                    _ => {}
                }
            }
            Tag::Span(attr)
        }
        _ => return None,
    })
}

/// Returns the events of a raw HTML inline.
pub(super) fn events(html: &str) -> Vec<Event> {
    let mut out = Vec::new();
    for token in tokenize(html) {
        match token.kind {
            TokenKind::Open(name, attrs) => {
                let name = name.to_ascii_lowercase().to_string();
                if name == "br" {
                    out.push(Event::Break);
                } else if name == "img" {
                    out.push(image_event(&attrs));
                } else if let Some(tag) = classify(&name, &attrs) {
                    out.push(Event::Open(name, tag));
                } else {
                    out.push(Event::Ignored(name));
                }
            }
            TokenKind::Close(name) => {
                let name = name.to_ascii_lowercase().to_string();
                if name == "br" || name == "img" {
                    continue;
                }
                if classify(&name, &[]).is_some() {
                    out.push(Event::Close(name));
                } else {
                    out.push(Event::Ignored(name));
                }
            }
            TokenKind::Text(text) => out.push(Event::Text(text)),
            TokenKind::Comment(_) => {}
        }
    }
    out
}

/// Reads an `<img>` tag: its source and alt text, and the attributes that
/// size it.
fn image_event(attrs: &[(Text, Text)]) -> Event {
    let mut attr = Attr::default();
    let mut alt = String::new();
    let mut src = String::new();
    for (key, value) in attrs {
        match key.to_ascii_lowercase().as_str() {
            "src" => src = value.to_string(),
            "alt" => alt = value.to_string(),
            "id" => attr.id = value.clone(),
            "class" => attr
                .classes
                .extend(value.split_whitespace().map(Text::from)),
            "width" | "height" | "style" => attr
                .attributes
                .push((Text::from(key.to_ascii_lowercase()), value.clone())),
            _ => {}
        }
    }
    Event::Image { attr, alt, src }
}

/// The block-level tags that start and end a paragraph of a raw HTML block.
const BLOCK_TAGS: &[&str] = &[
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "li",
    "main",
    "nav",
    "ol",
    "p",
    "pre",
    "section",
    "summary",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "tr",
    "ul",
];

/// The block tags that the block pass lays out itself: `div` and `figure`
/// are containers, `figcaption` is a caption, and `p` is a paragraph.
fn is_container(name: &str) -> bool {
    matches!(name, "div" | "figure" | "figcaption" | "p")
}

/// Splits a raw HTML block into paragraph-sized parts. `div` and `figure`
/// are containers, `figcaption` becomes a caption part, and other block
/// tags only end a paragraph. The content of `style`, `script` and `table`
/// is skipped. Returns the part list and the names of the tags that the
/// engine does not support.
pub(super) fn block_parts(html: &str) -> (Vec<BlockPart>, Vec<String>) {
    let mut parts = Vec::new();
    let mut ignored = Vec::new();
    let mut buffer = String::new();
    let mut caption: Option<String> = None;
    // The element whose content is skipped, and its nesting depth.
    let mut skip: Option<(String, usize)> = None;

    fn flush(buffer: &mut String, caption: &mut Option<String>, parts: &mut Vec<BlockPart>) {
        if buffer.trim().is_empty() {
            buffer.clear();
            return;
        }
        let text = std::mem::take(buffer);
        match caption {
            Some(cap) => cap.push_str(&text),
            None => parts.push(BlockPart::Para(text.trim().to_owned())),
        }
    }
    fn end_caption(caption: &mut Option<String>, parts: &mut Vec<BlockPart>) {
        if let Some(cap) = caption.take()
            && !cap.trim().is_empty()
        {
            parts.push(BlockPart::Caption(cap));
        }
    }

    for token in tokenize(html) {
        if let Some((name, depth)) = skip.as_mut() {
            let end = match &token.kind {
                TokenKind::Open(open, _) if open.eq_ignore_ascii_case(name) => {
                    *depth += 1;
                    false
                }
                TokenKind::Close(close) if close.eq_ignore_ascii_case(name) => {
                    *depth = depth.saturating_sub(1);
                    *depth == 0
                }
                _ => false,
            };
            if end {
                skip = None;
            }
            continue;
        }
        match &token.kind {
            TokenKind::Open(name, _) => {
                let name = name.to_ascii_lowercase();
                if matches!(name.as_str(), "style" | "script" | "table") {
                    if name == "table" {
                        ignored.push(name.to_string());
                    }
                    skip = Some((name.to_string(), 1));
                    continue;
                }
                if name == "figcaption" {
                    flush(&mut buffer, &mut caption, &mut parts);
                    caption = Some(String::new());
                } else if BLOCK_TAGS.contains(&name.as_str()) {
                    flush(&mut buffer, &mut caption, &mut parts);
                    if !is_container(&name) {
                        ignored.push(name.to_string());
                    }
                } else {
                    buffer.push_str(html.get(token.bytes.clone()).unwrap_or_default());
                }
            }
            TokenKind::Close(name) => {
                let name = name.to_ascii_lowercase();
                if name == "figcaption" {
                    flush(&mut buffer, &mut caption, &mut parts);
                    end_caption(&mut caption, &mut parts);
                } else if BLOCK_TAGS.contains(&name.as_str()) {
                    flush(&mut buffer, &mut caption, &mut parts);
                    if !is_container(&name) {
                        ignored.push(name.to_string());
                    }
                } else {
                    buffer.push_str(html.get(token.bytes.clone()).unwrap_or_default());
                }
            }
            TokenKind::Text(text) => escape_into(text, &mut buffer),
            TokenKind::Comment(_) => {}
        }
    }
    flush(&mut buffer, &mut caption, &mut parts);
    end_caption(&mut caption, &mut parts);
    (parts, ignored)
}

/// Returns the tag names of raw HTML, for the warning.
pub(super) fn tag_names(html: &str) -> Vec<String> {
    tokenize(html)
        .into_iter()
        .filter_map(|token| match token.kind {
            TokenKind::Open(name, _) => Some(name.to_ascii_lowercase().to_string()),
            _ => None,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_supported_and_ignored_tags() {
        assert_eq!(events("<sup>"), vec![Event::Open("sup".into(), Tag::Sup)]);
        assert_eq!(events("</SUP>"), vec![Event::Close("sup".into())]);
        assert_eq!(events("<br/>"), vec![Event::Break]);
        assert_eq!(events("<abbr>"), vec![Event::Ignored("abbr".into())]);
        let span = events("<span style=\"color: red\" class=\"a b\">");
        let [Event::Open(name, Tag::Span(attr))] = &span[..] else {
            panic!("{span:?}");
        };
        assert_eq!(name, "span");
        assert_eq!(attr.classes.len(), 2);
        assert_eq!(attr.attributes[0].1, "color: red");
        assert!(is_html("HTML5"));
    }

    #[test]
    fn reads_images_and_links() {
        let image = events("<img src=\"a.png\" alt=\"A\" width=\"10\" height=\"20\" class=\"x\">");
        let [Event::Image { attr, alt, src }] = &image[..] else {
            panic!("{image:?}");
        };
        assert_eq!(src, "a.png");
        assert_eq!(alt, "A");
        assert_eq!(attr.classes.len(), 1);
        let sizes: Vec<&str> = attr
            .attributes
            .iter()
            .map(|(key, _)| key.as_str())
            .collect();
        assert_eq!(sizes, ["width", "height"]);
        assert_eq!(
            events("<a href=\"https://example.com\">"),
            vec![Event::Open(
                "a".into(),
                Tag::Link("https://example.com".into())
            )]
        );
        assert_eq!(events("</a>"), vec![Event::Close("a".into())]);
    }

    #[test]
    fn splits_a_block_into_paragraphs_and_captions() {
        let html = "<div><p>one</p><figure><img src=\"a.png\">\
                    <figcaption>cap</figcaption></figure>\
                    <table><tr><td>gone</td></tr></table></div>";
        let (parts, ignored) = block_parts(html);
        assert_eq!(
            parts,
            [
                BlockPart::Para("one".into()),
                BlockPart::Para("<img src=\"a.png\">".into()),
                BlockPart::Caption("cap".into()),
            ]
        );
        assert_eq!(ignored, ["table"]);
        assert!(parts[0].html() == "one" && !parts[0].is_caption());
        assert!(parts[2].is_caption());
    }
}
