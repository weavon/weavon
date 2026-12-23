use std::collections::HashSet;

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens};

use super::conform::find;
use super::elements::has_word;

struct Figure<'a> {
    name: &'a str,
    open_with_name: usize,
    last_image: Option<Image<'a>>,
    caption: Option<Caption>,
}

struct Image<'a> {
    index: usize,
    alt_of_missing: Option<&'a str>,
}

struct Caption {
    index: usize,
    is_hidden: bool,
    has_formula: bool,
    text: String,
}

/// Returns the indexes of each missing image and of its caption when both have
/// the same text.
pub(super) fn missing_images_with_equal_caption(
    tokens: &BorrowedTokens<'_>,
    is_missing: impl Fn(&str) -> bool,
) -> HashSet<usize> {
    let mut equal = HashSet::new();
    let mut figures: Vec<Figure<'_>> = Vec::new();
    // The description has the source of a formula and no note number. In a
    // caption with a drawing of the formula, only the title has that source.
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
                        last_image: None,
                        caption: None,
                    });
                }
                let Some(figure) = figures.last_mut() else {
                    continue;
                };
                figure.open_with_name += usize::from(name == figure.name);
                if let Some(caption) = &mut figure.caption {
                    caption.has_formula |= name == "math" || has_class(attributes, "math");
                }
                if name == "svg" || (name == "a" && has_class(attributes, "footnote-ref")) {
                    skipped = Some(name);
                } else if name == "figcaption" || is_div("figcaption") {
                    figure.caption = Some(Caption {
                        index,
                        is_hidden: find(attributes, "aria-hidden").is_some(),
                        has_formula: false,
                        text: String::new(),
                    });
                } else if name == "img" {
                    let alt = find(attributes, "alt").unwrap_or_default();
                    match &mut figure.caption {
                        Some(caption) if figure.last_image.is_some() => caption.text.push_str(alt),
                        _ => {
                            let missing = find(attributes, "src").is_none_or(&is_missing);
                            figure.last_image = Some(Image {
                                index,
                                alt_of_missing: missing.then_some(alt),
                            });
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
        if let Some(image) = &self.last_image
            && let Some(alt) = image.alt_of_missing
            && let Some(caption) = &self.caption
        {
            // The HTML writer hides a caption that is equal to the description.
            // The text of a formula in the caption has another form.
            let is_equal_formula = caption.is_hidden && caption.has_formula;
            let has_equal_text = || alt.split_whitespace().eq(caption.text.split_whitespace());
            if is_equal_formula || has_equal_text() {
                equal.extend([image.index, caption.index]);
            }
        }
    }
}

fn has_class(attributes: &[BorrowedAttr<'_>], class: &str) -> bool {
    find(attributes, "class").is_some_and(|classes| has_word(classes, class))
}
