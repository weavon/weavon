//! Generated text for links and running strings.

use super::*;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PseudoTarget {
    selector: BoxSelector,
    pos: LinkPseudoPos,
    internal_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct PseudoRule {
    pub(super) target: PseudoTarget,
    pub(super) style: Arc<PseudoStyle>,
}

impl Sheet {
    #[inline(never)]
    pub(crate) fn pseudo_style(
        &self,
        pos: LinkPseudoPos,
        chain: &dyn ElementChain,
        node: usize,
        internal: bool,
    ) -> Option<&Arc<PseudoStyle>> {
        self.pseudos
            .iter()
            .filter(|rule| {
                rule.target.pos == pos
                    && (internal || !(rule.target.internal_only || rule.style.uses_target))
                    && rule.target.selector.matches(chain, node)
            })
            .max_by_key(|rule| {
                let (ids, classes, tags) = rule.target.selector.specificity();
                (ids, classes + u16::from(rule.target.internal_only), tags)
            })
            .map(|rule| &rule.style)
    }

    pub(crate) fn pseudo_element_content(
        &self,
        pos: LinkPseudoPos,
        chain: &dyn ElementChain,
        node: usize,
    ) -> &[ContentItem] {
        self.pseudo_style(pos, chain, node, false)
            .map_or(&[], |style| style.content.as_slice())
    }
}

#[inline(never)]
pub(super) fn parse_pseudo_selector(selector: &str) -> Option<PseudoTarget> {
    let (base, suffix) = selector.rsplit_once(':')?;
    let pos = if suffix.eq_ignore_ascii_case("before") {
        LinkPseudoPos::Before
    } else if suffix.eq_ignore_ascii_case("after") {
        LinkPseudoPos::After
    } else {
        return None;
    };
    let base = base.strip_suffix(':').unwrap_or(base);
    let (head, internal_only) = if let Some((before, attribute)) = base.split_once('[') {
        let (name, value) = attribute.strip_suffix(']')?.split_once("^=")?;
        if !name.trim().eq_ignore_ascii_case("href")
            || !matches!(value.trim(), "\"#\"" | "'#'" | "#")
        {
            return None;
        }
        (before, true)
    } else {
        (base, false)
    };
    if head.ends_with(char::is_whitespace) {
        return None;
    }
    let selector = parse_box_selector(head)?;
    if internal_only
        && selector
            .parts
            .last()?
            .compound
            .tag
            .as_deref()
            .is_some_and(|tag| tag != "a")
    {
        return None;
    }
    Some(PseudoTarget {
        selector,
        pos,
        internal_only,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PseudoStyle {
    pub(crate) content: Vec<ContentItem>,
    pub(crate) leader: Option<LeaderKind>,
    pub(super) uses_target: bool,
    pub(crate) color: Option<Rgb>,
    pub(crate) bold: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) font_size: Option<Size>,
}

#[inline(never)]
pub(crate) fn parse_pseudo_body(
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
    body: &str,
) -> Option<PseudoStyle> {
    let mut content: Option<Vec<ContentItem>> = None;
    let mut saw_content = false;
    let mut color = None;
    let mut bold = None;
    let mut italic = None;
    let mut font_size = None;
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        let ok = match CssProp::parse(name) {
            Some(CssProp::Content) => {
                saw_content = true;
                match parse_content_with(value, notes, label) {
                    Some(Some(items)) => {
                        content = Some(items);
                        true
                    }
                    Some(None) => {
                        content = Some(Vec::new());
                        true
                    }
                    None => false,
                }
            }
            Some(CssProp::Color) => set(&mut color, parse_color(value)),
            Some(CssProp::FontWeight) => set(&mut bold, is_bold(&lower)),
            Some(CssProp::FontStyle) => set(&mut italic, is_slanted(&lower)),
            Some(CssProp::FontSize) => set(&mut font_size, size(value)),
            _ => {
                notes.property(label, name, value);
                true
            }
        };
        if !ok {
            notes.value(label, name, value);
        }
    }
    let Some(content) = content else {
        if !saw_content && !decls.is_empty() {
            notes.rule(label, body);
        }
        return None;
    };
    let leader = match content.first() {
        Some(ContentItem::Leader(kind)) => Some(*kind),
        _ => None,
    };
    let uses_target = content
        .iter()
        .any(|item| matches!(item, ContentItem::TargetCounterPage(_)));
    Some(PseudoStyle {
        uses_target,
        leader,
        content,
        color,
        bold,
        italic,
        font_size,
    })
}
