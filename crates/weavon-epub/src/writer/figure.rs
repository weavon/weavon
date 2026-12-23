use std::collections::HashSet;

use weavon_ast::{Block, Inline, Text};
use weavon_core::shared::{stringify, stringify_blocks};
use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens};

use super::conform::{MAX_DEPTH, find};
use super::elements::{Rule, base_rule, has_word, is_block, is_void};

/// Empties the description of the only image of a figure when the caption has
/// the same text. The page shows the description of a missing image, so the
/// figure would show the text two times.
pub(super) fn leave_text_to_caption(block: &mut Block, is_missing: impl Fn(&str) -> bool) {
    let Block::Figure(figure) = block else {
        return;
    };
    let (_, caption, content) = &mut **figure;
    if let [Block::Plain(inlines) | Block::Para(inlines)] = content.as_mut_slice()
        && let [Inline::Image(image)] = inlines.as_mut_slice()
        && is_missing(&image.2.url)
    {
        let attributes = &mut image.0;
        let alt = attributes
            .get("alt")
            .map_or_else(|| stringify(&image.1), Text::new);
        let caption = stringify_blocks(&caption.long);
        if alt.split_whitespace().eq(caption.split_whitespace()) {
            attributes.attributes.retain(|(key, _)| key != "alt");
            attributes.attributes.push(("alt".into(), Text::default()));
        }
    }
}

/// The depths are the numbers of open elements outside an element.
struct Figure<'a> {
    depth: usize,
    /// The first element in the figure whose content readers do not show.
    hidden_depth: Option<usize>,
    missing_images: Vec<(usize, &'a str)>,
    caption: Option<Caption>,
}

struct Caption {
    index: usize,
    depth: usize,
    is_open: bool,
    text: String,
}

/// Returns the indexes of each missing image and of its caption when both have
/// the same text.
pub(super) fn missing_images_with_equal_caption(
    tokens: &BorrowedTokens<'_>,
    modern: bool,
    is_missing: impl Fn(&str) -> bool,
) -> HashSet<usize> {
    let mut equal = HashSet::new();
    let mut figures: Vec<Figure<'_>> = Vec::new();
    let mut open: Vec<&str> = Vec::new();
    for (index, token) in tokens.tokens.iter().enumerate() {
        match &token.kind {
            BorrowedTokenKind::Open(name, attributes) => {
                let attributes = tokens.attrs(*attributes);
                let name = &**name;
                let depth = open.len();
                if depth >= MAX_DEPTH {
                    continue;
                }
                if !is_void(name) {
                    open.push(name);
                }
                let is_div = |class| name == "div" && has_class(attributes, class);
                if name == "figure" || is_div("float") {
                    figures.push(Figure {
                        depth,
                        hidden_depth: None,
                        missing_images: Vec::new(),
                        caption: None,
                    });
                    continue;
                }
                let Some(figure) = figures.last_mut() else {
                    continue;
                };
                let is_caption =
                    figure.caption.is_none() && (name == "figcaption" || is_div("figcaption"));
                if is_caption {
                    figure.caption = Some(Caption {
                        index,
                        depth,
                        is_open: true,
                        text: String::new(),
                    });
                }
                if is_block(name) || name == "br" {
                    figure.add_to_caption(" ");
                }
                // The page removes the `aria-hidden` of an equal caption.
                let is_hidden = has_hidden_content(name, attributes, modern)
                    || (modern && !is_caption && find(attributes, "aria-hidden") == Some("true"));
                if name == "img" {
                    let alt = find(attributes, "alt").unwrap_or_default();
                    if figure
                        .caption
                        .as_ref()
                        .is_some_and(|caption| caption.is_open)
                    {
                        figure.add_to_caption(alt);
                    } else if find(attributes, "src").is_none_or(&is_missing) {
                        figure.missing_images.push((index, alt));
                    }
                } else if is_hidden && !is_void(name) {
                    figure.hidden_depth.get_or_insert(depth);
                }
            }
            BorrowedTokenKind::Close(name) => {
                let Some(depth) = open.iter().rposition(|open| open == name) else {
                    continue;
                };
                open.truncate(depth);
                while let Some(figure) = figures.pop_if(|figure| figure.depth >= depth) {
                    figure.compare(&mut equal);
                }
                if let Some(figure) = figures.last_mut() {
                    figure.close(depth, is_block(name));
                }
            }
            BorrowedTokenKind::Text(text) => {
                if let Some(figure) = figures.last_mut() {
                    figure.add_to_caption(text);
                }
            }
            BorrowedTokenKind::Comment(_) => {}
        }
    }
    for figure in figures {
        figure.compare(&mut equal);
    }
    equal
}

impl Figure<'_> {
    fn add_to_caption(&mut self, text: &str) {
        if self.hidden_depth.is_none()
            && let Some(caption) = self.caption.as_mut().filter(|caption| caption.is_open)
        {
            caption.text.push_str(text);
        }
    }

    fn close(&mut self, depth: usize, is_block: bool) {
        self.hidden_depth = self.hidden_depth.filter(|hidden| *hidden < depth);
        if is_block {
            self.add_to_caption(" ");
        }
        if let Some(caption) = &mut self.caption {
            caption.is_open &= caption.depth < depth;
        }
    }

    fn compare(&self, equal: &mut HashSet<usize>) {
        let Some(caption) = &self.caption else {
            return;
        };
        let words: Vec<&str> = caption.text.split_whitespace().collect();
        for (image, alt) in &self.missing_images {
            if alt.split_whitespace().eq(words.iter().copied()) {
                equal.extend([*image, caption.index]);
            }
        }
    }
}

/// Tells whether readers show no text of an element. The text of a drawing and
/// the source of a formula are not text of the page.
fn has_hidden_content(name: &str, attributes: &[BorrowedAttr<'_>], modern: bool) -> bool {
    let has_hiding_style = || {
        find(attributes, "style").is_some_and(|style| {
            let mut style = style.to_ascii_lowercase();
            style.retain(|c| !c.is_ascii_whitespace());
            style.contains("display:none") || style.contains("visibility:hidden")
        })
    };
    matches!(base_rule(name, modern), Rule::Skip)
        || weavon_ast::is_name!(
            name,
            "annotation" | "annotation-xml" | "noscript" | "script" | "svg" | "template"
        )
        || (modern && find(attributes, "hidden").is_some())
        || has_hiding_style()
}

fn has_class(attributes: &[BorrowedAttr<'_>], class: &str) -> bool {
    find(attributes, "class").is_some_and(|classes| has_word(classes, class))
}
