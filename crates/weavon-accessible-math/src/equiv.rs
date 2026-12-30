//! A score for a predicted formula against a gold formula.
//!
//! The score reduces the two MathML sources to a [`ScoreTree`] and compares
//! the trees. The reduction ignores more than
//! [`MathNode::canonical`](crate::mathml::MathNode::canonical) does. For
//! example, it does not see the bar of a fraction, the `mathvariant`
//! attribute, or the difference between `ϵ` and `ε`. Use it to measure a
//! recognizer against a corpus. To test if two formulas are the same, compare
//! their canonical trees.

use std::collections::HashMap;
use std::fmt;

use crate::alphabet::{self, Alphabet};
use crate::error::SourceError;
use crate::xml::{self, Element};
use weavon_core::shared::nfc;

mod controls;

pub use controls::{CONTROLS, Control, Expectation};

/// A node of the reduced tree that the score compares.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScoreTree {
    /// The name of the MathML element.
    pub tag: String,
    /// The text of a token.
    pub text: String,
    /// The children in source order.
    pub children: Vec<ScoreTree>,
}

/// The result of a comparison.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Score {
    /// The two trees are equal.
    pub exact: bool,
    /// The harmonic mean of precision and recall over the tokens, from 0 to 1.
    /// The score does not see the positions of the tokens.
    pub token_f1: f64,
}

/// Scores a predicted formula against the gold formula.
///
/// # Errors
///
/// One of the sources is not well-formed XML.
pub fn score(predicted: &str, gold: &str) -> Result<Score, SourceError> {
    let predicted = ScoreTree::parse(predicted)?;
    let gold = ScoreTree::parse(gold)?;
    Ok(Score {
        exact: predicted == gold,
        token_f1: predicted.token_f1(&gold),
    })
}

impl ScoreTree {
    /// Reduces MathML source to the tree that the score compares.
    ///
    /// The source is one element or a sequence of elements. A comma, a
    /// semicolon or a period at the end of the formula is not part of the tree.
    ///
    /// # Errors
    ///
    /// The source is not well-formed XML.
    pub fn parse(source: &str) -> Result<Self, SourceError> {
        let source = source.trim();
        let tree = match xml::parse_with(source, |root| Ok(reduce(root))) {
            Ok(tree) => tree,
            Err(error) if source.is_empty() => return Err(error),
            Err(error) => {
                let wrapped = format!("<math>{source}</math>");
                xml::parse_with(&wrapped, |root| Ok(reduce(root))).map_err(|_| error)?
            }
        };
        Ok(match tree {
            Some(tree) => without_final_punctuation(tree),
            None => Self::branch("empty", Vec::new()),
        })
    }

    /// The token score of this tree against the gold tree.
    #[must_use]
    pub fn token_f1(&self, gold: &Self) -> f64 {
        let (mut predicted_leaves, mut gold_leaves) = (Vec::new(), Vec::new());
        self.push_leaves(&mut predicted_leaves);
        gold.push_leaves(&mut gold_leaves);
        let mut open: HashMap<(&str, &str), usize> = HashMap::new();
        for leaf in &gold_leaves {
            *open.entry(*leaf).or_default() += 1;
        }
        let mut overlap = 0_u32;
        for leaf in &predicted_leaves {
            if let Some(count) = open.get_mut(leaf).filter(|count| **count > 0) {
                *count -= 1;
                overlap += 1;
            }
        }
        let total = u32::try_from(predicted_leaves.len() + gold_leaves.len()).unwrap_or(u32::MAX);
        2.0 * f64::from(overlap) / f64::from(total)
    }

    fn push_leaves<'a>(&'a self, leaves: &mut Vec<(&'a str, &'a str)>) {
        if self.children.is_empty() {
            leaves.push((&self.tag, &self.text));
        }
        for child in &self.children {
            child.push_leaves(leaves);
        }
    }

    fn token(tag: &str, text: impl Into<String>) -> Self {
        Self {
            tag: tag.to_owned(),
            text: text.into(),
            children: Vec::new(),
        }
    }

    fn branch(tag: &str, children: Vec<Self>) -> Self {
        Self {
            tag: tag.to_owned(),
            text: String::new(),
            children,
        }
    }

    fn is_operator(&self, text: &str) -> bool {
        self.tag == "mo" && self.text == text
    }

    fn is_big_operator(&self) -> bool {
        match (self.tag.as_str(), self.children.as_slice()) {
            ("mo" | "mi", _) => BIG_OPERATORS.contains(&self.text.as_str()),
            ("mrow", [only]) => only.is_big_operator(),
            _ => false,
        }
    }
}

/// Writes the tree on one line, for example `(msup (mi 'x') (mn '2'))`.
impl fmt::Display for ScoreTree {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({}", self.tag)?;
        if !self.text.is_empty() {
            write!(f, " '{}'", self.text)?;
        }
        for child in &self.children {
            write!(f, " {child}")?;
        }
        write!(f, ")")
    }
}

