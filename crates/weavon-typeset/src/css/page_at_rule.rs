use super::box_declarations::{apply_border_property, apply_four_sides, parse_flex_basis};
use super::notes::{Notes, has_var, set};
use super::*;

/// Strips an ASCII case-insensitive `@page` prefix without slicing mid-UTF-8.
pub(super) fn strip_at_page_prefix(s: &str) -> Option<&str> {
    let (head, rest) = s.split_at_checked(5)?;
    if !head.eq_ignore_ascii_case("@page") {
        return None;
    }
    match rest.as_bytes().first() {
        None | Some(b' ' | b'\t' | b'\n' | b'\r' | b':' | b',') => Some(rest),
        Some(_) => None,
    }
}

/// Splits `s` into its leading CSS identifier and the rest.
pub(super) fn split_css_ident(s: &str) -> (&str, &str) {
    let end = s
        .find(|c: char| c.is_ascii() && !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(s.len());
    (str_to(s, end), str_from(s, end))
}

/// Parses `:first`, `:left`, `:right`, or `:nth(An+B of <name>)`.
pub(super) fn parse_page_pseudo(rest: &str) -> Option<PagePseudo> {
    if rest.eq_ignore_ascii_case(":first") {
        Some(PagePseudo::First)
    } else if rest.eq_ignore_ascii_case(":blank") {
        Some(PagePseudo::Blank)
    } else if rest.eq_ignore_ascii_case(":left") {
        Some(PagePseudo::Left)
    } else if rest.eq_ignore_ascii_case(":right") {
        Some(PagePseudo::Right)
    } else {
        let (head, args) = rest.split_at_checked(5)?;
        if !head.eq_ignore_ascii_case(":nth(") {
            return None;
        }
        let inner = args.strip_suffix(')')?;
        let (an_plus_b, of_name) = split_nth_of(inner)?;
        let (a, b) = parse_an_plus_b(an_plus_b)?;
        Some(PagePseudo::Nth(NthOf { a, b }, of_name))
    }
}

/// Splits the inside of `:nth(...)` into `An+B` and the optional `of <name>`.
pub(super) fn split_nth_of(inner: &str) -> Option<(&str, Option<String>)> {
    let mut fields = inner.split_ascii_whitespace().rev();
    let name = fields.next()?;
    if !fields
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("of"))
    {
        return Some((inner.trim(), None));
    }
    let an_plus_b = inner.trim_end().strip_suffix(name)?.trim_end();
    let an_plus_b = an_plus_b.get(..an_plus_b.len().checked_sub(2)?)?.trim_end();
    if !is_css_ident(name) || name.len() > MAX_STRING_NAME_BYTES {
        return None;
    }
    Some((an_plus_b, Some(name.to_owned())))
}

/// Parses a CSS `An+B` microsyntax expression, e.g. `1`, `odd`, `2n+1`,
/// `-n+3`, `n`, `3n`.
pub(super) fn parse_an_plus_b(expr: &str) -> Option<(i64, i64)> {
    let expr = expr.trim();
    if expr.eq_ignore_ascii_case("odd") {
        return Some((2, 1));
    }
    if expr.eq_ignore_ascii_case("even") {
        return Some((2, 0));
    }
    let Some((head, tail)) = expr.split_once(['n', 'N']) else {
        return Some((0, expr.parse().ok()?));
    };
    let a = match head {
        "" | "+" => 1,
        "-" => -1,
        digits => digits.parse().ok()?,
    };
    let tail = tail.trim_start();
    let b = if tail.is_empty() {
        0
    } else {
        let (sign, digits) = tail.split_at_checked(1)?;
        let digits = digits.trim_start();
        if !matches!(sign, "+" | "-") || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let value: i128 = digits.parse().ok()?;
        i64::try_from(if sign == "-" { -value } else { value }).ok()?
    };
    Some((a, b))
}

pub(super) fn parse_page_pseudo_target(name: Option<String>, pseudo: &str) -> Option<PageTarget> {
    let rest = pseudo.trim();
    if rest.is_empty() {
        return Some(PageTarget::Named(name));
    }
    if !rest.starts_with(':') {
        return None;
    }
    let pseudo = parse_page_pseudo(rest)?;
    if let (Some(name), PagePseudo::Nth(_, Some(group))) = (&name, &pseudo)
        && name != group
    {
        return None;
    }
    Some(PageTarget::Pseudo(name, pseudo))
}

