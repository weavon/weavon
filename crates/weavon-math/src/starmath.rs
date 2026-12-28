//! Converts the shared TeX expression tree to StarMath.

use weavon_ast::slicing::EditExt as _;

mod kind;

use weavon_ast::slicing::SliceExt as _;

use self::kind::{Kind, kind, unnamed_operator};
use crate::render::{
    Unsupported, column_alignment, has_limits, prime_count, variant_char, variant_chars,
};
use crate::starmath_symbols::{delimiter, greek, named};
use crate::tree::{Alphabet, Class, Exp, Wrap};

pub(crate) fn render(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    if items.iter().any(contains_enclose)
        && let Ok(tex) = items
            .iter()
            .map(tex_fragment)
            .collect::<Result<String, _>>()
    {
        return Ok(tex);
    }
    list(items, display).map(|out| out.trim_end_matches(' ').to_owned())
}

fn contains_enclose(exp: &Exp) -> bool {
    match exp {
        Exp::Enclose(..) => true,
        Exp::Group(items) | Exp::PaddedText(items) | Exp::Styled(_, items) => {
            items.iter().any(contains_enclose)
        }
        Exp::Scripts { base, sub, sup, .. } => {
            contains_enclose(base)
                || sub.as_deref().is_some_and(contains_enclose)
                || sup.as_deref().is_some_and(contains_enclose)
        }
        Exp::Frac { num, den, .. } => contains_enclose(num) || contains_enclose(den),
        Exp::Sqrt(body)
        | Exp::Accent { body, .. }
        | Exp::Limits(body)
        | Exp::Sized(_, body)
        | Exp::Display(_, body)
        | Exp::Phantom(body) => contains_enclose(body),
        Exp::Root(body, index) => contains_enclose(body) || contains_enclose(index),
        Exp::Fenced { body, .. } => body.iter().any(contains_enclose),
        Exp::Stack { base, under, over } => {
            contains_enclose(base)
                || under.as_deref().is_some_and(contains_enclose)
                || over.as_deref().is_some_and(contains_enclose)
        }
        _ => false,
    }
}

fn list(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    list_with_kind(items, display).map(|(out, _)| out)
}

/// Writes a list and returns the kind of its last item, if it has one.
fn list_with_kind(items: &[Exp], display: bool) -> Result<(String, Option<Kind>), Unsupported> {
    let fences = paired_fences(items);
    let mut out = String::new();
    let mut previous: Option<Kind> = None;
    let mut forced = false;
    for (index, item) in items.iter().enumerate() {
        let (value, mut kind) = match fences.copy_at(index) {
            Some(fence) if fence.left => (fence_text(item, fence, display)?, Kind::LeftFence),
            Some(fence) => (fence_text(item, fence, display)?, Kind::RightFence),
            None => (expression(item, display)?, kind(item, display)),
        };
        // A `+` or a `-` at the end of the list gets an empty operand `{}`
        // with no space before it.
        let sign = matches!(kind, Kind::Plus | Kind::Minus);
        // A `-` after an operand is a binary operator, with its spaces.
        let binary = matches!(kind, Kind::Plus | Kind::Minus | Kind::Bar)
            && previous.is_some_and(Kind::ends_operand);
        if binary && kind == Kind::Minus {
            kind = Kind::BinaryOperator;
        }
        // `and` and `or` with no left operand are symbols.
        if kind == Kind::BinaryOperator
            && matches!(item, Exp::Sym(_, text) if matches!(text.as_str(), "∧" | "∨"))
            && !previous.is_some_and(Kind::ends_operand)
        {
            kind = Kind::Symbol;
        }
        if value.is_empty() {
            if matches!(item, Exp::Space(space) if !matches!(space.width.as_str(), "-0.167em" | "0.333em"))
                && !out.is_empty()
            {
                forced = true;
            }
            continue;
        }
        if let Some(left) = previous
            && (forced || left.space_before(kind))
        {
            out.push(' ');
        }
        let last = index + 1 == items.len();
        if kind.infix() && out.is_empty() {
            out.push_str("{} ");
        }
        out.push_str(&value);
        if last && sign {
            out.push_str("{}");
        } else if last && (kind.infix() || binary) {
            out.push_str(" {}");
        }
        previous = Some(kind);
        forced = false;
    }
    Ok((out, previous))
}

