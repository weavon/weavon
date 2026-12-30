use super::MathNode;
use crate::alphabet::{self, Alphabet};
use crate::mathml::{next_bars, script_base, single_char};
use crate::symbols::{self, Class};

mod table;

pub(super) fn words(formula: &MathNode) -> String {
    let mut speaker = Speaker::default();
    let row = row_of(formula);
    let (row, end) = match row.split_last() {
        Some((last, before)) if !before.is_empty() => match last.operator_char() {
            Some(ch @ ('.' | ',' | ';')) => (before, Some(ch)),
            _ => (row, None),
        },
        _ => (row, None),
    };
    speaker.row(row);
    speaker.out.extend(end);
    speaker.out
}

fn row_of(node: &MathNode) -> &[MathNode] {
    match node.without_intent() {
        MathNode::Math { body, .. } | MathNode::Mrow(body) => body,
        _ => std::slice::from_ref(node),
    }
}

#[derive(Default)]
struct Speaker {
    out: String,
    in_limit: bool,
    bar_groups: usize,
}

const MAX_BAR_GROUPS: usize = 8;

impl Speaker {
    fn word(&mut self, word: &str) {
        if !word.is_empty() {
            if !self.out.is_empty() {
                self.out.push(' ');
            }
            self.out.push_str(word);
        }
    }

    fn pause(&mut self, mark: char) {
        if !self.out.is_empty() && !self.out.ends_with([',', ';', ':']) {
            self.out.push(mark);
        }
    }

    fn row(&mut self, nodes: &[MathNode]) {
        let bars = next_bars(nodes);
        let mut index = 0;
        let mut after_value = false;
        while let Some(rest) = nodes.get(index..)
            && let Some((node, after)) = rest.split_first()
        {
            let bar = bars.get(index).copied().flatten();
            let group = bar.and_then(|bar| rest.get(..=bar - index));
            let length = match self.fenced(rest) {
                Some(length) => Some(length),
                None => group.and_then(|group| {
                    let after = nodes.get(index + group.len());
                    self.bar_group(after_value, group, after)
                }),
            };
            if length.is_none() {
                self.row_node(after_value, node, after);
            }
            after_value = length.is_some() || is_operand(node);
            index += length.unwrap_or(1);
            if (length.is_some() || ends_open(node)) && nodes.get(index).is_some_and(is_factor) {
                self.pause(',');
            }
        }
    }

    fn bar_group(
        &mut self,
        after_value: bool,
        group: &[MathNode],
        after: Option<&MathNode>,
    ) -> Option<usize> {
        let (name, end) = match group.first()?.operator_char()? {
            '|' => ("absolute value of", "end absolute value"),
            '‖' => ("norm of", "end norm"),
            _ => return None,
        };
        let [_, body @ .., _] = group else {
            return None;
        };
        let is_factor = body.last().is_some_and(is_operand) && !after.is_some_and(is_operand);
        if body.is_empty() || (after_value && !is_factor) || self.bar_groups == MAX_BAR_GROUPS {
            return None;
        }
        self.word(name);
        self.bar_groups += 1;
        self.row(body);
        self.bar_groups -= 1;
        self.word(end);
        Some(group.len())
    }

    fn fenced(&mut self, nodes: &[MathNode]) -> Option<usize> {
        let open = nodes.first()?.operator_char()?;
        if !matches!(symbols::class(open)?, Class::Open | Class::Fence) {
            return None;
        }
        let close = nodes.get(2).and_then(MathNode::operator_char);
        match nodes.get(1)?.without_intent() {
            MathNode::Mtable(rows) => {
                let kind = match (open, close) {
                    ('(', Some(')')) | ('[', Some(']')) => table::Kind::Matrix,
                    ('|', Some('|')) => table::Kind::Determinant,
                    ('{', close) if close != Some('}') => {
                        self.table(rows, table::Kind::Cases);
                        return Some(2);
                    }
                    _ => return None,
                };
                self.table(rows, kind);
                Some(3)
            }
            MathNode::Mfrac {
                numerator,
                denominator,
                bar: false,
            } if (open, close) == ('(', Some(')')) => {
                let is_short = is_token(numerator) && is_token(denominator);
                self.word(if is_short { "" } else { "binomial coefficient" });
                self.argument(numerator);
                self.word("choose");
                self.argument(denominator);
                self.word(if is_short { "" } else { "end binomial" });
                Some(3)
            }
            _ => None,
        }
    }