/// Parses the part of an `@page` selector after the `@page` keyword: an
/// optional page name and an optional pseudo-class.
pub(super) fn parse_page_selector_body(rest: &str) -> Option<PageTarget> {
    let rest = rest.trim();
    if rest.is_empty() {
        return Some(PageTarget::Named(None));
    }
    if rest.starts_with(':') {
        return parse_page_pseudo_target(None, rest);
    }
    let (name, after) = split_css_ident(rest);
    if !is_css_ident(name) || name.len() > MAX_STRING_NAME_BYTES {
        return None;
    }
    parse_page_pseudo_target(Some(name.to_owned()), after)
}

/// Parses an `@page` rule prelude, supporting comma-separated pseudo-class
/// lists like `@page :left, :right` and `@page :left, @page :right`.
pub(super) fn parse_page_prelude(
    prelude: &str,
    selector_budget: &mut usize,
    targets: &mut Targets,
    notes: &mut Notes,
    body: &str,
) -> bool {
    let trimmed = prelude.trim();
    if strip_at_page_prefix(trimmed).is_none() {
        return false;
    }
    for part in trimmed.split(',') {
        if *selector_budget == 0 {
            notes.limit("selector");
            break;
        }
        *selector_budget -= 1;
        let part = part.trim();
        if part.is_empty() {
            notes.rule(prelude, body);
            continue;
        }
        let rest = strip_at_page_prefix(part).unwrap_or(part);
        if let Some(page) = parse_page_selector_body(rest) {
            targets.pages.push(page);
        } else {
            notes.rule(part, body);
        }
    }
    true
}

pub(super) fn parse_page_selector(selector: &str) -> Option<PageTarget> {
    let rest = strip_at_page_prefix(selector.trim())?;
    parse_page_selector_body(rest)
}

/// Parses the CSS `page` property: `auto` or a page name.
pub(super) fn parse_page_name(value: &str) -> Option<Option<String>> {
    let name = value.trim();
    if name.eq_ignore_ascii_case("auto") {
        return Some(None);
    }
    if is_css_ident(name) && name.len() <= MAX_STRING_NAME_BYTES {
        return Some(Some(name.to_owned()));
    }
    None
}

/// Parses declarations and nested margin-box rules inside an `@page` block.
pub(super) fn parse_page_block(body: &str, rule: &mut PageRule, notes: &mut Notes, label: &str) {
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut count = 0usize;
    while i < bytes.len() && count < MAX_DECLARATIONS {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        count += 1;
        if bytes.get(i) == Some(&b'@') {
            let Some((at_name, box_body, after)) = next_block(str_from(body, i)) else {
                notes.rule(str_from(body, i), "");
                break;
            };
            let nested = crate::text::cat3(label, " ", at_name.trim());
            if let Some(pos) = MarginBoxPos::parse(at_name) {
                let (decls, truncated) = super::declarations_with(box_body, notes);
                if truncated {
                    notes.limit("declaration");
                }
                let mut style = super::page_rules::MarginBoxStyle::default();
                apply_margin_box(&mut style, &decls, notes, &nested);
                let mbox = MarginBoxRule {
                    style: style.into(),
                };
                match rule.margin_box_mut(pos) {
                    Some(existing) => existing.merge(&mbox),
                    slot @ None => *slot = Some(mbox),
                }
            } else {
                notes.rule(&nested, box_body);
            }
            i = body.len() - after.len();
            continue;
        }
        let start = i;
        while let Some(&b) = bytes.get(i) {
            match b {
                b'"' | b'\'' => i = skip_string(bytes, i),
                b';' => break,
                _ => i += 1,
            }
        }
        let decl = str_range(body, start, i);
        if let Some((name, value)) = decl.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let name = name.as_str();
            let value = notes.declaration_value(value);
            if notes.capturing() && has_var(value) {
                notes.value(label, name, value);
            }
            let mut margins = [
                rule.margin_top,
                rule.margin_right,
                rule.margin_bottom,
                rule.margin_left,
            ];
            let ok = if let Some(ok) = apply_four_sides(name, value, "margin", &mut margins) {
                [
                    rule.margin_top,
                    rule.margin_right,
                    rule.margin_bottom,
                    rule.margin_left,
                ] = margins;
                ok
            } else if let Some(ok) = apply_four_sides(name, value, "padding", &mut rule.pad) {
                ok
            } else {
                weavon_ast::match_name! { name,
                    "size" => set(&mut rule.size, parse_page_size(value)),
                    "background" => set(&mut rule.fill, parse_background_shorthand(value)),
                    "background-color" => set(&mut rule.fill, parse_background_color(value)),
                    "counter-reset" | "counter-increment" => {
                        let reset = name == "counter-reset";
                        if let Some(mut items) = parse_counter_items(value, i64::from(!reset)) {
                            if reset {
                                rule.page_counter_start = None;
                                let mut ok = true;
                                for (key, start) in &items {
                                    if key.eq_ignore_ascii_case("page") {
                                        rule.page_counter_start = u64::try_from(*start).ok();
                                        ok &= rule.page_counter_start.is_some();
                                    }
                                }
                                items.retain(|(key, _)| !key.eq_ignore_ascii_case("page"));
                                rule.counter_resets = Some(items);
                                ok
                            } else {
                                rule.counter_increments = Some(items);
                                true
                            }
                        } else {
                            false
                        }
                    },
                    _ => {
                        apply_page_border(notes, label, name, value, &mut rule.borders);
                        true
                    }
                }
            };
            if !ok {
                notes.value(label, name, value);
            }
        } else if !decl.trim().is_empty() {
            notes.rule(decl, "");
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
    }
    if count >= MAX_DECLARATIONS {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b';') {
            i += 1;
        }
        if i < bytes.len() {
            notes.limit("declaration");
        }
    }
}

