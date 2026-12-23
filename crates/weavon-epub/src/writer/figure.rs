use std::collections::HashSet;

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens};

use super::conform::find;
use super::elements::has_word;

/// An open figure with its last image and the caption.
struct Figure<'a> {
    name: &'a str,
    open_with_name: usize,
    /// The description of the image when the book does not have the image.
    image: Option<(usize, Option<&'a str>)>,
    caption: Option<Caption>,
}

struct Caption {
    index: usize,
    /// The HTML writer hides a caption that is equal to the description.
    hidden: bool,
    text: String,
}

/// Returns the indexes of the missing images whose caption has the text of
/// the image, and the indexes of these captions.
pub(super) fn images_with_equal_caption(
    tokens: &BorrowedTokens<'_>,
    is_missing: impl Fn(&str) -> bool,
) -> HashSet<usize> {
    let mut equal = HashSet::new();
    let mut figures: Vec<Figure<'_>> = Vec::new();
    // The caption holds the source of a formula in the title of its drawing.
    // The description has the source and does not have the note numbers.
    let mut skipped = None;
    let mut last = "";
    for (index, token) in tokens.tokens.iter().enumerate() {
        match &token.kind {
            BorrowedTokenKind::Open(name, attributes) => {
                let attributes = tokens.attrs(*attributes);
                let name = &**name;
                last = name;
                let is_div = |class| name == "div" && has_class(attributes, class);
                if name == "figure" || is_div("float") {
                    figures.push(Figure {
                        name,
                        open_with_name: 0,
                        image: None,
                        caption: None,
                    });
                }
                let Some(figure) = figures.last_mut() else {
                    continue;
                };
                figure.open_with_name += usize::from(name == figure.name);
                if name == "svg" || (name == "a" && has_class(attributes, "footnote-ref")) {
                    skipped = Some(name);
                } else if name == "figcaption" || is_div("figcaption") {
                    figure.caption = Some(Caption {
                        index,
                        hidden: find(attributes, "aria-hidden").is_some(),
                        text: String::new(),
                    });
                } else if name == "img" {
                    let alt = find(attributes, "alt").unwrap_or_default();
                    match &mut figure.caption {
                        Some(caption) if figure.image.is_some() => caption.text.push_str(alt),
                        _ => {
                            let missing = find(attributes, "src").is_none_or(&is_missing);
                            figure.image = Some((index, missing.then_some(alt)));
                            figure.compare(&mut equal);
                        }
                    }
                }
            }
            BorrowedTokenKind::Close(name) => {
                last = "";
                if skipped == Some(&**name) {
                    skipped = None;
                }
                if let Some(figure) = figures.last_mut().filter(|figure| figure.name == name) {
                    figure.open_with_name -= 1;
                    if figure.open_with_name == 0 {
                        figure.compare(&mut equal);
                        figures.pop();
                    }
                }
            }
            BorrowedTokenKind::Text(text) => {
                if let Some(caption) = figures.last_mut().and_then(|f| f.caption.as_mut())
                    && (skipped.is_none() || last == "title")
                {
                    caption.text.push_str(text);
                }
            }
            BorrowedTokenKind::Comment(_) => {}
        }
    }
    equal
}

impl Figure<'_> {
    fn compare(&self, equal: &mut HashSet<usize>) {
        if let Some((image, Some(description))) = self.image
            && let Some(caption) = &self.caption
            && (caption.hidden
                || description
                    .split_whitespace()
                    .eq(caption.text.split_whitespace()))
        {
            equal.extend([image, caption.index]);
        }
    }
}

fn has_class(attributes: &[BorrowedAttr<'_>], class: &str) -> bool {
    find(attributes, "class").is_some_and(|classes| has_word(classes, class))
}