/// Writes the list of a group. Pandoc keeps the space after a last
/// item that has a space after it, for example `{a ! }`.
fn group_list(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    let (mut out, last) = list_with_kind(items, display)?;
    if last.is_some_and(Kind::spaced) && !out.ends_with("{}") {
        out.push(' ');
    }
    Ok(out)
}

/// One side of a pair of fences in a list.
#[derive(Clone, Copy)]
struct Fence<'a> {
    left: bool,
    /// The delimiter of the pair, for example `|`.
    text: &'a str,
    /// True when the closing fence has scripts: Pandoc puts the pair in braces.
    scripted: bool,
}

/// The text of one side of a pair of fences. Pandoc writes the pair
/// as `left X BODY right Y`, with both spaces also for an empty body.
fn fence_text(item: &Exp, fence: Fence<'_>, display: bool) -> Result<String, Unsupported> {
    if fence.left {
        let brace = if fence.scripted { "{" } else { "" };
        return Ok(format!("{brace}left {} ", delimiter(fence.text, true)));
    }
    let mut out = weavon_ast::join_text!(" right ", delimiter(fence.text, false));
    if let Exp::Scripts { sub, sup, .. } = item {
        out.push('}');
        script_suffix(&mut out, sub.as_deref(), sup.as_deref(), display)?;
    }
    Ok(out)
}

/// The fence symbol of an item: the symbol itself, or the base of scripts on
/// a closing fence.
fn fence_symbol(item: &Exp) -> Option<(&str, bool)> {
    match item {
        Exp::Sym(_, symbol) => Some((symbol.as_str(), false)),
        Exp::Scripts { base, .. } => match &**base {
            Exp::Sym(_, symbol) if weavon_ast::is_name!(symbol.as_str(), "|" | "∣" | "∥") => {
                Some((symbol.as_str(), true))
            }
            _ => None,
        },
        _ => None,
    }
}

/// Finds the pairs of fences in a list: braces, and bars and double bars,
/// which Pandoc pairs in their order.
fn paired_fences(items: &[Exp]) -> Vec<Option<Fence<'_>>> {
    let mut matches = vec![None; items.len()];
    let mut braces = Vec::new();
    let mut bar = None;
    let mut double_bar = None;
    for (index, item) in items.iter().enumerate() {
        let Some((symbol, scripted)) = fence_symbol(item) else {
            continue;
        };
        let opening = match symbol {
            "{" if !scripted => {
                braces.push(index);
                continue;
            }
            "}" if !scripted => braces.pop().map(|start| (start, "{")),
            "|" | "∣" => match bar.take() {
                Some(start) => Some((start, "|")),
                None if !scripted => {
                    bar = Some(index);
                    continue;
                }
                None => None,
            },
            "∥" => match double_bar.take() {
                Some(start) => Some((start, "∥")),
                None if !scripted => {
                    double_bar = Some(index);
                    continue;
                }
                None => None,
            },
            _ => None,
        };
        if let Some((start, left)) = opening {
            let right = if left == "{" { symbol } else { left };
            *matches.at_mut(start) = Some(Fence {
                left: true,
                text: left,
                scripted,
            });
            *matches.at_mut(index) = Some(Fence {
                left: false,
                text: right,
                scripted,
            });
        }
    }
    matches
}