    fn row_node(&mut self, after_value: bool, node: &MathNode, after: &[MathNode]) {
        if let Some(ch) = node.operator_char() {
            match ch {
                '−' if !after_value => self.word("negative"),
                '+' if !after_value => self.word("positive"),
                _ => self.operator(ch),
            }
        } else {
            self.node(node);
        }
        if takes_limits(node) && after.first().is_some_and(starts_operand) {
            self.word("of");
        }
    }

    fn operand(&mut self, node: &MathNode) {
        let has_end = match node.without_intent() {
            MathNode::Mrow(body) => {
                body.is_empty()
                    || matches!(
                        (
                            body.first().and_then(MathNode::operator_class),
                            body.last().and_then(MathNode::operator_class)
                        ),
                        (Some(Class::Open), Some(Class::Close))
                            | (Some(Class::Fence), Some(Class::Fence))
                    )
            }
            MathNode::Mover { base, over } => {
                is_token(base) && is_accent(over) || is_spanning_mark(over)
            }
            MathNode::Munder { under, .. } => is_spanning_mark(under),
            MathNode::Msup { base, superscript } => is_token(base) && is_prime(superscript),
            MathNode::Mfrac { .. } | MathNode::Msqrt(_) | MathNode::Mroot { .. } => {
                !ends_open(node)
            }
            MathNode::Menclose { .. } => true,
            _ => is_token(node),
        };
        if has_end {
            self.row(row_of(node));
        } else {
            self.word("quantity");
            self.row(row_of(node));
            self.word("end quantity");
        }
    }

    fn argument(&mut self, node: &MathNode) {
        match row_of(node) {
            [] => self.word("blank"),
            body => self.row(body),
        }
    }

    fn part(&mut self, node: &MathNode, end: &str) {
        self.argument(node);
        if !row_of(node).is_empty() && !is_short(node) {
            self.word(end);
        }
    }

    fn node(&mut self, node: &MathNode) {
        match node {
            MathNode::Math { body, .. } | MathNode::Mrow(body) | MathNode::Mtd(body) => {
                self.row(body);
            }
            MathNode::Mi { text, .. } | MathNode::Mn(text) => self.identifier(text),
            MathNode::Mo(text) => match single_char(text) {
                Some(ch) => self.operator(ch),
                None => match text.strip_suffix('\u{338}').and_then(single_char) {
                    Some(negated) => {
                        self.word("not");
                        self.operator(negated);
                    }
                    None => self.identifier(text),
                },
            },
            MathNode::Mtext(text) => self.word(text.trim()),
            MathNode::Mspace { .. } => {}
            MathNode::Mfrac {
                numerator,
                denominator,
                bar,
            } => self.fraction(numerator, denominator, *bar),
            MathNode::Msub { base, subscript } => {
                self.scripts(base, Some(subscript), None);
            }
            MathNode::Msup { base, superscript } => {
                self.scripts(base, None, Some(superscript));
            }
            MathNode::Msubsup {
                base,
                subscript,
                superscript,
            } => self.scripts(base, Some(subscript), Some(superscript)),
            MathNode::Msqrt(body) => {
                self.word("square root of");
                self.row(body);
                if !matches!(body.as_slice(), [only] if is_token(only)) {
                    self.word("end root");
                }
            }
            MathNode::Mroot { radicand, index } => {
                match index.without_intent() {
                    MathNode::Mn(text) if text == "3" => self.word("cube root of"),
                    MathNode::Mn(text) if text.bytes().all(|byte| byte.is_ascii_digit()) => {
                        self.word(&format!("{} root of", ordinal(text)));
                    }
                    MathNode::Mi { text, .. } if single_char(text).is_some() => {
                        self.identifier(text);
                        self.out.push_str("-th root of");
                    }
                    _ => {
                        self.word("root with index");
                        self.argument(index);
                        self.word("end index of");
                    }
                }
                self.part(radicand, "end root");
            }
            MathNode::Munder { base, under } => self.stacked(base, Some(under), None),
            MathNode::Mover { base, over } => self.stacked(base, None, Some(over)),
            MathNode::Munderover { base, under, over } => {
                self.stacked(base, Some(under), Some(over));
            }
            MathNode::Menclose { notation, body } => {
                let (name, end) = match notation.as_str() {
                    "box" | "roundedbox" => ("boxed", "end box"),
                    "circle" => ("circled", "end circle"),
                    _ if notation.contains("strike") => ("crossed out", "end crossed out"),
                    _ => ("enclosed", "end enclosed"),
                };
                self.word(name);
                self.row(body);
                self.word(end);
            }
            MathNode::Mtable(rows) => self.table(rows, table::Kind::of(rows)),
            MathNode::Mtr(cells) => cells.iter().for_each(|cell| self.node(cell)),
            MathNode::Intent { node, .. } => self.node(node),
        }
    }

