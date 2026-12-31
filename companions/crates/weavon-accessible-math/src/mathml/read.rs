use super::{Display, MathNode, single_char};
use crate::alphabet::Alphabet;
use crate::error::{MAX_DEPTH, Problem, SourceError, fail};
use crate::xml::Element;

#[derive(Clone, Copy)]
enum Variant {
    Default,
    Normal,
    Styled(Alphabet),
}

impl Variant {
    fn of(element: &Element<'_>, inherited: Self) -> Self {
        match element.attribute("mathvariant") {
            Some("normal") => Self::Normal,
            Some(value) => Alphabet::from_mathvariant(value).map_or(inherited, Self::Styled),
            None => inherited,
        }
    }
}

pub(super) fn formula(root: &Element<'_>) -> Result<MathNode, SourceError> {
    let formula = node(root, Variant::Default)?.unwrap_or_default();
    if formula.depth() > MAX_DEPTH {
        return fail(root.offset, Problem::TooDeep);
    }
    Ok(formula)
}

fn node(element: &Element<'_>, inherited: Variant) -> Result<Option<MathNode>, SourceError> {
    let Some(node) = plain_node(element, Variant::of(element, inherited))? else {
        return Ok(None);
    };
    let (intent, arg) = (element.attribute("intent"), element.attribute("arg"));
    if intent.is_none() && arg.is_none() {
        return Ok(Some(node));
    }
    Ok(Some(MathNode::Intent {
        intent: intent.map(str::to_owned),
        arg: arg.map(str::to_owned),
        node: Box::new(node.intent_body()),
    }))
}

fn plain_node(element: &Element<'_>, variant: Variant) -> Result<Option<MathNode>, SourceError> {
    match element.name {
        "mi" | "mn" | "mo" | "mtext" | "ms" | "mspace" => return token(element, variant).map(Some),
        "mphantom" | "maligngroup" | "malignmark" | "annotation" | "annotation-xml" => {
            return Ok(None);
        }
        _ if element.has_text() => {
            return fail(element.offset, Problem::Expected("a MathML element"));
        }
        _ => {}
    }
    let node = match element.name {
        "mfrac" | "msup" | "msub" | "msubsup" | "mroot" | "munder" | "mover" | "munderover" => {
            with_slots(element, variant)
        }
        "mmultiscripts" => multiscripts(element, variant),
        "mfenced" => fenced(element, variant),
        "semantics" => return first(element, variant),
        "maction" => {
            let selected = element.attribute("selection").and_then(|n| n.parse().ok());
            let index = selected.unwrap_or(1_usize).saturating_sub(1);
            return match element.elements().nth(index) {
                Some(child) => node(child, variant),
                None => first(element, variant),
            };
        }
        _ => row(element, variant).and_then(|body| container(element, body)),
    };
    node.map(Some)
}

fn container(element: &Element<'_>, body: Vec<MathNode>) -> Result<MathNode, SourceError> {
    Ok(match element.name {
        "math" => MathNode::Math {
            display: match element.attribute("display") {
                Some("block") => Display::Block,
                _ => Display::Inline,
            },
            body,
        },
        "mrow" | "mstyle" | "mpadded" | "merror" => MathNode::Mrow(body),
        "msqrt" => MathNode::Msqrt(body),
        "menclose" => MathNode::Menclose {
            notation: element
                .attribute("notation")
                .unwrap_or("longdiv")
                .to_owned(),
            body,
        },
        "mtable" => MathNode::Mtable(body.into_iter().map(table_row).collect()),
        "mtr" => MathNode::Mtr(body.into_iter().map(cell).collect()),
        "mlabeledtr" => {
            let mut cells: Vec<_> = body.into_iter().map(cell).collect();
            if !cells.is_empty() {
                cells.rotate_left(1);
            }
            MathNode::Mtr(cells)
        }
        "mtd" => MathNode::Mtd(body),
        name => {
            return fail(element.offset, Problem::UnsupportedElement(name.to_owned()));
        }
    })
}