/// Writes one item. The large cases are separate functions, so that the
/// stack frame of this function stays small: a deep formula has one frame
/// of it for each nesting level.
fn expression(item: &Exp, display: bool) -> Result<String, Unsupported> {
    match item {
        Exp::Num(value) => Ok(value.to_string()),
        Exp::Sym(Class::Func | Class::FuncLimits, text) => Ok(function(text)),
        Exp::Sym(Class::Text, text) => Ok(quote(text)),
        Exp::Sym(_, text) => Ok(symbol(text)),
        Exp::Group(items) => group(items, display),
        Exp::PaddedText(items) => padded_text(items, display),
        Exp::Scripts {
            base,
            sub,
            sup,
            limits,
        } => scripts(base, sub.as_deref(), sup.as_deref(), *limits, display),
        Exp::Frac { num, den, line } => fraction(num, den, *line, display),
        Exp::Sqrt(body) => root(body, None, display),
        Exp::Root(body, index) => root(body, Some(index), display),
        Exp::Fenced { open, body, close } => {
            fenced(open.as_deref(), body, close.as_deref(), display)
        }
        Exp::Middle(text) => Ok(match text.as_str() {
            "" => "none".to_owned(),
            "|" | "∣" | "∥" | "‖" => "mline".to_owned(),
            "⟨" => "langle".to_owned(),
            "⟩" => "rangle".to_owned(),
            "⌈" => "lceil".to_owned(),
            "⌉" => "rceil".to_owned(),
            "⌊" => "lfloor".to_owned(),
            "⌋" => "rfloor".to_owned(),
            "↑" | "↓" => text.to_string(),
            other => symbol(other),
        }),
        Exp::Accent { body, mark } => accented(body, mark.mathml, display),
        Exp::Stack { base, under, over } => stack(base, under.as_deref(), over.as_deref(), display),
        Exp::Space(space) => Ok(match space.width.as_str() {
            "1.0em" => "~",
            "2.0em" => "~~",
            _ => "",
        }
        .into()),
        Exp::Text(style, text) => Ok(text_item(*style, text)),
        Exp::Styled(style, items) => styled(style, items, display),
        Exp::Limits(body) | Exp::Sized(_, body) => expression(body, display),
        Exp::Display(on, body) => expression(body, *on),
        Exp::Enclose(notation, body) => enclosed(notation, body, display),
        Exp::Phantom(body) => Ok(weavon_ast::join_text!("phantom ", argument(body, display)?)),
        Exp::Table {
            aligns,
            rows,
            cells_in_mrow,
        } => table(aligns, rows, *cells_in_mrow, display),
    }
}

fn group(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    // A group that starts with a space, as `\pmod` and `\bmod` give, keeps a
    // space after its brace.
    if let [Exp::Space(space), tail @ ..] = items
        && !weavon_ast::is_name!(space.width.as_str(), "1.0em" | "2.0em" | "-0.167em")
    {
        Ok(group_after("", &format!(" {}", group_list(tail, display)?)))
    } else {
        Ok(braced(group_list(items, display)?))
    }
}

fn padded_text(items: &[Exp], display: bool) -> Result<String, Unsupported> {
    // The spaces are only at the edges.
    let text = match items {
        [Exp::Space(_), text @ .., Exp::Space(_)]
        | [Exp::Space(_), text @ ..]
        | [text @ .., Exp::Space(_)]
        | text => text,
    };
    list(text, display)
}

fn fraction(num: &Exp, den: &Exp, line: bool, display: bool) -> Result<String, Unsupported> {
    if line {
        let num = expression(num, display)?;
        let den = expression(den, display)?;
        let size = if display { "" } else { "size*0.7 " };
        let parts = weavon_ast::join_text!(num, " over ", den);
        Ok(group_after(size, &parts))
    } else {
        // Pandoc writes the parts of a binomial in StarMath.
        let upper = group_after("binom", &unbraced(num, display)?);
        Ok(group_after(&upper, &unbraced(den, display)?))
    }
}

fn root(body: &Exp, index: Option<&Exp>, display: bool) -> Result<String, Unsupported> {
    let body = operand(body, display)?;
    match index {
        Some(index) => Ok(format!("nroot {} {body}", operand(index, display)?)),
        None => Ok(weavon_ast::join_text!("sqrt ", body)),
    }
}

fn fenced(
    open: Option<&str>,
    body: &[Exp],
    close: Option<&str>,
    display: bool,
) -> Result<String, Unsupported> {
    Ok(format!(
        "left {} {} right {}",
        delimiter(open.unwrap_or_default(), true),
        list(body, display)?,
        delimiter(close.unwrap_or_default(), false),
    ))
}

fn accented(body: &Exp, mark: &str, display: bool) -> Result<String, Unsupported> {
    if let Some(command) = tex_accent(mark) {
        return Ok(group_after(command, &tex_operand(body, display)?));
    }
    let name = accent(mark).ok_or(Unsupported)?;
    let body_text = argument(body, display)?;
    if matches!(name, "underbrace" | "overbrace") {
        Ok(weavon_ast::join_text!(body_text, " ", name))
    } else {
        Ok(weavon_ast::join_text!(name, " ", body_text))
    }
}