    fn fraction(&mut self, numerator: &MathNode, denominator: &MathNode, bar: bool) {
        if !bar {
            self.word("stack");
            self.argument(numerator);
            self.word("above");
            self.argument(denominator);
            self.word("end stack");
        } else if let Some(name) = common_fraction(numerator, denominator) {
            self.word(&name);
        } else if is_token(numerator) && is_token(denominator) {
            self.argument(numerator);
            self.word("over");
            self.argument(denominator);
        } else {
            self.word("fraction with numerator");
            self.argument(numerator);
            self.word("and denominator");
            self.argument(denominator);
            self.word("end fraction");
        }
    }

    fn scripts(
        &mut self,
        base: &MathNode,
        subscript: Option<&MathNode>,
        superscript: Option<&MathNode>,
    ) {
        if takes_limits(base) {
            self.limits(base, subscript, superscript);
            return;
        }
        self.operand(base);
        if let Some(subscript) = subscript {
            self.word("sub");
            self.part(subscript, "end sub");
        }
        if let Some(superscript) = superscript {
            self.superscript(base, superscript);
        }
    }

    fn superscript(&mut self, base: &MathNode, superscript: &MathNode) {
        let row = row_of(superscript);
        if let [mark, rest @ ..] = row
            && is_prime(mark)
        {
            self.node(mark);
            match rest {
                [] => {}
                [only] => self.superscript(base, only),
                _ => self.power("to the power", &MathNode::Mrow(rest.to_vec())),
            }
            return;
        }
        let has_base = !row_of(base).is_empty();
        match superscript.without_intent() {
            MathNode::Mn(text) if text == "2" && has_base => self.word("squared"),
            MathNode::Mn(text) if text == "3" && has_base => self.word("cubed"),
            MathNode::Mo(text) => match (single_char(text), base.without_intent()) {
                (Some('∗' | '⋆'), _) => self.word("star"),
                (Some('†'), _) => self.word("dagger"),
                (Some('⊤' | '⊺'), _) => self.word("transpose"),
                (Some('∘'), MathNode::Mn(_)) => self.word("degrees"),
                (Some('∘'), _) => self.word("superscript circle"),
                _ => self.power("superscript", superscript),
            },
            MathNode::Mi { text, .. } if text == "T" || single_char(text).is_none() => {
                self.power("superscript", superscript);
            }
            MathNode::Mtext(_) => self.power("superscript", superscript),
            _ => {
                let is_fenced = matches!(
                    row.first().and_then(MathNode::operator_class),
                    Some(Class::Open)
                );
                let is_power = has_base && !is_fenced;
                self.power(
                    if is_power {
                        "to the power"
                    } else {
                        "superscript"
                    },
                    superscript,
                );
            }
        }
    }

    fn power(&mut self, name: &str, superscript: &MathNode) {
        self.word(name);
        let end = if name == "superscript" {
            "end superscript"
        } else {
            "end power"
        };
        self.part(superscript, end);
    }

