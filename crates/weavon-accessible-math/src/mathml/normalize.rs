use super::fence::{Level, Levels};
use super::{MathNode, single_char};
use crate::alphabet::{self, Alphabet};
use crate::symbols::{self, Class};
use weavon_core::shared::nfc;

impl MathNode {
    /// The canonical form of the formula.
    ///
    /// It makes the trees of one formula from different sources comparable.
    /// The canonical form
    ///
    /// - removes groups that have no effect, white space and `U+2062`
    ///   (invisible times),
    /// - uses one character for each operator, for example `U+2212` for a
    ///   minus sign,
    /// - gives each token the element that fits its content,
    /// - writes the limits of `∑`, `lim` and similar operators below and above
    ///   them, and the limits of integrals at the side,
    /// - attaches a script after a closing fence to the full fenced group, up
    ///   to 16 groups inside each other,
    /// - writes `U+2061` between a known function, such as `sin`, and its
    ///   argument.
    ///
    /// It keeps each difference in structure. A fraction with no bar stays
    /// different from a fraction, a bold letter from a plain letter, and an
    /// empty argument stays in its position.
    #[must_use]
    pub fn canonical(&self) -> Self {
        let mut normalizer = Normalizer { groups: 0 };
        normalizer.node(self.clone()).unwrap_or_default()
    }
}

const MAX_GROUPS: usize = 16;

struct Normalizer {
    groups: usize,
}

impl Normalizer {
    fn node(&mut self, node: MathNode) -> Option<MathNode> {
        Some(match node {
            MathNode::Math { display, body } => MathNode::Math {
                display,
                body: self.row(body),
            },
            MathNode::Mrow(body) => ungroup(self.row(body)),
            MathNode::Mi { text, upright } => return identifier(&text, upright),
            MathNode::Mn(text) => return number(&text),
            MathNode::Mo(text) => return operator(&text),
            MathNode::Mtext(text) => {
                let text = collapse(&nfc(&text));
                if text.trim().is_empty() {
                    return None;
                }
                MathNode::Mtext(text)
            }
            MathNode::Mspace { .. } => return None,
            MathNode::Mfrac {
                numerator,
                denominator,
                bar,
            } => MathNode::Mfrac {
                numerator: self.slot(*numerator),
                denominator: self.slot(*denominator),
                bar,
            },
            MathNode::Msup { base, superscript } => self.scripts(*base, None, Some(superscript)),
            MathNode::Msub { base, subscript } => self.scripts(*base, Some(subscript), None),
            MathNode::Msubsup {
                base,
                subscript,
                superscript,
            } => self.scripts(*base, Some(subscript), Some(superscript)),
            MathNode::Msqrt(body) => MathNode::Msqrt(self.row(body)),
            MathNode::Mroot { radicand, index } => MathNode::Mroot {
                radicand: self.slot(*radicand),
                index: self.slot(*index),
            },
            MathNode::Munder { base, under } => self.stacked(*base, Some(under), None),
            MathNode::Mover { base, over } => self.stacked(*base, None, Some(over)),
            MathNode::Munderover { base, under, over } => {
                self.stacked(*base, Some(under), Some(over))
            }
            MathNode::Menclose { notation, body } => {
                let mut names: Vec<&str> = notation.split_whitespace().collect();
                weavon_base::sort::sort_unstable(&mut names);
                names.dedup();
                match *names {
                    ["radical"] => MathNode::Msqrt(self.row(body)),
                    _ => MathNode::Menclose {
                        notation: names.join(" "),
                        body: self.row(body),
                    },
                }
            }
            MathNode::Mtable(rows) => MathNode::Mtable(self.parts(rows)),
            MathNode::Mtr(cells) => MathNode::Mtr(self.parts(cells)),
            MathNode::Mtd(body) => MathNode::Mtd(self.row(body)),
            MathNode::Intent { intent, arg, node } => MathNode::Intent {
                intent,
                arg,
                node: Box::new((*self.slot(*node)).intent_body()),
            },
        })
    }