const BIG_OPERATORS: &[&str] = &[
    "∑", "∏", "∐", "∫", "∬", "∭", "∮", "∯", "∰", "⋀", "⋁", "⋂", "⋃", "⨀", "⨁", "⨂", "⨄", "⨅", "⨆",
    "lim", "liminf", "limsup", "sup", "inf", "max", "min", "argmax", "argmin", "Pr", "det",
];

const NAMED_FUNCTIONS: &[&str] = &[
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh",
    "coth", "log", "ln", "lg", "exp", "lim", "liminf", "limsup", "sup", "inf", "max", "min",
    "argmax", "argmin", "arg", "det", "dim", "gcd", "hom", "ker", "deg", "Pr", "Tr", "tr", "rank",
    "diag", "sgn", "sign", "mod", "var", "Var", "cov", "Cov", "Re", "Im",
];

fn reduce(element: &Element<'_>) -> Option<ScoreTree> {
    let children = || element.elements().filter_map(reduce).collect::<Vec<_>>();
    let tag = element.name;
    match tag {
        "mspace" | "mphantom" | "maligngroup" | "malignmark" | "annotation" | "annotation-xml" => {
            None
        }
        "semantics" => element
            .elements()
            .find(|child| !matches!(child.name, "annotation" | "annotation-xml"))
            .and_then(reduce),
        "math" | "mrow" | "mstyle" | "mpadded" | "maction" | "menclose" => row(children()),
        "mfenced" => row(fenced(element, children())),
        "mi" | "mn" | "mo" | "mtext" | "ms" => token(tag, &element.text()),
        "msub" | "msup" => Some(script(tag, children())),
        "munder" | "mover" | "munderover" => {
            let children = children();
            let (count, side) = match tag {
                "munder" => (2, "msub"),
                "mover" => (2, "msup"),
                _ => (3, "msubsup"),
            };
            let is_limit =
                children.len() == count && children.first().is_some_and(ScoreTree::is_big_operator);
            Some(ScoreTree::branch(
                if is_limit { side } else { tag },
                children,
            ))
        }
        "msqrt" => Some(ScoreTree::branch(
            tag,
            row(children()).into_iter().collect(),
        )),
        "mmultiscripts" => {
            let parts = element.elements().filter_map(|child| match child.name {
                "mprescripts" | "none" => Some(ScoreTree::branch(child.name, Vec::new())),
                _ => reduce(child),
            });
            Some(ScoreTree::branch(tag, parts.collect()))
        }
        _ => Some(ScoreTree::branch(tag, children())),
    }
}

fn fenced(element: &Element<'_>, children: Vec<ScoreTree>) -> Vec<ScoreTree> {
    let separators: Vec<char> = element
        .attribute("separators")
        .unwrap_or(",")
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    let fence = |name, usual| {
        let text = clean(element.attribute(name).unwrap_or(usual));
        (!text.is_empty()).then(|| ScoreTree::token("mo", text))
    };
    let mut parts: Vec<ScoreTree> = fence("open", "(").into_iter().collect();
    for (index, child) in children.into_iter().enumerate() {
        let before = index.checked_sub(1);
        let separator = before.and_then(|index| separators.get(index).or(separators.last()));
        parts.extend(separator.map(|ch| ScoreTree::token("mo", clean(&ch.to_string()))));
        parts.push(child);
    }
    parts.extend(fence("close", ")"));
    parts
}

fn token(tag: &str, raw: &str) -> Option<ScoreTree> {
    let text = clean(raw);
    if text.is_empty() {
        return None;
    }
    let is_function = NAMED_FUNCTIONS.contains(&text.as_str());
    let tag = match tag {
        _ if matches!(text.as_str(), "′" | "″" | "‴" | "⁗") => "mo",
        "mtext" | "mo" if is_function => "mi",
        "mtext" | "mi" if is_number(&text) => "mn",
        "mi" if text.chars().count() == 1 && "+=−*/<>()[]{}|,;:".contains(&text) => "mo",
        other => other,
    };
    Some(ScoreTree::token(tag, text))
}

fn is_number(text: &str) -> bool {
    let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    match text.split_once('.') {
        Some((whole, fraction)) => is_digits(whole) && is_digits(fraction),
        None => is_digits(text),
    }
}

fn script(tag: &str, children: Vec<ScoreTree>) -> ScoreTree {
    let children = match <[ScoreTree; 2]>::try_from(children) {
        Ok([base, script]) => return join_script(tag, base, script),
        Err(children) => children,
    };
    ScoreTree::branch(tag, children)
}

fn join_script(tag: &str, base: ScoreTree, script: ScoreTree) -> ScoreTree {
    let other = if tag == "msub" { "msup" } else { "msub" };
    if base.tag != other || base.children.len() != 2 {
        return ScoreTree::branch(tag, vec![base, script]);
    }
    let mut children = base.children;
    let position = if tag == "msub" { 1 } else { 2 };
    children.insert(position, script);
    ScoreTree::branch("msubsup", children)
}