fn stack(
    base: &Exp,
    under: Option<&Exp>,
    over: Option<&Exp>,
    display: bool,
) -> Result<String, Unsupported> {
    let Some(over) = over else {
        return scripts(base, under, None, Some(false), display);
    };
    let over = tex_fragment(over)?;
    let base = tex_fragment(base)?;
    let above = group_after(&group_after("\\overset", &over), &base);
    match under {
        Some(under) => {
            let below = group_after("\\underset", &tex_fragment(under)?);
            Ok(group_after(&below, &above))
        }
        None => Ok(above),
    }
}

fn text_item(style: Option<&Alphabet>, text: &str) -> String {
    match style.map(|style| (style.wrap, style.other)) {
        Some((Wrap::Strong, _)) => weavon_ast::join_text!("bold ", braced(quote(text))),
        Some((Wrap::Emph, _)) => weavon_ast::join_text!("ital ", braced(quote(text))),
        Some((_, "sans-serif")) => weavon_ast::join_text!("font sans ", quote(text)),
        Some((_, "monospace")) => weavon_ast::join_text!("font fixed ", quote(text)),
        _ => quote(text),
    }
}

/// The TeX command of an enclosure that Pandoc writes in TeX.
fn enclose_command(notation: &str) -> Option<&'static str> {
    weavon_ast::match_name! { notation,
        "box" => Some("\\boxed"),
        "updiagonalstrike" => Some("\\cancel"),
        "downdiagonalstrike" => Some("\\bcancel"),
        "updiagonalstrike downdiagonalstrike" => Some("\\xcancel"),
        _ => None,
    }
}

fn enclosed(notation: &str, body: &Exp, display: bool) -> Result<String, Unsupported> {
    let command = enclose_command(notation).ok_or(Unsupported)?;
    Ok(group_after(command, &tex_operand(body, display)?))
}

fn table(
    aligns: &crate::tree::Aligns,
    rows: &[crate::tree::Row],
    cells_in_mrow: bool,
    display: bool,
) -> Result<String, Unsupported> {
    let mut rendered = Vec::with_capacity(rows.len());
    for row in rows {
        let mut cells = Vec::with_capacity(row.len());
        for (column, cell) in row.iter().enumerate() {
            let align = match column_alignment(aligns, column, rows) {
                "left" => "alignl ",
                "right" => "alignr ",
                _ => "",
            };
            // An empty cell is `{}`. A cell of `\substack` with more than
            // one item is a group.
            let body = match list(cell, display)? {
                body if body.is_empty() => "{}".to_owned(),
                body if cells_in_mrow && cell.len() > 1 => braced(body),
                body => body,
            };
            cells.push(weavon_ast::join_text!(align, body));
        }
        rendered.push(cells.join(" # "));
    }
    Ok(format!("matrix {{ {} }}", rendered.join(" ## ")))
}

/// The accents that Pandoc writes in TeX: StarMath has `acute` and
/// `grave`, but Pandoc does not use them.
fn tex_accent(mark: &str) -> Option<&'static str> {
    weavon_ast::match_name! { mark,
        "\u{0301}" | "´" => Some("\\acute"),
        "\u{0300}" | "`" => Some("\\grave"),
        "\u{030a}" | "˚" => Some("\\mathring"),
        _ => None,
    }
}

fn styled_quote(items: &[Exp]) -> Option<String> {
    if items.len() < 2 {
        return None;
    }
    let mut named_item = false;
    let mut quoted = String::new();
    let mut separate = String::new();
    for item in items {
        match item {
            Exp::Num(text) => {
                quoted.push_str(text);
                separate.push_str(text);
            }
            Exp::Sym(class, text) => {
                named_item |= named(text).is_some();
                quoted.push_str(text);
                separate.push_str(&if *class == Class::Text {
                    quote(text)
                } else {
                    symbol(text)
                });
            }
            _ => return None,
        }
    }
    Some(if named_item { separate } else { quote(&quoted) })
}