    fn limits(&mut self, base: &MathNode, under: Option<&MathNode>, over: Option<&MathNode>) {
        self.node(base);
        let is_limit =
            matches!(base.without_intent(), MathNode::Mi { text, .. } if text.contains("lim"));
        if let Some(under) = under {
            self.word(match over {
                _ if is_limit => "as",
                Some(_) => "from",
                None => "over",
            });
            let outer = std::mem::replace(&mut self.in_limit, is_limit);
            self.argument(under);
            self.in_limit = outer;
        }
        if let Some(over) = over {
            if is_prime(over) {
                self.node(over);
            } else {
                self.word("to");
                self.argument(over);
            }
        }
    }

    fn stacked(&mut self, base: &MathNode, under: Option<&MathNode>, over: Option<&MathNode>) {
        if takes_limits(base) {
            self.limits(base, under, over);
            return;
        }
        self.operand(base);
        let mut join = "with";
        for (part, position) in [(under, "below"), (over, "above")] {
            let Some(part) = part else { continue };
            let accent = part.operator_char().and_then(symbols::accent_mark);
            match accent {
                Some(accent) if position == "above" && !is_spanning_mark(part) => {
                    self.word(accent.spoken);
                }
                Some(accent) => self.word(&format!("{join} {} {position}", accent.spoken)),
                None => {
                    self.word(join);
                    self.operand(part);
                    self.word(position);
                }
            }
            join = "and";
        }
    }

    fn operator(&mut self, ch: char) {
        match (symbols::symbol(ch), symbols::accent_mark(ch)) {
            _ if ch == '→' && self.in_limit => self.word("approaches"),
            (Some(symbol), _) => self.word(symbol.spoken),
            (None, Some(accent)) => self.word(accent.spoken),
            (None, None) => self.character(ch),
        }
    }

    fn identifier(&mut self, text: &str) {
        if let Some(function) = symbols::function_named(text) {
            self.word(function.spoken);
            return;
        }
        if let Some(ch) = single_char(text) {
            self.character(ch);
            return;
        }
        let mut first_style = "";
        let mut plain = String::with_capacity(text.len());
        for (index, ch) in text.chars().enumerate() {
            let (alphabet, letter) = alphabet::resolve(ch).unzip();
            if index == 0 {
                first_style = alphabet.map_or("", style);
            }
            plain.push(letter.unwrap_or(ch));
        }
        self.word(first_style);
        if plain.chars().any(char::is_alphanumeric) {
            self.word(&plain);
        } else {
            plain.chars().for_each(|ch| self.operator(ch));
        }
    }

    fn character(&mut self, ch: char) {
        let (alphabet, plain) = alphabet::resolve(ch).unzip();
        self.word(alphabet.map_or("", style));
        self.letter(plain.unwrap_or(ch));
    }

    fn letter(&mut self, ch: char) {
        if let Some(symbol) = symbols::symbol(ch) {
            self.word(symbol.spoken);
        } else if ch.is_uppercase() {
            self.word(&format!("cap {ch}"));
        } else if ch.is_alphanumeric() {
            self.word(ch.encode_utf8(&mut [0; 4]));
        } else if let Some(name) = symbols::unicode_name(ch) {
            self.word(name);
        } else {
            self.word(&format!("symbol U+{:04X}", u32::from(ch)));
        }
    }
}

fn style(alphabet: Alphabet) -> &'static str {
    match alphabet {
        Alphabet::Italic => "",
        Alphabet::Bold | Alphabet::BoldItalic => "bold",
        Alphabet::Script => "script",
        Alphabet::BoldScript => "bold script",
        Alphabet::Fraktur => "fraktur",
        Alphabet::BoldFraktur => "bold fraktur",
        Alphabet::DoubleStruck => "blackboard bold",
        Alphabet::SansSerif | Alphabet::SansSerifItalic => "sans serif",
        Alphabet::SansSerifBold | Alphabet::SansSerifBoldItalic => "bold sans serif",
        Alphabet::Monospace => "monospace",
    }
}

fn is_token(node: &MathNode) -> bool {
    match node.without_intent() {
        MathNode::Mi { .. } | MathNode::Mn(_) | MathNode::Mo(_) => true,
        MathNode::Mtext(text) => !text.trim().contains(' '),
        _ => false,
    }
}