fn apply_page_border(
    notes: &mut Notes,
    label: &str,
    name: &str,
    value: &str,
    edges: &mut [BorderEdge; 4],
) {
    if name == "border" || name.starts_with("border-") {
        apply_border_property(
            name,
            value,
            &value.to_ascii_lowercase(),
            edges,
            notes,
            label,
        );
    } else {
        notes.property(label, name, value);
    }
}

/// Parses a `counter-reset` or `counter-increment` list. Each entry is a
/// counter name with an optional signed integer, defaulting to `default`.
fn parse_counter_items(value: &str, default: i64) -> Option<Vec<(String, i64)>> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    if trimmed.is_empty() {
        return None;
    }
    let mut tokens = trimmed.split_whitespace().peekable();
    let mut out = Vec::new();
    while let Some(token) = tokens.next() {
        if !is_css_ident(token) || token.len() > MAX_STRING_NAME_BYTES {
            return None;
        }
        let value = match tokens.peek() {
            Some(next) => match next.parse::<i64>() {
                Ok(parsed) => {
                    tokens.next();
                    parsed
                }
                Err(_) => default,
            },
            None => default,
        };
        out.push((token.to_owned(), value));
    }
    Some(out)
}

pub(super) fn apply_margin_box(
    mbox: &mut super::page_rules::MarginBoxStyle,
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        let ok = if let Some(ok) = apply_four_sides(name, value, "padding", &mut mbox.pad) {
            ok
        } else if let Some(ok) = apply_four_sides(name, value, "margin", &mut mbox.margin) {
            ok
        } else {
            match CssProp::parse(name) {
                Some(CssProp::Content) => {
                    set(&mut mbox.content, parse_content_with(value, notes, label))
                }
                Some(CssProp::FontSize) => set(&mut mbox.font_size, size(value)),
                Some(CssProp::Color) => set(&mut mbox.color, parse_color(value)),
                Some(CssProp::FontWeight) => set(&mut mbox.bold, is_bold(&lower)),
                Some(CssProp::FontStyle) => set(&mut mbox.italic, is_slanted(&lower)),
                Some(CssProp::FontFamily) => set(&mut mbox.family, FontFamily::parse(value)),
                Some(CssProp::TextAlign) => set(&mut mbox.text_align, Align::parse(value)),
                Some(CssProp::Background) => set(&mut mbox.fill, parse_background_shorthand(value)),
                Some(CssProp::BackgroundColor) => {
                    set(&mut mbox.fill, parse_background_color(value))
                }
                Some(CssProp::Width) => set(&mut mbox.width, parse_flex_basis(value)),
                Some(CssProp::Height) => set(&mut mbox.height, parse_flex_basis(value)),
                Some(CssProp::VerticalAlign) => {
                    set(&mut mbox.vertical_align, MarginVAlign::parse(value))
                }
                Some(CssProp::LineHeight) => set(&mut mbox.line_height, line_height(value)),
                Some(CssProp::WhiteSpace) => set(&mut mbox.white_space, WhiteSpace::parse(value)),
                Some(CssProp::Overflow) => set(&mut mbox.overflow, Overflow::parse(value)),
                Some(CssProp::TextOverflow) => {
                    set(&mut mbox.text_overflow, TextOverflow::parse(value))
                }
                _ => {
                    apply_page_border(notes, label, name, value, &mut mbox.borders);
                    true
                }
            }
        };
        if !ok {
            notes.value(label, name, value);
        }
    }
}