fn styled(style: &Alphabet, items: &[Exp], display: bool) -> Result<String, Unsupported> {
    let body = list(items, display)?;
    if style.ident == "normal" && items.len() > 1 {
        if let Some(quoted) = styled_quote(items) {
            return Ok(quoted);
        }
        return Ok(group_after("nitalic", &body));
    }
    if style.inline_chars {
        let pairs = variant_chars(style.ident);
        let alphabet: Option<String> = items
            .iter()
            .map(|item| {
                let value = match item {
                    Exp::Sym(Class::Ident, value) | Exp::Num(value) => value,
                    _ => return None,
                };
                value
                    .chars()
                    .map(|plain| {
                        let styled = variant_char(pairs, plain);
                        (plain != styled).then_some(styled)
                    })
                    .collect::<Option<String>>()
            })
            .collect();
        if let Some(alphabet) = alphabet {
            let alphabet = if alphabet.chars().count() > 1 {
                braced(alphabet)
            } else {
                alphabet
            };
            return Ok(weavon_ast::join_text!("nitalic ", alphabet));
        }
        let prefix = match style.ident {
            "script" => "ital ",
            "double-struck" => "bold nitalic ",
            _ => "bold ",
        };
        return Ok(group_after(prefix, &body));
    }
    let text = matches!(items, [Exp::Sym(Class::Text, _)]);
    if text && style.ident == "normal" {
        return Ok(body);
    }
    let greek = body.starts_with('%');
    let normal_mixed = matches!(
        items,
        [Exp::Styled(inner, inner_items)]
            if inner.ident == "normal" && styled_quote(inner_items).is_some_and(|q| !q.ends_with('"'))
    );
    let prefix = match style.ident {
        "italic" => "ital",
        "bold-italic" if (!style.font_command && greek) || normal_mixed => "bold",
        "bold-italic" | "bold" => "bold nitalic",
        "sans-serif" => "font sans nitalic",
        "monospace" => "font fixed nitalic",
        _ => "nitalic",
    };
    let group = items.len() > 1
        || greek
        || text
        || matches!(items, [Exp::Scripts { .. } | Exp::Styled(..)]);
    let body = if group {
        braced(group_list(items, display)?)
    } else {
        body
    };
    Ok(weavon_ast::join_text!(prefix, " ", body))
}

fn scripts(
    base: &Exp,
    sub: Option<&Exp>,
    sup: Option<&Exp>,
    limits: Option<bool>,
    display: bool,
) -> Result<String, Unsupported> {
    if let Exp::Accent { body, mark } = base
        && matches!(mark.mathml, "⏞" | "⏟")
    {
        let base = expression(body, display)?;
        let (name, label) = if mark.under {
            ("underbrace", sub)
        } else {
            ("overbrace", sup)
        };
        if let Some(label) = label {
            return Ok(format!("{{{base} {name} {}}}", argument(label, display)?));
        }
    }
    if let Exp::Accent { mark, .. } = base
        && tex_accent(mark.mathml).is_some()
    {
        // Pandoc writes the scripts of a TeX accent in TeX too.
        let mut out = braced(expression(base, display)?);
        for (script, marker) in [(sub, "_"), (sup, "^")] {
            if let Some(script) = script {
                out.push_str(&group_after(marker, &tex_operand(script, display)?));
            }
        }
        return Ok(out);
    }
    let limits = limits.unwrap_or_else(|| display && has_limits(base))
        && !unnamed_operator(base)
        && !matches!(base, Exp::Sqrt(_) | Exp::Fenced { .. });
    let mut out = if base.is_empty_base() {
        "{}".to_owned()
    } else if matches!(base, Exp::Group(_)) {
        expression(base, display)?
    } else if matches!(
        base,
        Exp::Fenced { .. } | Exp::Styled(..) | Exp::Accent { .. } | Exp::Sqrt(_)
    ) || matches!(base, Exp::Frac { line: true, .. } if !display)
    {
        braced(expression(base, display)?)
    } else {
        argument(base, display)?
    };
    if limits {
        let name = match base {
            Exp::Sym(_, text) => weavon_ast::match_name! { text.as_str(),
                "∑" => Some("sum"),
                "∏" => Some("prod"),
                "⋃" => Some("oper ∪"),
                "⋂" => Some("oper ∩"),
                "∫" => Some("int"),
                "lim" => Some("lim"),
                "limsup" => Some("limsup"),
                "liminf" => Some("liminf"),
                _ => None,
            },
            _ => None,
        };
        if let Some(name) = name {
            out = name.into();
        } else if out.contains(' ') {
            out = braced(out);
        }
        for (script, place, center) in [(sub, " from ", " csub "), (sup, " to ", " csup ")] {
            if let Some(script) = script {
                let script = unbraced(script, display)?;
                if name.is_some() {
                    out.push_str(place);
                    out.push_str(&script);
                } else {
                    out.push_str(&group_after(center, &script));
                }
            }
        }
    } else {
        out.truncate_at(out.trim_end().len());
        script_suffix(&mut out, sub, sup, display)?;
    }
    Ok(out)
}

