//! `::before` and `::after` rules on elements other than links. The engine
//! reads their text for `string-set: ... content(before|after)`.

use super::*;

/// A parsed `::before` or `::after` rule on an element other than a link.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PseudoContentRule {
    pub(crate) selector: BoxSelector,
    pub(crate) pos: LinkPseudoPos,
    pub(crate) order: usize,
    pub(crate) content: Vec<ContentItem>,
}

impl Sheet {
    /// Returns the content of the `::before` or `::after` rule that wins on
    /// an element. The layout reads a margin-box-like text from it for
    /// `string-set: ... content(before|after)`.
    pub(crate) fn pseudo_element_content(
        &self,
        pos: LinkPseudoPos,
        tag: &str,
        attr: &Attr,
        ancestor_classes: &[String],
        ancestor_ids: &[String],
    ) -> Vec<ContentItem> {
        type Candidate<'a> = ((u8, u8, u8), usize, &'a [ContentItem]);
        let mut best: Option<Candidate<'_>> = None;
        for rule in &self.pseudo_content {
            if rule.pos == pos && rule.selector.matches(tag, attr, ancestor_classes) {
                let key = (rule.selector.specificity(), rule.order);
                if best.is_none_or(|(best_spec, best_order, _)| key > (best_spec, best_order)) {
                    best = Some((key.0, key.1, &rule.content));
                }
            }
        }
        for (index, rule) in self.link_pseudo.iter().enumerate() {
            let target = &rule.target;
            if target.pos != pos {
                continue;
            }
            let matched = match &target.link_class {
                Some(class) => attr.classes.iter().any(|c| c.as_str() == class.as_str()),
                None => tag.eq_ignore_ascii_case("a"),
            };
            let ancestor_ok = target
                .ancestor_class
                .as_ref()
                .is_none_or(|cls| ancestor_classes.iter().any(|c| c == cls))
                && target
                    .ancestor_id
                    .as_ref()
                    .is_none_or(|id| ancestor_ids.iter().any(|i| i == id));
            if matched && ancestor_ok {
                let spec = (
                    0,
                    u8::from(target.link_class.is_some())
                        + u8::from(target.ancestor_class.is_some()),
                    u8::from(target.link_class.is_none()),
                );
                let key = (spec, index);
                if best.is_none_or(|(best_spec, best_order, _)| key > (best_spec, best_order)) {
                    best = Some((key.0, key.1, &rule.content));
                }
            }
        }
        best.map_or_else(Vec::new, |(_, _, content)| content.to_vec())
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
pub(super) fn parse_pseudo_content_body(decls: &[(String, String)]) -> Option<Vec<ContentItem>> {
    let mut content = None;
    for (name, value) in decls {
        if name == "content"
            && let Some(Some(items)) = parse_content(value)
            && !items.is_empty()
        {
            content = Some(items);
        }
    }
    content
}