    fn parts(&mut self, parts: Vec<MathNode>) -> Vec<MathNode> {
        parts
            .into_iter()
            .filter_map(|part| self.node(part))
            .collect()
    }

    fn slot(&mut self, node: MathNode) -> Box<MathNode> {
        let groups = std::mem::take(&mut self.groups);
        let node = self.node(node).unwrap_or_default();
        self.groups = self.groups.max(groups);
        Box::new(node)
    }

    fn scripts(
        &mut self,
        base: MathNode,
        subscript: Option<Box<MathNode>>,
        superscript: Option<Box<MathNode>>,
    ) -> MathNode {
        let base = *self.slot(base);
        let subscript = subscript.map(|node| self.slot(*node));
        let superscript = superscript.map(|node| self.slot(*node));
        if matches!(base, MathNode::Mrow(_)) {
            self.groups += 1;
        }
        scripts(base, subscript, superscript)
    }

    fn stacked(
        &mut self,
        base: MathNode,
        under: Option<Box<MathNode>>,
        over: Option<Box<MathNode>>,
    ) -> MathNode {
        let base = self.slot(base);
        if !matches!(limits(&base), Limits::None) {
            return scripts(
                *base,
                under.map(|node| self.slot(*node)),
                over.map(|node| self.slot(*node)),
            );
        }
        match (under, over) {
            (Some(under), Some(over)) => MathNode::Munderover {
                base,
                under: self.mark(*under),
                over: self.mark(*over),
            },
            (Some(under), None) => MathNode::Munder {
                base,
                under: self.mark(*under),
            },
            (None, Some(over)) => MathNode::Mover {
                base,
                over: self.mark(*over),
            },
            (None, None) => *base,
        }
    }

    fn mark(&mut self, node: MathNode) -> Box<MathNode> {
        let node = self.slot(node);
        match (&*node, node.operator_char().and_then(symbols::accent_mark)) {
            (MathNode::Mo(_), Some(accent)) => Box::new(MathNode::mo(accent.mark)),
            _ => node,
        }
    }

    fn row(&mut self, nodes: Vec<MathNode>) -> Vec<MathNode> {
        let outer = self.groups;
        let mut row = Row::default();
        for node in nodes {
            self.groups = 0;
            match self.node(node) {
                Some(MathNode::Mrow(body) | MathNode::Math { body, .. }) => {
                    for node in body {
                        row.push(node, self.groups);
                    }
                }
                Some(node) => row.push(node, self.groups),
                None => {}
            }
        }
        self.groups = row.groups.iter().copied().fold(outer, usize::max);
        row.nodes
    }
}

fn ungroup(mut row: Vec<MathNode>) -> MathNode {
    match row.pop() {
        Some(only) if row.is_empty() => only,
        Some(last) => {
            row.push(last);
            MathNode::Mrow(row)
        }
        None => MathNode::default(),
    }
}

#[derive(Default)]
struct Row {
    nodes: Vec<MathNode>,
    groups: Vec<usize>,
    levels: Levels,
    closed: Option<Level>,
    is_full: bool,
}

