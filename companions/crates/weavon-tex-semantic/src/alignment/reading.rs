use super::executed::{Fact, Inventory};
use crate::{
    BudgetError, Error, Fuel, Result, charge,
    html::{Projection, is_block, speech},
    tap::{MathNode, check_math},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use weavon_accessible_math::{equiv, speech::MathSpeechEngine};
use weavon_base::xml::{XmlEvent, XmlReader};
use weavon_page_diff::SemanticRole;

/// Two tokens that follow each other on one line of the HTML text.
pub(super) struct Neighbours {
    pub before: u64,
    pub after: u64,
    pub space: bool,
}

#[derive(Default)]
pub(super) struct Observed {
    pub words: Vec<u64>,
    pub formulas: Vec<u64>,
    pub lines: Vec<Neighbours>,
}

/// Compares the markup with the executed tree and returns the speech for it.
pub(super) fn compare_math(
    tree: &MathNode,
    markup: &str,
    engine: &dyn MathSpeechEngine,
    f: &mut Fuel,
) -> Result<Option<String>> {
    check_math(tree, f)?;
    if markup.len() > 262144 {
        return Err(BudgetError::BytesExhausted.into());
    }
    charge(f, markup.len(), 256)?;
    f.step(markup.len().saturating_mul(128))?;
    let read = MathNode::parse(markup).map_err(|_| Error::InvalidMath)?;
    if read.canonical() != tree.canonical()
        || !equiv::score(markup, &tree.to_mathml())
            .map_err(|_| Error::InvalidMath)?
            .exact
    {
        return Err(Error::Alignment);
    }
    Ok(speech(engine, tree)?.map(|alt| alt.text))
}

/// The meaning that an element gives to the text in it.
fn meaning(name: &str, role: Option<&str>, class: Option<&str>) -> Option<SemanticRole> {
    match name {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => Some(SemanticRole::Heading),
        "td" | "th" => Some(SemanticRole::TableCell),
        "caption" | "figcaption" => Some(SemanticRole::Caption),
        "div" if class == Some("caption") => Some(SemanticRole::Caption),
        "aside" if role == Some("doc-footnote") => Some(SemanticRole::Footnote),
        _ => None,
    }
}

fn number(id: &str, prefix: char) -> Option<u64> {
    id.strip_prefix(prefix)?.parse().ok()
}

struct Element {
    inline: bool,
    meaning: SemanticRole,
    flow: Option<u64>,
}

fn formulas(
    projection: &Projection,
    html: &str,
    inv: &Inventory<'_>,
    engine: &dyn MathSpeechEngine,
    f: &mut Fuel,
) -> Result<BTreeMap<u64, Option<String>>> {
    let mut math = BTreeMap::new();
    for part in html.split("<math ").skip(1) {
        let (raw, _) = part.split_once("</math>").ok_or(Error::Alignment)?;
        let id = raw.strip_prefix("id=\"").and_then(|s| s.split_once('"'));
        let id = id.and_then(|(id, _)| number(id, 't'));
        let id = id.ok_or(Error::Alignment)?;
        let Some(Fact::Formula(tree)) = inv.tokens.get(&id).map(|t| t.fact) else {
            return Err(Error::Alignment);
        };
        let markup = format!("<math {raw}</math>");
        if projection.mathml.get(&id) != Some(&markup)
            || math
                .insert(id, compare_math(tree, &markup, engine, f)?)
                .is_some()
        {
            return Err(Error::Alignment);
        }
    }
    if math.len() != projection.mathml.len() {
        return Err(Error::Alignment);
    }
    Ok(math)
}

/// Reads the HTML back and compares it with the executed tokens.
///
/// Each flow keeps its execution order. A note or a float is its own flow, so
/// the projector can move it as a whole. The element around a token must give
/// the role that the page report has. A space is present unless the token is
/// joined to the token before it.
pub(super) fn read_html(
    projection: &Projection,
    inv: &Inventory<'_>,
    engine: &dyn MathSpeechEngine,
    f: &mut Fuel,
) -> Result<Observed> {
    let s = projection
        .html
        .strip_prefix("<!doctype html>")
        .ok_or(Error::Alignment)?;
    charge(f, s.len(), 8)?;
    charge(f, inv.order.len(), 2048)?;
    let math = formulas(projection, s, inv, engine, f)?;
    let mut expected: BTreeMap<Option<u64>, VecDeque<u64>> = BTreeMap::new();
    for id in &inv.order {
        let queue = expected.entry(inv.tokens[id].flow).or_default();
        queue.push_back(*id);
    }
    let mut seen = BTreeSet::new();
    let mut nodes = BTreeSet::new();
    let mut links: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    let mut backs = Vec::new();
    let mut lines = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut before = None;
    let mut space = false;
    let mut word = None;
    let mut last_word = 0;
    let mut target = None;
    let mut opaque: Option<&str> = None;
    let mut reader = XmlReader::new(s, f);
    while let Some(event) = reader.read_event()? {
        match event {
            XmlEvent::Start { .. } if opaque.is_some() => {}
            XmlEvent::Start {
                name,
                attributes,
                empty,
            } => {
                let attr = |key: &str| {
                    attributes
                        .iter()
                        .find(|a| a.name == key)
                        .map(|a| a.value.as_ref())
                };
                if let Some(id) = attr("id")
                    && !nodes.insert(id.to_owned())
                {
                    return Err(Error::Alignment);
                }
                let around = stack.last();
                let flow = attr("id")
                    .and_then(|id| number(id, 'g'))
                    .filter(|id| inv.flows.contains(id))
                    .or(around.and_then(|e| e.flow));
                let element = Element {
                    inline: matches!(name, "span" | "a" | "img" | "math"),
                    meaning: meaning(name, attr("role"), attr("class"))
                        .or(around.map(|e| e.meaning))
                        .unwrap_or(SemanticRole::BodyText),
                    flow,
                };
                let token = attr("id").and_then(|id| number(id, 't'));
                if !element.inline {
                    before = None;
                    space = false;
                }
                match name {
                    "title" => opaque = Some("title"),
                    "a" => {
                        let href = attr("href").and_then(|s| s.strip_prefix('#'));
                        let href = href.ok_or(Error::Alignment)?;
                        if attr("role") == Some("doc-backlink") {
                            backs.push(number(href, 't').ok_or(Error::Alignment)?);
                            opaque = Some("a");
                        } else {
                            let id = number(href, 'g').ok_or(Error::Alignment)?;
                            if attr("class") == Some("also") {
                                links.entry(last_word).or_default().push(id);
                                opaque = Some("a");
                            } else {
                                target = Some(id);
                            }
                        }
                    }
                    "math" => opaque = Some("math"),
                    _ => {}
                }
                if let Some(id) = token {
                    let expected = expected.get_mut(&element.flow);
                    let token = inv.tokens.get(&id).ok_or(Error::Alignment)?;
                    let node = attr("id").unwrap_or_default();
                    if expected.and_then(VecDeque::pop_front) != Some(id)
                        || !seen.insert(id)
                        || projection.map.by_node.get(node) != Some(&id)
                        || projection.map.tokens.get(&id).map(|t| t.node.as_str()) != Some(node)
                    {
                        return Err(Error::Alignment);
                    }
                    let mut alone = false;
                    match token.fact {
                        Fact::Word(s) if name == "span" && token.role == element.meaning => {
                            word = Some(s);
                            last_word = id;
                            if let Some(target) = target.take() {
                                links.entry(id).or_default().push(target);
                            }
                        }
                        Fact::Figure(s)
                            if name == "img"
                                && attr("alt") == Some(s)
                                && attr("src").map(str::to_owned)
                                    == inv.images.get(&id).map(|i| i.url()) =>
                        {
                            alone = !around.is_some_and(|e| e.inline);
                        }
                        Fact::Formula(tree)
                            if name == "math"
                                && math.get(&id).is_some_and(|speech| match speech {
                                    Some(text) => {
                                        attr("aria-label") == Some(text.as_str())
                                            && attr("lang").is_some()
                                    }
                                    None => attr("aria-hidden") == Some("true"),
                                }) =>
                        {
                            alone = is_block(tree);
                        }
                        _ => return Err(Error::Alignment),
                    }
                    if alone {
                        before = None;
                    } else if let Some(before) = before.replace(id) {
                        if space == token.joined {
                            return Err(Error::Alignment);
                        }
                        lines.push(Neighbours {
                            before,
                            after: id,
                            space,
                        });
                    } else if space {
                        return Err(Error::Alignment);
                    }
                    space = false;
                } else if matches!(name, "math" | "img") {
                    return Err(Error::Alignment);
                }
                if !empty {
                    stack.push(element);
                }
            }
            XmlEvent::End(name) => {
                if opaque == Some(name) {
                    opaque = None;
                }
                if opaque.is_none() {
                    let element = stack.pop().ok_or(Error::Alignment)?;
                    if word.is_some() {
                        return Err(Error::Alignment);
                    }
                    if !element.inline {
                        before = None;
                        space = false;
                    }
                }
            }
            XmlEvent::Text(_) if opaque.is_some() => {}
            XmlEvent::Text(s) => {
                if let Some(expected) = word.take() {
                    if expected != s {
                        return Err(Error::Alignment);
                    }
                } else if s != " " || space || before.is_none() {
                    return Err(Error::Alignment);
                } else {
                    space = true;
                }
            }
            _ => {}
        }
    }
    let unread = expected.values().any(|queue| !queue.is_empty());
    let reached = links
        .values()
        .flatten()
        .all(|id| nodes.contains(&format!("g{id}")));
    let mut pairs = 0usize;
    for (id, token) in &inv.tokens {
        pairs = pairs.saturating_add(token.links.len());
        if links.get(id).map_or(&[][..], Vec::as_slice) != token.links {
            return Err(Error::Alignment);
        }
    }
    let returned = backs.iter().all(|id| links.contains_key(id));
    if unread
        || !reached
        || !returned
        || backs.len() != pairs
        || projection.map.tokens.len() != inv.order.len()
    {
        return Err(Error::Alignment);
    }
    let mut observed = Observed {
        lines,
        ..Observed::default()
    };
    for &id in inv.order.iter().filter(|id| seen.contains(id)) {
        match inv.tokens[&id].fact {
            Fact::Word(_) => observed.words.push(id),
            Fact::Formula(_) => observed.formulas.push(id),
            Fact::Figure(_) => {}
        }
    }
    Ok(observed)
}