pub(crate) fn parse_page_size(value: &str) -> Option<PageSize> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(direct) = PageSize::parse(trimmed) {
        return Some(direct);
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if let [t0, t1] = tokens.as_slice() {
        let a = t0.to_ascii_lowercase();
        let b = t1.to_ascii_lowercase();
        let orient = |name: &str, mode: &str| -> Option<PageSize> {
            let base = PageSize::parse(name)?;
            let (w, h) = base.dimensions();
            match mode {
                "landscape" => Some(PageSize::Custom {
                    width_pt: w.max(h),
                    height_pt: w.min(h),
                }),
                "portrait" => Some(PageSize::Custom {
                    width_pt: w.min(h),
                    height_pt: w.max(h),
                }),
                _ => None,
            }
        };
        if let Some(ps) = orient(&a, &b).or_else(|| orient(&b, &a)) {
            return Some(ps);
        }
        // Two whitespace-separated lengths: e.g. `210mm 297mm` or `6in 9in`.
        let w = parse_points(t0).filter(|p| *p > 0.0)?;
        let h = parse_points(t1).filter(|p| *p > 0.0)?;
        return Some(PageSize::Custom {
            width_pt: w,
            height_pt: h,
        });
    }
    None
}

/// Parses `counter-reset: page N` (or `counter-reset: none`). The value is
/// the 1-based number of the page that the reset applies to.
pub(super) fn parse_non_neg_pts(value: &str) -> Option<f64> {
    parse_points(value).filter(|p| p.is_finite() && *p >= 0.0)
}

/// Parses the argument of `leader()` as a single quoted string. A dot string
/// fills with dots and a space string fills with spaces. Every other value,
/// including an empty string, is unsupported.
pub(super) fn parse_leader(args: &str) -> Option<LeaderKind> {
    let trimmed = args.trim();
    let quote = trimmed.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let (text, end) = parse_css_string(trimmed, 0)?;
    if end != trimmed.len() {
        return None;
    }
    match text.as_str() {
        "." => Some(LeaderKind::Dots),
        " " => Some(LeaderKind::Space),
        _ => None,
    }
}

/// Parses `target-counter(attr(href [url]), page [, style])`. Returns the
/// counter style, or `None` when the expression is not one the engine uses.
pub(super) fn parse_target_counter_page(args: &str) -> Option<CounterStyle> {
    let mut parts = split_top_level_commas(args);
    let p0 = parts.next()?;
    let p1 = parts.next()?;
    let style = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let url_arg = p0.trim();
    let (attr_head, attr_rest) = url_arg.split_at_checked(5)?;
    let attr_inner = attr_rest.strip_suffix(')')?;
    if !attr_head.eq_ignore_ascii_case("attr(") {
        return None;
    }
    let mut attr_tokens = attr_inner.split_whitespace();
    let valid_href = attr_tokens.next()?.eq_ignore_ascii_case("href")
        && attr_tokens
            .next()
            .is_none_or(|kind| kind.eq_ignore_ascii_case("url"))
        && attr_tokens.next().is_none();
    if !valid_href {
        return None;
    }
    if !p1.trim().eq_ignore_ascii_case("page") {
        return None;
    }
    match style {
        Some(style) if is_css_ident(style.trim()) => {
            Some(CounterStyle::parse(style).unwrap_or_default())
        }
        Some(_) => None,
        None => Some(CounterStyle::Decimal),
    }
}

