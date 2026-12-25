use super::{Class, Exp, Text, takes_limits};
use crate::render::{variant_char, variant_chars};

/// The argument of a class command as one symbol of `class`: a symbol, or
/// text with its edge spaces and its style. `None`: the argument keeps its
/// own items.
pub(super) fn classed(class: Class, arg: &Exp) -> Option<Exp> {
    match arg {
        Exp::Sym(old, text) if !matches!(old, Class::Func | Class::FuncLimits) => {
            Some(Exp::Sym(class, text.clone()))
        }
        Exp::Text(None, text) => Some(Exp::Sym(class, text.clone())),
        Exp::Text(Some(style), text) => {
            Some(Exp::Styled(style, vec![Exp::Sym(class, text.clone())]))
        }
        Exp::PaddedText(items) => items.iter().find_map(|item| match item {
            Exp::Text(..) => classed(class, item),
            _ => None,
        }),
        _ => None,
    }
}

/// The function name that Pandoc writes for `\mathop` with an argument
/// that is not all text: the text of each symbol, number and piece of text
/// in the argument. Pandoc drops each other construct.
pub(super) fn compound_operator(arg: &Exp) -> Exp {
    let mut name = Text::default();
    push_operator_text(arg, &[], &mut name);
    let class = if takes_limits(&name) {
        Class::FuncLimits
    } else {
        Class::Func
    };
    Exp::Sym(class, name)
}

fn push_operator_text(exp: &Exp, pairs: &[(char, char)], out: &mut Text) {
    match exp {
        Exp::Num(text) | Exp::Sym(_, text) => {
            out.extend(text.chars().map(|c| variant_char(pairs, c)));
        }
        Exp::Text(None, text) => out.push_str(text),
        Exp::Text(Some(alphabet), text) => {
            let pairs = variant_chars(alphabet.other);
            out.extend(text.chars().map(|c| variant_char(pairs, c)));
        }
        Exp::Space(space) => out.push_str(space.text.as_deref().unwrap_or_default()),
        Exp::Group(items) | Exp::PaddedText(items) => {
            for item in items {
                push_operator_text(item, pairs, out);
            }
        }
        Exp::Styled(alphabet, items) => {
            let pairs = variant_chars(alphabet.other);
            for item in items {
                push_operator_text(item, pairs, out);
            }
        }
        Exp::Display(_, body) => push_operator_text(body, pairs, out),
        _ => {}
    }
}