fn row(children: Vec<ScoreTree>) -> Option<ScoreTree> {
    let mut joined: Vec<ScoreTree> = Vec::with_capacity(children.len());
    for child in children {
        if child.tag == "mrow" {
            for node in child.children {
                push(&mut joined, node);
            }
        } else {
            push(&mut joined, child);
        }
    }
    let last = joined.pop()?;
    if joined.is_empty() {
        return Some(last);
    }
    joined.push(last);
    Some(ScoreTree::branch("mrow", joined))
}

fn push(row: &mut Vec<ScoreTree>, mut node: ScoreTree) {
    let Some(last) = row.last_mut() else {
        row.push(node);
        return;
    };
    let is_script = matches!(node.tag.as_str(), "msup" | "msub") && node.children.len() == 1;
    if is_script && let Some(script) = node.children.pop() {
        *last = join_script(&node.tag, std::mem::take(last), script);
        return;
    }
    if node.tag == "mn" && last.tag == "mn" {
        last.text.push_str(&node.text);
        return;
    }
    let joined = if last.is_operator(":") && node.is_operator("=") {
        ":="
    } else if last.is_operator("=") && node.is_operator(":") {
        "=:"
    } else if last.is_operator("′") && node.is_operator("′") {
        "″"
    } else if last.is_operator("″") && node.is_operator("′") {
        "‴"
    } else {
        row.push(node);
        return;
    };
    joined.clone_into(&mut last.text);
}

fn without_final_punctuation(mut tree: ScoreTree) -> ScoreTree {
    let ends_clause = tree.tag == "mrow"
        && tree.children.len() >= 2
        && tree
            .children
            .last()
            .is_some_and(|last| [".", ",", ";"].iter().any(|text| last.is_operator(text)));
    if !ends_clause {
        return tree;
    }
    tree.children.pop();
    row(tree.children).unwrap_or_default()
}

fn clean(raw: &str) -> String {
    let mut text = String::with_capacity(raw.len());
    for ch in raw.chars().filter(|ch| !is_invisible(*ch)) {
        if !ch.is_whitespace() {
            text.push(plain_letter(ch));
        } else if !text.ends_with(' ') {
            text.push(' ');
        }
    }
    let text = text.trim();
    let mut chars = text.chars();
    if let (Some(ch), None) = (chars.next(), chars.next()) {
        return match operator(ch) {
            Some(operator) => operator.to_owned(),
            None => nfc(text).into_owned(),
        };
    }
    if text
        .chars()
        .all(|ch| ch == '′' || operator(ch) == Some("′"))
    {
        match text.chars().count() {
            2 => return "″".to_owned(),
            3 => return "‴".to_owned(),
            _ => {}
        }
    }
    nfc(text).into_owned()
}

fn is_invisible(ch: char) -> bool {
    matches!(
        ch,
        '\u{a0}'
            | '\u{2002}'..='\u{2005}'
            | '\u{2009}'..='\u{200d}'
            | '\u{202f}'
            | '\u{205f}'..='\u{2064}'
            | '\u{feff}'
    )
}

fn plain_letter(ch: char) -> char {
    match alphabet::resolve(ch) {
        Some((Alphabet::Italic, plain)) => match plain {
            'ϵ' => 'ε',
            'ϑ' => 'θ',
            'ϰ' => 'κ',
            'ϕ' => 'φ',
            'ϱ' => 'ρ',
            'ϖ' => 'π',
            'ϴ' => '\u{3a2}',
            '∇' | '∂' | 'ı' | 'ȷ' => ch,
            _ => plain,
        },
        _ => ch,
    }
}

fn operator(ch: char) -> Option<&'static str> {
    Some(match ch {
        '-' | '\u{2010}' | '\u{2012}' | '\u{2013}' => "−",
        '\'' | '\u{2b9}' | '\u{2019}' => "′",
        '⋅' | '•' => "\u{b7}",
        '⟨' => "\u{2329}",
        '⟩' => "\u{232a}",
        '∣' => "|",
        '∥' => "‖",
        '⟹' => "⇒",
        '⟶' => "→",
        '⟵' => "←",
        '⟺' => "⇔",
        '⩽' => "≤",
        '⩾' => "≥",
        '⌀' => "∅",
        'ϵ' => "ε",
        'ϕ' => "φ",
        'ϑ' => "θ",
        'ϱ' => "ρ",
        'ϖ' => "π",
        'ϰ' => "κ",
        '∶' => ":",
        '*' => "∗",
        '\u{b5}' => "μ",
        '∆' => "Δ",
        'ˆ' => "^",
        '˜' => "~",
        '‾' => "¯",
        '≔' => ":=",
        '≕' => "=:",
        _ => return None,
    })
}