/// Appends `_SUB` and `^SUP` to `out`. The prime marks `'` stay marks, but
/// `^\prime` is a superscript.
fn script_suffix(
    out: &mut String,
    sub: Option<&Exp>,
    sup: Option<&Exp>,
    display: bool,
) -> Result<(), Unsupported> {
    if let Some(sub) = sub {
        out.push('_');
        out.push_str(&argument(sub, display)?);
    }
    if let Some(sup) = sup {
        if let Exp::Sym(Class::Op, text) = sup
            && prime_count(text) != 0
        {
            out.push_str(&"'".repeat(prime_count(text)));
        } else {
            out.push('^');
            out.push_str(&argument(sup, display)?);
        }
    }
    Ok(())
}

fn quote(text: &str) -> String {
    weavon_ast::join_text!("\"", text.replace('"', "\\\""), "\"")
}

fn braced(body: String) -> String {
    group_after("", &body)
}

/// Writes `body` in braces after `before`.
fn group_after(before: &str, body: &str) -> String {
    weavon_ast::join_text!(before, "{", body, "}")
}

fn unbraced(item: &Exp, display: bool) -> Result<String, Unsupported> {
    if let Exp::Group(items) = item {
        list(items, display)
    } else {
        expression(item, display)
    }
}

/// Writes the argument of a command, in braces when it has more than one
/// part. A group has its own braces.
fn argument(item: &Exp, display: bool) -> Result<String, Unsupported> {
    let body = expression(item, display)?;
    if matches!(item, Exp::Scripts { .. } | Exp::Table { .. }) {
        Ok(braced(body))
    } else {
        Ok(body)
    }
}

/// Writes an operand that is always in braces, as the body of a root. A
/// group and a display fraction have their own braces.
fn operand(item: &Exp, display: bool) -> Result<String, Unsupported> {
    let body = expression(item, display)?;
    let own_braces = match item {
        Exp::Group(_) => true,
        Exp::Frac { line, .. } => *line && display,
        _ => false,
    };
    if own_braces {
        Ok(body)
    } else {
        Ok(braced(body))
    }
}

fn function(text: &str) -> String {
    if weavon_ast::is_name!(
        text,
        "sin" | "cos" | "cot" | "sinh" | "cosh" | "exp" | "ln" | "log"
    ) {
        text.into()
    } else if text.is_empty() {
        "func".into()
    } else if text.chars().all(char::is_alphabetic)
        && !weavon_ast::is_name!(text, "lim" | "liminf" | "limsup")
    {
        weavon_ast::join_text!("func ", text)
    } else {
        weavon_ast::join_text!("func ", quote(text))
    }
}

fn symbol(text: &str) -> String {
    named(text)
        .map(str::to_owned)
        .or_else(|| greek(text))
        .unwrap_or_else(|| {
            match text {
                "−" => "-",
                "∗" => "*",
                "′" => "'",
                "%" | "{" | "}" | "#" | "&" | "_" | "^" => return quote(text),
                other => other,
            }
            .into()
        })
}

fn accent(mark: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { mark,
        "\u{0302}" => "hat",
        "\u{203e}" => "bar",
        "\u{2192}" => "vec",
        "\u{0303}" => "tilde",
        "\u{0307}" => "dot",
        "\u{0308}" => "ddot",
        "\u{030c}" => "check",
        "\u{0306}" => "breve",
        "\u{00af}" => "overline",
        "_" => "underline",
        "⏞" => "overbrace",
        "⏟" => "underbrace",
        _ => return None,
    })
}