impl Row {
    fn push(&mut self, node: MathNode, groups: usize) {
        if let (Some(MathNode::Mo(before)), MathNode::Mo(text)) = (self.nodes.last_mut(), &node) {
            let joined = match (before.as_str(), text.as_str()) {
                (":", "=") => Some("≔"),
                ("=", ":") => Some("≕"),
                _ => match (primes(before), primes(text)) {
                    (Some(first), Some(second)) => prime(first + second),
                    _ => None,
                },
            };
            if let Some(joined) = joined {
                joined.clone_into(before);
                return;
            }
        }
        let Some((node, groups)) = self.with_prime(node, groups) else {
            return;
        };
        if self.nodes.last().is_some_and(is_function)
            && starts_argument(&node)
            && !self.is_closing_bar(&node)
        {
            self.nodes.push(MathNode::mo('\u{2061}'));
            self.groups.push(0);
        }
        let (node, groups) = match node {
            MathNode::Msup { base, superscript } => {
                let (base, groups) = self.fenced_base(base, groups);
                (MathNode::Msup { base, superscript }, groups)
            }
            MathNode::Msub { base, subscript } => {
                let (base, groups) = self.fenced_base(base, groups);
                (MathNode::Msub { base, subscript }, groups)
            }
            MathNode::Msubsup {
                base,
                subscript,
                superscript,
            } => {
                let (base, groups) = self.fenced_base(base, groups);
                let node = MathNode::Msubsup {
                    base,
                    subscript,
                    superscript,
                };
                (node, groups)
            }
            other => (other, groups),
        };
        let index = self.nodes.len();
        self.closed = None;
        match (node.operator_class(), node.operator_char()) {
            (Some(Class::Open), _) => self.levels.enter(index),
            (Some(Class::Close), _) => self.closed = Some(self.levels.leave()),
            (Some(Class::Fence), Some(bar)) => self.levels.current.add_bar(bar, index),
            _ => {}
        }
        self.nodes.push(node);
        self.groups.push(groups);
    }

    fn is_closing_bar(&self, node: &MathNode) -> bool {
        let base = script_base(node);
        base.operator_class() == Some(Class::Fence)
            && base
                .operator_char()
                .is_some_and(|bar| self.levels.current.last_bar(bar).is_some())
    }

    fn with_prime(&mut self, node: MathNode, groups: usize) -> Option<(MathNode, usize)> {
        let count = match &node {
            MathNode::Mo(text) => primes(text),
            _ => None,
        };
        let (Some(count), Some(base)) = (count, self.nodes.last_mut()) else {
            return Some((node, groups));
        };
        if let MathNode::Msup { superscript, .. } | MathNode::Msubsup { superscript, .. } = base
            && let MathNode::Mo(before) = &mut **superscript
            && let Some(joined) = primes(before).and_then(|before| prime(before + count))
        {
            joined.clone_into(before);
            return None;
        }
        let is_operand = match base.without_intent() {
            MathNode::Mo(_) => base.operator_class() == Some(Class::Close),
            MathNode::Mtext(_) | MathNode::Msup { .. } | MathNode::Msubsup { .. } => false,
            _ => matches!(limits(base), Limits::None),
        };
        if !is_operand {
            return Some((node, groups));
        }
        let base = self.nodes.pop()?;
        let groups = self.groups.pop()?;
        if let Some(level) = self.closed.take() {
            self.levels.reenter(level);
        }
        Some((scripts(base, None, Some(Box::new(node))), groups))
    }

    fn fenced_base(&mut self, base: Box<MathNode>, groups: usize) -> (Box<MathNode>, usize) {
        let start = match (base.operator_class(), base.operator_char()) {
            (Some(Class::Close), _) => self.levels.current.open,
            (Some(Class::Fence), Some(bar)) => {
                let start = self.levels.current.last_bar(bar);
                start.filter(|start| start + 1 < self.nodes.len())
            }
            _ => None,
        };
        let Some(start) = start.filter(|_| !self.is_full) else {
            return (base, groups);
        };
        let inside = self.groups.get(start..).unwrap_or_default();
        let groups = inside.iter().copied().fold(groups, usize::max) + 1;
        if groups > MAX_GROUPS {
            self.is_full = true;
            return (base, groups);
        }
        if self.levels.current.open == Some(start) {
            self.levels.leave();
        }
        self.levels.current.truncate(start);
        self.groups.truncate(start);
        let mut group = self.nodes.split_off(start);
        group.push(*base);
        (Box::new(MathNode::Mrow(group)), groups)
    }
}

