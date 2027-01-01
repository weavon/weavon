//! Generated text and styles for `::before` and `::after` pseudo-elements,
//! and running strings.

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
    pub(super) order: usize,
}

/// The content and style that one pseudo-element shows after custom
/// properties are substituted.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ResolvedPseudo {
    pub(crate) content: Vec<ContentItem>,
    pub(crate) style: BoxRule,
}

impl ResolvedPseudo {
    pub(crate) fn leader(&self) -> Option<LeaderKind> {
        match self.content.first() {
            Some(ContentItem::Leader(kind)) => Some(*kind),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PseudoStyle {
    pub(crate) content: Vec<ContentItem>,
    /// A `content` value with `var()` that is parsed after substitution.
    pub(crate) content_var: Option<String>,
    pub(crate) leader: Option<LeaderKind>,
    pub(super) uses_target: bool,
    pub(super) uses_counters: bool,
    pub(crate) rule: BoxRule,
}

impl Sheet {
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
                (
                    ids,
                    classes + u16::from(rule.target.internal_only),
                    tags,
                    rule.order,
                )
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

    /// Resolves the `::before` or `::after` style and content of an element,
    /// substituting `var()` values from `env`.
    pub(crate) fn resolve_pseudo_in(
        &self,
        chain: &dyn ElementChain,
        node: usize,
        pos: LinkPseudoPos,
        internal: bool,
        env: &[(String, Option<String>)],
    ) -> Option<ResolvedPseudo> {
        let mut matched: Vec<&PseudoRule> = self
            .pseudos
            .iter()
            .filter(|rule| {
                rule.target.pos == pos
                    && (internal || !(rule.target.internal_only || rule.style.uses_target))
                    && rule.target.selector.matches(chain, node)
            })
            .collect();
        if matched.is_empty() {
            return None;
        }
        matched.sort_cold_by_key(|rule| {
            let (ids, classes, tags) = rule.target.selector.specificity();
            (
                ids,
                classes + u16::from(rule.target.internal_only),
                tags,
                rule.order,
            )
        });
        let mut content = Vec::new();
        let mut style = BoxRule::default();
        for rule in matched {
            let rule_env = if rule.style.rule.custom_props.is_empty() {
                env.to_vec()
            } else {
                resolve_custom_props(env, &rule.style.rule.custom_props)
            };
            content = match &rule.style.content_var {
                Some(raw) => vars::resolve_value(raw, &rule_env)
                    .and_then(|value| parse_content_silent(&value))
                    .unwrap_or_default(),
                None => rule.style.content.clone(),
            };
            if rule.style.rule.deferred.is_empty() {
                style.merge(&rule.style.rule);
            } else {
                let mut resolved = rule.style.rule.clone();
                resolved.resolve_deferred(&rule_env);
                style.merge(&resolved);
            }
        }
        Some(ResolvedPseudo { content, style })
    }
}

fn parse_content_silent(value: &str) -> Option<Vec<ContentItem>> {
    parse_content_with(value, &mut Notes::silent(), "").unwrap_or_default()
}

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

pub(crate) fn parse_pseudo_body(
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
    body: &str,
) -> Option<PseudoStyle> {
    let mut content: Option<(Vec<ContentItem>, Option<String>)> = None;
    let mut saw_content = false;
    let mut others: Vec<(String, String)> = Vec::new();
    for (name, value) in decls {
        if name == "content" {
            saw_content = true;
            if has_var(value) {
                content = Some((Vec::new(), Some(value.clone())));
                continue;
            }
            match parse_content_with(value, notes, label) {
                Some(Some(items)) => content = Some((items, None)),
                Some(None) => content = Some((Vec::new(), None)),
                None => {}
            }
            continue;
        }
        others.push((name.clone(), value.clone()));
    }
    let Some((content, content_var)) = content else {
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
        .any(|item| matches!(item, ContentItem::TargetCounterPage(_)))
        || content_var
            .as_ref()
            .is_some_and(|raw| raw.to_ascii_lowercase().contains("target-counter"));
    let uses_counters = content.iter().any(|item| {
        matches!(
            item,
            ContentItem::CounterNamed(_, _) | ContentItem::Counters(_, _, _)
        )
    }) || content_var
        .as_ref()
        .is_some_and(|raw| raw.to_ascii_lowercase().contains("counter("));
    let mut rule = BoxRule::default();
    if !others.is_empty() {
        parse_box_declarations_with(&others, &mut rule, notes, label);
    }
    Some(PseudoStyle {
        content,
        content_var,
        leader,
        uses_target,
        uses_counters,
        rule,
    })
}
