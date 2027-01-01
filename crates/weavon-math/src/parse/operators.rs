use super::{Class, Exp};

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
            Some(Exp::Styled(*style, vec![Exp::Sym(class, text.clone())]))
        }
        Exp::PaddedText(items) => items.iter().find_map(|item| match item {
            Exp::Text(..) => classed(class, item),
            _ => None,
        }),
        _ => None,
    }
}