fn is_short(node: &MathNode) -> bool {
    match row_of(node) {
        [only] => is_token(only),
        [sign, only] => matches!(sign.operator_char(), Some('−' | '+' | '±')) && is_value(only),
        _ => false,
    }
}

fn is_value(node: &MathNode) -> bool {
    matches!(node.without_intent(), MathNode::Mi { .. } | MathNode::Mn(_))
}

fn is_prime(node: &MathNode) -> bool {
    matches!(node.operator_char(), Some('′' | '″' | '‴' | '⁗'))
}

fn is_accent(node: &MathNode) -> bool {
    node.operator_char()
        .and_then(symbols::accent_mark)
        .is_some()
}

fn is_spanning_mark(node: &MathNode) -> bool {
    matches!(
        node.operator_char(),
        Some('⏞' | '⏟' | '⎴' | '⎵' | '⏜' | '⏝')
    )
}

fn ends_open(node: &MathNode) -> bool {
    match node.without_intent() {
        MathNode::Mfrac {
            numerator,
            denominator,
            bar,
        } => *bar && is_token(numerator) && is_token(denominator),
        MathNode::Msqrt(body) => matches!(body.as_slice(), [only] if is_token(only)),
        MathNode::Mroot { radicand, .. } => is_short(radicand),
        MathNode::Msub {
            base,
            subscript: last,
        }
        | MathNode::Msup {
            base,
            superscript: last,
        }
        | MathNode::Msubsup {
            base,
            superscript: last,
            ..
        } => !takes_limits(base) && is_short(last) && !is_prime(last),
        _ => false,
    }
}

fn is_operand(node: &MathNode) -> bool {
    match node.without_intent() {
        MathNode::Mo(_) => matches!(
            node.operator_class(),
            Some(Class::Close | Class::Postfix | Class::Ordinary)
        ),
        MathNode::Mi { text, .. } => symbols::function_named(text).is_none(),
        MathNode::Mtext(_) => false,
        _ => !takes_limits(node),
    }
}

fn is_factor(node: &MathNode) -> bool {
    match node.without_intent() {
        MathNode::Mo(_) => matches!(
            node.operator_class(),
            Some(Class::Large | Class::Integral | Class::Prefix)
        ),
        MathNode::Mtext(_) => false,
        _ => true,
    }
}

fn starts_operand(node: &MathNode) -> bool {
    match node.without_intent() {
        MathNode::Mo(_) => {
            !matches!(
                node.operator_char(),
                Some('\u{2061}' | '=' | ',' | '.' | ';')
            ) && !matches!(
                node.operator_class(),
                Some(Class::Close | Class::Relation | Class::Binary | Class::Punctuation)
            ) || matches!(node.operator_char(), Some('−' | '+' | '±'))
        }
        _ => true,
    }
}

fn takes_limits(node: &MathNode) -> bool {
    match script_base(node) {
        MathNode::Mi { text, .. } => {
            symbols::function_named(text).is_some_and(|function| function.limits_below)
        }
        base => matches!(base.operator_class(), Some(Class::Large | Class::Integral)),
    }
}

fn integer(node: &MathNode) -> Option<usize> {
    match node.without_intent() {
        MathNode::Mn(text) => text.parse().ok(),
        _ => None,
    }
}

fn common_fraction(numerator: &MathNode, denominator: &MathNode) -> Option<String> {
    const NAMES: [&str; 9] = [
        "half", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth", "tenth",
    ];
    let count = integer(numerator).filter(|count| (1..=20).contains(count))?;
    let name = NAMES.get(integer(denominator)?.checked_sub(2)?)?;
    Some(match (count, *name) {
        (1, name) => format!("1 {name}"),
        (_, "half") => format!("{count} halves"),
        (_, name) => format!("{count} {name}s"),
    })
}

fn ordinal(digits: &str) -> String {
    let suffix = match digits.as_bytes() {
        [.., b'1', _] => "th",
        [.., b'1'] => "st",
        [.., b'2'] => "nd",
        [.., b'3'] => "rd",
        _ => "th",
    };
    format!("{digits}{suffix}")
}