/// Parses a CSS `content:` value into `Some(None)` for `none`/`normal`, or
/// `Some(Some(items))` for quoted strings, `counter(page)`, `counter(pages)`,
/// `counter(group-pages)`, `string(...)`, `target-counter(attr(href), page)`,
/// and `leader('.')` / `leader(" ")`.
#[cfg(test)]
pub(crate) fn parse_content(value: &str) -> Option<Option<Vec<ContentItem>>> {
    parse_content_with(value, &mut Notes::silent(), "")
}

enum ContentToken<'a> {
    Str(String),
    Func(&'a str, &'a str),
    Bare,
}

fn next_content_token<'a>(input: &'a str, i: &mut usize) -> Option<Option<ContentToken<'a>>> {
    let bytes = input.as_bytes();
    while *i < bytes.len() && bytes[*i].is_ascii_whitespace() {
        *i += 1;
    }
    let &b = bytes.get(*i)?;
    if b == b'"' || b == b'\'' {
        let Some((text, next_i)) = parse_css_string(input, *i) else {
            return Some(None);
        };
        *i = next_i;
        return Some(Some(ContentToken::Str(text)));
    }
    let start = *i;
    while *i < bytes.len()
        && (bytes[*i].is_ascii_alphanumeric() || bytes[*i] == b'-' || bytes[*i] == b'_')
    {
        *i += 1;
    }
    let func = str_range(input, start, *i);
    if bytes.get(*i) != Some(&b'(') {
        while *i < bytes.len() && !bytes[*i].is_ascii_whitespace() {
            *i += 1;
        }
        return Some(Some(ContentToken::Bare));
    }
    let Some((args, next_i)) = scan_parens(input, *i) else {
        return Some(None);
    };
    *i = next_i;
    Some(Some(ContentToken::Func(func, args)))
}

pub(super) fn parse_content_with(
    value: &str,
    notes: &mut Notes,
    label: &str,
) -> Option<Option<Vec<ContentItem>>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("normal") {
        return Some(None);
    }
    let mut i = 0usize;
    let mut items = Vec::new();
    let mut total_text_bytes = 0usize;
    let mut parsed_any = false;
    while items.len() < MAX_CONTENT_ITEMS {
        let Some(token) = next_content_token(trimmed, &mut i) else {
            break;
        };
        match token? {
            ContentToken::Str(text) => {
                parsed_any = true;
                if text.len() > MAX_CONTENT_TEXT_BYTES - total_text_bytes {
                    notes.limit("content text");
                }
                if !text.is_empty() && total_text_bytes < MAX_CONTENT_TEXT_BYTES {
                    let remaining = MAX_CONTENT_TEXT_BYTES - total_text_bytes;
                    let clipped = truncate_utf8(&text, remaining);
                    if !clipped.is_empty() {
                        total_text_bytes += clipped.len();
                        items.push(ContentItem::Text(clipped.to_owned()));
                    }
                }
            }
            ContentToken::Bare => notes.value(label, "content", value),
            ContentToken::Func(func, args) => {
                if let Some(item) = content_function(func, args, notes, label, value) {
                    items.push(item);
                    parsed_any = true;
                } else {
                    notes.value(label, "content", value);
                }
            }
        }
    }
    if !str_from(trimmed, i).trim().is_empty() {
        notes.limit("content item");
    }
    parsed_any.then_some(Some(items))
}