/// The operand of a TeX accent or a TeX enclosure: TeX as Pandoc
/// writes it, or StarMath for an operand that [`tex_fragment`] cannot write.
fn tex_operand(item: &Exp, display: bool) -> Result<String, Unsupported> {
    tex_fragment(item).or_else(|Unsupported| unbraced(item, display))
}

fn tex_fragment(item: &Exp) -> Result<String, Unsupported> {
    match item {
        Exp::Num(value) => Ok(value.to_string()),
        Exp::Sym(class, value) => match value.as_str() {
            "+" if *class == Class::Bin => Ok(" + ".into()),
            "−" if *class == Class::Bin => Ok(" - ".into()),
            "−" => Ok("-".into()),
            "#" | "$" | "%" | "&" | "_" | "{" | "}" => Ok(weavon_ast::join_text!("\\", value)),
            _ if value.is_ascii() => Ok(value.to_string()),
            _ if prime_count(value) > 0 => Ok("'".repeat(prime_count(value))),
            _ => crate::symbols::symbols()
                .find(|&(_, _, mathml, _)| mathml == value.as_str())
                .map(|(name, ..)| weavon_ast::join_text!("\\", name))
                .ok_or(Unsupported),
        },
        Exp::Group(items) => items.iter().map(tex_fragment).collect(),
        Exp::PaddedText(items) => items
            .iter()
            .filter(|it| !matches!(it, Exp::Space(s) if s.width == "0.333em"))
            .map(tex_fragment)
            .collect(),
        Exp::Space(space) => Ok(weavon_ast::match_name! { space.width.as_str(),
            "0.167em" => "\\,",
            "0.222em" => "\\:",
            "0.278em" => "\\;",
            "-0.167em" => "\\!",
            "1.0em" => "\\quad ",
            "2.0em" => "\\qquad ",
            _ => return Err(Unsupported),
        }
        .into()),
        Exp::Text(None, text) => Ok(group_after("\\text", text)),
        Exp::Styled(style, items) => {
            if style.ident == "bold-italic"
                && let [Exp::Styled(inner, inner_items)] = items.as_slice()
                && inner.ident == "normal"
            {
                let body: String = inner_items
                    .iter()
                    .map(tex_fragment)
                    .collect::<Result<_, _>>()?;
                return Ok(group_after("\\mathbf", &body));
            }
            let cmd = weavon_ast::match_name! { style.ident,
                "normal" => "\\mathrm",
                "italic" => "\\mathit",
                "bold-italic" => "\\boldsymbol",
                "sans-serif" => "\\mathsf",
                "monospace" => "\\mathtt",
                _ => return Err(Unsupported),
            };
            let body: String = items.iter().map(tex_fragment).collect::<Result<_, _>>()?;
            Ok(group_after(cmd, &body))
        }
        Exp::Frac { num, den, line } => {
            let command = if *line { "\\frac" } else { "\\binom" };
            let upper = group_after(command, &tex_fragment(num)?);
            Ok(group_after(&upper, &tex_fragment(den)?))
        }
        Exp::Sqrt(body) => Ok(group_after("\\sqrt", &tex_fragment(body)?)),
        Exp::Root(body, index) => {
            let command = weavon_ast::join_text!("\\sqrt[", tex_fragment(index)?, "]");
            Ok(group_after(&command, &tex_fragment(body)?))
        }
        Exp::Accent { body, mark } => {
            let command = tex_accent(mark.mathml).ok_or(Unsupported)?;
            Ok(group_after(command, &tex_fragment(body)?))
        }
        Exp::Enclose(notation, body) => {
            let command = enclose_command(notation).ok_or(Unsupported)?;
            Ok(group_after(command, &tex_fragment(body)?))
        }
        Exp::Scripts {
            base,
            sub,
            sup,
            limits,
        } => {
            let base_tex = tex_fragment(base)?;
            if *limits == Some(true) {
                let mut out = base_tex;
                if let Some(sup) = sup {
                    let over = group_after("\\overset", &tex_fragment(sup)?);
                    out = group_after(&over, &out);
                }
                if let Some(sub) = sub {
                    let under = group_after("\\underset", &tex_fragment(sub)?);
                    out = group_after(&under, &out);
                }
                return Ok(out);
            }
            let mut out = if matches!(base.as_ref(), Exp::Group(_)) {
                braced(base_tex)
            } else {
                base_tex
            };
            if let Some(sub) = sub {
                out.push_str(&group_after("_", &tex_fragment(sub)?));
            }
            if let Some(sup) = sup {
                if let Exp::Sym(Class::Op, text) = sup.as_ref()
                    && prime_count(text) != 0
                {
                    out.push_str(&"'".repeat(prime_count(text)));
                } else {
                    out.push_str(&group_after("^", &tex_fragment(sup)?));
                }
            }
            Ok(out)
        }
        _ => Err(Unsupported),
    }
}