pub(crate) fn script_base(node: &MathNode) -> &MathNode {
    match node.without_intent() {
        MathNode::Msup { base, .. }
        | MathNode::Msub { base, .. }
        | MathNode::Msubsup { base, .. }
        | MathNode::Munder { base, .. }
        | MathNode::Mover { base, .. }
        | MathNode::Munderover { base, .. } => script_base(base),
        other => other,
    }
}

fn is_function(node: &MathNode) -> bool {
    matches!(script_base(node), MathNode::Mi { text, .. }
        if text != "mod" && symbols::function_named(text).is_some())
}

pub(crate) fn starts_argument(node: &MathNode) -> bool {
    match script_base(node) {
        MathNode::Mspace { .. } | MathNode::Mtext(_) => false,
        base @ MathNode::Mo(text) => {
            text != "-"
                && matches!(
                    base.operator_class(),
                    Some(
                        Class::Open | Class::Fence | Class::Prefix | Class::Large | Class::Integral
                    )
                )
        }
        _ => true,
    }
}

enum Limits {
    None,
    Stacked,
    Below,
    Side,
}

fn limits(base: &MathNode) -> Limits {
    match base.without_intent() {
        MathNode::Mo(text) => match single_char(text).and_then(symbols::class) {
            Some(Class::Large) => Limits::Stacked,
            Some(Class::Integral) => Limits::Side,
            _ => Limits::None,
        },
        MathNode::Mi { text, .. } => match symbols::function_named(text) {
            Some(function) if function.limits_below => Limits::Below,
            _ => Limits::None,
        },
        _ => Limits::None,
    }
}

fn scripts(
    base: MathNode,
    subscript: Option<Box<MathNode>>,
    superscript: Option<Box<MathNode>>,
) -> MathNode {
    let is_prime = |node: &MathNode| matches!(node, MathNode::Mo(text) if primes(text).is_some());
    let is_stacked = |base: &MathNode| matches!(limits(base), Limits::Stacked);
    let (base, subscript, superscript) = match (base, subscript, superscript) {
        (MathNode::Msub { base, subscript }, None, Some(over)) => {
            (base, Some(subscript), Some(over))
        }
        (MathNode::Munder { base, under }, None, Some(over)) if is_stacked(&base) => {
            (base, Some(under), Some(over))
        }
        (MathNode::Msup { base, superscript }, Some(under), None) if is_prime(&superscript) => {
            (base, Some(under), Some(superscript))
        }
        (MathNode::Mover { base, over }, Some(under), None) if is_stacked(&base) => {
            (base, Some(under), Some(over))
        }
        (base, subscript, superscript) => (Box::new(base), subscript, superscript),
    };
    let is_below = match limits(&base) {
        Limits::Stacked if !superscript.as_deref().is_some_and(is_prime) => {
            return match (subscript, superscript) {
                (None, None) => *base,
                (Some(under), None) => MathNode::Munder { base, under },
                (None, Some(over)) => MathNode::Mover { base, over },
                (Some(under), Some(over)) => MathNode::Munderover { base, under, over },
            };
        }
        limits => matches!(limits, Limits::Below),
    };
    match (subscript, superscript) {
        (None, None) => *base,
        (Some(under), None) if is_below => MathNode::Munder { base, under },
        (Some(under), Some(superscript)) if is_below => MathNode::Msup {
            base: Box::new(MathNode::Munder { base, under }),
            superscript,
        },
        (Some(subscript), None) => MathNode::Msub { base, subscript },
        (None, Some(superscript)) => MathNode::Msup { base, superscript },
        (Some(subscript), Some(superscript)) => MathNode::Msubsup {
            base,
            subscript,
            superscript,
        },
    }
}

pub(crate) fn primes(text: &str) -> Option<usize> {
    let count = |ch| match ch {
        '′' => Some(1),
        '″' => Some(2),
        '‴' => Some(3),
        '⁗' => Some(4),
        _ => None,
    };
    let total = text.chars().map(count).sum::<Option<usize>>()?;
    (total > 0).then_some(total)
}