fn content_function(
    name: &str,
    args: &str,
    notes: &mut Notes,
    label: &str,
    value: &str,
) -> Option<ContentItem> {
    let ident = |s: &str| s.len() <= MAX_STRING_NAME_BYTES && is_css_ident(s);
    let mut parts = args.split(',').map(str::trim);
    let first = parts.next()?;
    let second = parts.next();
    weavon_ast::match_name! { name.to_ascii_lowercase().as_str(),
        "counter" => {
            if !ident(first) || parts.next().is_some() {
                return None;
            }
            let style = match second {
                None => CounterStyle::Decimal,
                Some(style) if ident(style) => CounterStyle::parse(style).unwrap_or_else(|| {
                    notes.value(label, "content", value);
                    CounterStyle::Decimal
                }),
                _ => return None,
            };
            Some(if first.eq_ignore_ascii_case("page") {
                ContentItem::CounterPage(style)
            } else if first.eq_ignore_ascii_case("pages") {
                ContentItem::CounterPages(style)
            } else if first.eq_ignore_ascii_case("group-pages") {
                ContentItem::CounterGroupPages(style)
            } else {
                ContentItem::CounterNamed(first.to_owned(), style)
            })
        },
        "counters" => {
            let parts: Vec<&str> = split_top_level_commas(args).map(str::trim).collect();
            let name = *parts.first()?;
            let separator_raw = *parts.get(1)?;
            let (separator, end) = parse_css_string(separator_raw, 0)?;
            if end != separator_raw.len() || !ident(name) || parts.len() > 3 {
                return None;
            }
            let style = match parts.get(2) {
                None => CounterStyle::Decimal,
                Some(style) if ident(style) => CounterStyle::parse(style).unwrap_or_else(|| {
                    notes.value(label, "content", value);
                    CounterStyle::Decimal
                }),
                _ => return None,
            };
            Some(ContentItem::Counters(name.to_owned(), separator, style))
        },
        "attr" => (ident(first) && second.is_none()).then(|| ContentItem::Attr(first.to_owned())),
        "string" => {
            if !ident(first) || parts.next().is_some() {
                return None;
            }
            let policy = weavon_ast::match_name! { second.unwrap_or("first").to_ascii_lowercase().as_str(),
                "last" => StringPolicy::Last,
                "start" => StringPolicy::Start,
                "first-except" => StringPolicy::FirstExcept,
                "first" => StringPolicy::First,
                _ => return None,
            };
            Some(ContentItem::StringRef(first.to_owned(), policy))
        },
        "target-counter" => parse_target_counter_page(args).map(ContentItem::TargetCounterPage),
        "leader" => parse_leader(args).map(ContentItem::Leader),
        _ => None,
    }
}

/// Parses a CSS `string-set` declaration into its assignments. Each
/// assignment is a comma-separated `name <content-list>` pair.
pub(super) fn parse_string_sets(value: &str) -> Option<Vec<StringSet>> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    if trimmed.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for part in split_top_level_commas(trimmed) {
        if out.len() >= MAX_CONTENT_ITEMS {
            return None;
        }
        let part = part.trim();
        if part.is_empty() {
            return None;
        }
        let split = part.find(char::is_whitespace)?;
        let name = part[..split].trim();
        let rest = part[split..].trim();
        if name.is_empty()
            || name.len() > MAX_STRING_NAME_BYTES
            || !is_css_ident(name)
            || rest.is_empty()
        {
            return None;
        }
        let pieces = parse_string_pieces(rest)?;
        out.push(StringSet {
            name: name.to_owned(),
            pieces,
        });
    }
    (!out.is_empty()).then_some(out)
}

/// Parses the content list of one `string-set` assignment.
fn parse_string_pieces(rest: &str) -> Option<Vec<StringPiece>> {
    let mut i = 0usize;
    let mut pieces = Vec::new();
    let mut text_bytes = 0usize;
    while pieces.len() < MAX_CONTENT_ITEMS {
        let Some(token) = next_content_token(rest, &mut i) else {
            break;
        };
        match token? {
            ContentToken::Str(text) => {
                let remaining = MAX_STRING_SET_LITERAL_BYTES.saturating_sub(text_bytes);
                let clipped = truncate_utf8(&text, remaining);
                if !clipped.is_empty() {
                    text_bytes += clipped.len();
                    pieces.push(StringPiece::Text(clipped.to_owned()));
                }
            }
            ContentToken::Bare => return None,
            ContentToken::Func(func, args) => {
                weavon_ast::match_name! { func.to_ascii_lowercase().as_str(),
                    "attr" => {
                        let name = args.trim();
                        if name.is_empty()
                            || name.len() > MAX_STRING_NAME_BYTES
                            || !is_css_ident(name)
                        {
                            return None;
                        }
                        pieces.push(StringPiece::Attr(name.to_owned()));
                    },
                    "content" => {
                        let piece = weavon_ast::match_name! { args.trim().to_ascii_lowercase().as_str(),
                            "" | "text" => StringPiece::ContentText,
                            "before" => StringPiece::Before,
                            "after" => StringPiece::After,
                            "first-letter" => StringPiece::FirstLetter,
                            _ => return None,
                        };
                        pieces.push(piece);
                    },
                    _ => return None,
                }
            }
        }
    }
    (!pieces.is_empty()).then_some(pieces)
}