#[cfg(test)]
mod tests {
    use crate::{MathType, to_starmath};

    fn starmath(tex: &str) -> String {
        to_starmath(MathType::InlineMath, tex, 1000).unwrap()
    }

    #[test]
    fn a_group_argument_gets_one_pair_of_braces() {
        assert_eq!(starmath(r"x^{2n}"), "x^{2n}");
        assert_eq!(starmath(r"\overline{AB}"), "overline {AB}");
        assert_eq!(starmath(r"\sqrt[m]{x+1}"), "nroot {m} {x + 1}");
    }

    #[test]
    fn a_display_fraction_in_a_root_keeps_its_own_braces() {
        let display = to_starmath(MathType::DisplayMath, r"\sqrt{\frac{a}{b}}", 1000);
        assert_eq!(display.unwrap(), "sqrt {a over b}");
        assert_eq!(
            starmath(r"\sqrt{\frac{a}{b}}"),
            "sqrt {size*0.7 {a over b}}"
        );
    }

    #[test]
    fn a_brace_annotation_is_one_group() {
        assert_eq!(starmath(r"\overbrace{x}^{a}"), "{x overbrace a}");
        assert_eq!(starmath(r"\underbrace{x+y}_{m}"), "{{x + y} underbrace m}");
    }

    #[test]
    fn a_trailing_sign_gets_an_empty_group() {
        assert_eq!(starmath("a +"), "a +{}");
        assert_eq!(starmath("x_1 -"), "x_1 -{}");
    }

    #[test]
    fn a_space_follows_an_upright_letter() {
        assert_eq!(starmath(r"\mathrm{d}x"), "nitalic d x");
    }

    #[test]
    fn literal_percent_is_quoted_in_starmath() {
        assert_eq!(starmath(r"\%"), "\"%\"");
        assert_eq!(starmath(r"\%{}x"), "\"%\"{}x");
        assert_eq!(starmath(r"a\%b"), "a\"%\"b");
    }

    #[test]
    fn fenced_table_middle_delimiter_and_empty_script_base_match_pandoc() {
        assert_eq!(
            starmath(r"\begin{Vmatrix}z\end{Vmatrix}\begin{matrix}w\end{matrix}"),
            "left ldline matrix { z } right rdline matrix { w }"
        );
        assert_eq!(
            starmath(r"(a)\begin{matrix}w\end{matrix}"),
            "(a) matrix { w }"
        );
        assert_eq!(
            starmath(r"\left(a\middle|b\right)"),
            "left ( a mline b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\|b\right)"),
            "left ( a mline b right )"
        );
        assert_eq!(starmath(r"\left(a\middle/b\right)"), "left ( a / b right )");
        assert_eq!(
            starmath(r"\left(a\middle\{b\right)"),
            "left ( a \"{\" b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle.b\right)"),
            "left ( a none b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\lceil b\right)"),
            "left ( a lceil b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\rceil b\right)"),
            "left ( a rceil b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\lfloor b\right)"),
            "left ( a lfloor b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\rfloor b\right)"),
            "left ( a rfloor b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\uparrow b\right)"),
            "left ( a ↑ b right )"
        );
        assert_eq!(
            starmath(r"\left(a\middle\downarrow b\right)"),
            "left ( a ↓ b right )"
        );
        assert_eq!(starmath("x^a^b"), "x^a {}^b");
        assert_eq!(starmath("x_a_b"), "x_a {}_b");
        assert_eq!(starmath("x^a_b^c"), "x_b^a {}^c");
        assert_eq!(starmath("^a"), "{}^a");
        assert_eq!(starmath("_a"), "{}_a");
    }
}