fn table_row(node: MathNode) -> MathNode {
    match node.without_intent() {
        MathNode::Mtr(_) => node,
        _ => MathNode::Mtr(vec![cell(node)]),
    }
}

fn cell(node: MathNode) -> MathNode {
    match node.without_intent() {
        MathNode::Mtd(_) => node,
        _ => MathNode::Mtd(vec![node]),
    }
}

fn token(element: &Element<'_>, variant: Variant) -> Result<MathNode, SourceError> {
    let text = text(element)?;
    let styled = |text: String| match variant {
        Variant::Styled(alphabet) => text.chars().map(|ch| alphabet.apply(ch)).collect(),
        Variant::Default | Variant::Normal => text,
    };
    Ok(match element.name {
        "mi" => MathNode::Mi {
            upright: matches!(variant, Variant::Normal) && single_char(text.trim()).is_some(),
            text: styled(text),
        },
        "mn" => MathNode::Mn(styled(text)),
        "mo" => MathNode::Mo(text),
        "ms" => {
            let left = element.attribute("lquote").unwrap_or("\"");
            let right = element.attribute("rquote").unwrap_or("\"");
            MathNode::Mtext(format!("{left}{}{right}", text.trim()))
        }
        "mspace" => MathNode::Mspace {
            width: element.attribute("width").unwrap_or("0").to_owned(),
        },
        _ => MathNode::Mtext(text),
    })
}

fn with_slots(element: &Element<'_>, variant: Variant) -> Result<MathNode, SourceError> {
    let children = element.elements().map(|child| slot(child, variant));
    let children = children.collect::<Result<Vec<_>, _>>()?;
    if matches!(element.name, "msubsup" | "munderover") {
        let [base, under, over] = exactly(element, children)?;
        return Ok(match element.name {
            "msubsup" => MathNode::Msubsup {
                base,
                subscript: under,
                superscript: over,
            },
            _ => MathNode::Munderover { base, under, over },
        });
    }
    let [first, second] = exactly(element, children)?;
    Ok(match element.name {
        "mfrac" => MathNode::Mfrac {
            numerator: first,
            denominator: second,
            bar: !element
                .attribute("linethickness")
                .is_some_and(is_zero_length),
        },
        "msup" => MathNode::Msup {
            base: first,
            superscript: second,
        },
        "msub" => MathNode::Msub {
            base: first,
            subscript: second,
        },
        "mroot" => MathNode::Mroot {
            radicand: first,
            index: second,
        },
        "munder" => MathNode::Munder {
            base: first,
            under: second,
        },
        _ => MathNode::Mover {
            base: first,
            over: second,
        },
    })
}

fn exactly<const N: usize>(
    element: &Element<'_>,
    children: Vec<MathNode>,
) -> Result<[Box<MathNode>; N], SourceError> {
    let children = <[MathNode; N]>::try_from(children);
    children
        .map(|children| children.map(Box::new))
        .or_else(|children| {
            fail(
                element.offset,
                Problem::ChildCount {
                    element: element.name.to_owned(),
                    expected: N,
                    found: children.len(),
                },
            )
        })
}

fn first(element: &Element<'_>, variant: Variant) -> Result<Option<MathNode>, SourceError> {
    match element.elements().next() {
        Some(child) => node(child, variant),
        None => Ok(None),
    }
}

fn row(element: &Element<'_>, variant: Variant) -> Result<Vec<MathNode>, SourceError> {
    element
        .elements()
        .filter_map(|child| node(child, variant).transpose())
        .collect()
}

fn slot(element: &Element<'_>, variant: Variant) -> Result<MathNode, SourceError> {
    Ok(node(element, variant)?.unwrap_or_default())
}

fn text(element: &Element<'_>) -> Result<String, SourceError> {
    has_only_text(element)?;
    let text = element.text();
    let trimmed = text.trim_matches(|ch: char| ch.is_ascii_whitespace());
    Ok(trimmed.replace('\u{a0}', " "))
}