fn prime(count: usize) -> Option<&'static str> {
    let index = count.checked_sub(1)?;
    ["′", "″", "‴", "⁗"].get(index).copied()
}

fn token(text: &str) -> String {
    let visible: String = text
        .chars()
        .filter(|ch| !matches!(ch, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{2062}' | '\u{feff}' | '\u{fe00}'..='\u{fe0f}'))
        .collect();
    nfc(collapse(&visible).trim()).into_owned()
}

fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        if !ch.is_whitespace() {
            out.push(ch);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

fn without_italics(text: &str) -> String {
    text.chars()
        .map(|ch| match alphabet::resolve(ch) {
            Some((Alphabet::Italic, plain)) => plain,
            _ => ch,
        })
        .collect()
}

fn is_number(text: &str) -> bool {
    let (whole, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let is_digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    is_digits(whole) && is_digits(fraction)
}

fn identifier(text: &str, upright: bool) -> Option<MathNode> {
    let text = without_italics(&token(text));
    if text.is_empty() {
        return None;
    }
    if is_number(&text) {
        return Some(MathNode::Mn(text));
    }
    let Some(ch) = single_char(&text) else {
        return Some(name(text));
    };
    let ch = usual_operator(ch);
    if is_operator(ch) {
        return Some(MathNode::mo(ch));
    }
    Some(MathNode::Mi {
        upright: upright && ch.is_alphabetic() && alphabet::resolve(ch).is_none(),
        text: ch.into(),
    })
}

fn number(text: &str) -> Option<MathNode> {
    let text = token(text);
    match single_char(&text) {
        Some(ch) if symbols::symbol(ch).is_some() => identifier(&text, false),
        _ => (!text.is_empty()).then_some(MathNode::Mn(text)),
    }
}

fn operator(text: &str) -> Option<MathNode> {
    let text = token(text);
    if text.is_empty() {
        return None;
    }
    if let Some(ch) = single_char(&text) {
        let ch = usual_operator(ch);
        let is_identifier =
            !is_operator(ch) && (symbols::symbol(ch).is_some() || ch.is_alphabetic());
        return if is_identifier {
            identifier(&text, false)
        } else {
            Some(MathNode::mo(ch))
        };
    }
    let usual: String = text.chars().map(usual_operator).collect();
    let joined = match usual.as_str() {
        ":=" => Some("≔"),
        "=:" => Some("≕"),
        "||" => Some("‖"),
        "..." => Some("…"),
        _ => primes(&usual).and_then(prime),
    };
    Some(match joined {
        Some("…") => MathNode::mi("…"),
        Some(joined) => MathNode::mo(joined),
        None if text.chars().all(|ch| ch.is_alphabetic() || ch == ' ') => {
            name(without_italics(&text))
        }
        None => MathNode::Mo(text),
    })
}

fn name(text: String) -> MathNode {
    MathNode::mi(match text.as_str() {
        "limsup" => "lim sup".to_owned(),
        "liminf" => "lim inf".to_owned(),
        _ => text,
    })
}

fn is_operator(ch: char) -> bool {
    symbols::class(ch).is_some_and(|class| class != Class::Ordinary)
}

fn usual_operator(ch: char) -> char {
    match ch {
        '-' | '\u{2010}'..='\u{2013}' => '−',
        '*' => '∗',
        '\'' | '\u{2019}' | '\u{2b9}' => '′',
        '"' | '\u{201d}' => '″',
        '\u{b7}' => '⋅',
        '\u{2219}' => '•',
        '\u{2215}' | '\u{2044}' => '/',
        '\u{2236}' => ':',
        '\u{2a2f}' => '×',
        '\u{2329}' | '\u{3008}' => '⟨',
        '\u{232a}' | '\u{3009}' => '⟩',
        '\u{b5}' => 'μ',
        '\u{25fb}' => '□',
        _ => ch,
    }
}
