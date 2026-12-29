//! `::before` and `::after` rules on elements other than links. The engine
//! reads their text for `string-set: ... content(before|after)`.

use super::*;

/// A parsed `::before` or `::after` rule on an element other than a link.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PseudoContentRule {
    pub(crate) selector: BoxSelector,
    pub(crate) pos: LinkPseudoPos,
    pub(crate) content: Vec<ContentItem>,
}

impl Sheet {
    pub(crate) fn pseudo_element_content<C: ElementChain>(
        &self,
        pos: LinkPseudoPos,
        chain: &C,
        node: C::Node,
    ) -> &[ContentItem] {
        self.pseudo_content
            .iter()
            .filter(|rule| rule.pos == pos && rule.selector.matches(chain, node))
            .max_by_key(|rule| rule.selector.specificity())
            .map_or(&[], |rule| rule.content.as_slice())
    }
}

/// Splits `selector` into its base and the pseudo-element position when it
/// ends with `::before` / `::after` (or the one-colon form).
pub(super) fn split_pseudo_element(selector: &str) -> Option<(&str, LinkPseudoPos)> {
    let s = selector.trim();
    for (suffix, pos) in [
        ("::after", LinkPseudoPos::After),
        (":after", LinkPseudoPos::After),
        ("::before", LinkPseudoPos::Before),
        (":before", LinkPseudoPos::Before),
    ] {
        if let Some(head) = s.strip_suffix(suffix) {
            let head = head.trim();
            if !head.is_empty() {
                return Some((head, pos));
            }
        }
    }
    None
}

/// Reads the `content:` declaration of a generic `::before` / `::after` rule.
pub(super) fn parse_pseudo_content_body(
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
) -> Option<Vec<ContentItem>> {
    let mut content = None;
    for (name, value) in decls {
        if name != "content" {
            notes.property(label, name, value);
        } else if let Some(items) = parse_content_with(value, notes, label) {
            content = Some(items.unwrap_or_default());
        } else {
            notes.value(label, name, value);
        }
    }
    content
}