const TEXT_MARKUP: [&str; 24] = [
    "a",
    "abbr",
    "b",
    "bdi",
    "bdo",
    "cite",
    "code",
    "data",
    "dfn",
    "em",
    "font",
    "i",
    "kbd",
    "malignmark",
    "mark",
    "samp",
    "small",
    "span",
    "strong",
    "time",
    "tt",
    "u",
    "var",
    "wbr",
];

fn has_only_text(element: &Element<'_>) -> Result<(), SourceError> {
    for child in element.elements() {
        if !TEXT_MARKUP.contains(&child.name) {
            return fail(child.offset, Problem::UnsupportedElement(child.name.into()));
        }
        has_only_text(child)?;
    }
    Ok(())
}

fn is_zero_length(length: &str) -> bool {
    let number = length.trim_end_matches(|ch: char| ch.is_ascii_alphabetic() || ch == '%');
    number.trim().parse::<f64>().is_ok_and(|value| value == 0.0)
}

fn fenced(element: &Element<'_>, variant: Variant) -> Result<MathNode, SourceError> {
    let separators: Vec<char> = element
        .attribute("separators")
        .unwrap_or(",")
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let mut body = Vec::new();
    let open = element.attribute("open").unwrap_or("(").trim();
    if !open.is_empty() {
        body.push(MathNode::mo(open));
    }
    for (index, child) in row(element, variant)?.into_iter().enumerate() {
        let before = index.checked_sub(1);
        let separator = before.and_then(|index| separators.get(index).or(separators.last()));
        body.extend(separator.map(|ch| MathNode::mo(*ch)));
        body.push(child);
    }
    let close = element.attribute("close").unwrap_or(")").trim();
    if !close.is_empty() {
        body.push(MathNode::mo(close));
    }
    Ok(MathNode::Mrow(body))
}

fn multiscripts(element: &Element<'_>, variant: Variant) -> Result<MathNode, SourceError> {
    let mut children = element.elements();
    let Some(base) = children.next() else {
        return fail(element.offset, Problem::Expected("a base for the scripts"));
    };
    let base = slot(base, variant)?;
    let mut after = Vec::new();
    let mut before = Vec::new();
    let mut is_before = false;
    for child in children {
        if child.name == "mprescripts" {
            if is_before {
                return fail(child.offset, Problem::Expected("only one prescript marker"));
            }
            is_before = true;
        } else {
            let script = match child.name {
                "none" => MathNode::default(),
                _ => slot(child, variant)?,
            };
            if is_before { &mut before } else { &mut after }.push(script);
        }
    }
    if !before.len().is_multiple_of(2) || !after.len().is_multiple_of(2) {
        return fail(element.offset, Problem::Expected("a pair of scripts"));
    }
    let mut row = Vec::new();
    push_scripts(&mut row, None, before);
    push_scripts(&mut row, Some(base), after);
    Ok(MathNode::Mrow(row))
}

fn push_scripts(row: &mut Vec<MathNode>, mut base: Option<MathNode>, scripts: Vec<MathNode>) {
    let mut scripts = scripts.into_iter();
    while let (Some(subscript), Some(superscript)) = (scripts.next(), scripts.next()) {
        let base = base.take().unwrap_or_default();
        row.push(script(base, subscript, superscript));
    }
    row.extend(base);
}

fn script(base: MathNode, subscript: MathNode, superscript: MathNode) -> MathNode {
    let is_empty = |node: &MathNode| *node == MathNode::default();
    match (is_empty(&subscript), is_empty(&superscript)) {
        (true, true) => base,
        (true, false) => MathNode::Msup {
            base: Box::new(base),
            superscript: Box::new(superscript),
        },
        (false, true) => MathNode::Msub {
            base: Box::new(base),
            subscript: Box::new(subscript),
        },
        (false, false) => MathNode::Msubsup {
            base: Box::new(base),
            subscript: Box::new(subscript),
            superscript: Box::new(superscript),
        },
    }
}
