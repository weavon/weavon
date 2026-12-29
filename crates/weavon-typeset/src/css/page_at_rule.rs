use super::notes::{Notes, assign, has_var};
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
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .unwrap_or(s.len());
    (str_to(s, end), str_from(s, end))
}

/// Parses `:first`, `:left`, `:right`, or `:nth(An+B of <name>)`.
pub(super) fn parse_page_pseudo(rest: &str) -> Option<PagePseudo> {
    if rest.eq_ignore_ascii_case(":first") {
        Some(PagePseudo::First)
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
        Some(PagePseudo::Nth(NthOf { a, b }, of_name?))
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
    Some(PageTarget::Pseudo(name, parse_page_pseudo(rest)?))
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
        let rest = strip_at_page_prefix(part).unwrap_or(part);
        if let Some(page) = parse_page_selector_body(rest) {
            if !targets.pages.contains(&page) {
                targets.pages.push(page);
            }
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
            // Nested margin-box at-rule, e.g. `@top-left { ... }`.
            let Some((at_name, box_body, after)) = next_block(str_from(body, i)) else {
                break;
            };
            let nested = format!("{label} {}", at_name.trim());
            if let Some(pos) = MarginBoxPos::parse(at_name) {
                let (decls, truncated) = super::declarations_with(box_body, notes);
                if truncated {
                    notes.limit("declaration");
                }
                let mut mbox = MarginBoxRule::default();
                apply_margin_box(&mut mbox, &decls, notes, &nested);
                match &mut rule.boxes[pos.index()] {
                    Some(existing) => existing.merge(&mbox),
                    slot @ None => *slot = Some(mbox),
                }
            } else {
                notes.rule(&nested, box_body);
            }
            i = body.len() - after.len();
            continue;
        }
        // Scan one declaration up to `;` or nested `@` or end, respecting quotes.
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
            let value = value.trim().trim_end_matches("!important").trim();
            if notes.capturing() && has_var(value) {
                notes.value(label, &name, value);
            }
            weavon_ast::match_name! { name.as_str(),
                "size" => assign(notes, label, &name, value, &mut rule.size, parse_page_size(value)),
                "margin" => {
                    if let Some((t, r, b, l)) = parse_four_margins(value) {
                        rule.margin_top = Some(t);
                        rule.margin_right = Some(r);
                        rule.margin_bottom = Some(b);
                        rule.margin_left = Some(l);
                    } else {
                        notes.value(label, &name, value);
                    }
                },
                "margin-top" => assign(
                    notes,
                    label,
                    &name,
                    value,
                    &mut rule.margin_top,
                    parse_non_neg_pts(value),
                ),
                "margin-right" => assign(
                    notes,
                    label,
                    &name,
                    value,
                    &mut rule.margin_right,
                    parse_non_neg_pts(value),
                ),
                "margin-bottom" => assign(
                    notes,
                    label,
                    &name,
                    value,
                    &mut rule.margin_bottom,
                    parse_non_neg_pts(value),
                ),
                "margin-left" => assign(
                    notes,
                    label,
                    &name,
                    value,
                    &mut rule.margin_left,
                    parse_non_neg_pts(value),
                ),
                "counter-reset" => {
                    if let Some(start) = parse_page_counter_reset(value) {
                        rule.page_counter_start = Some(start);
                    } else if !value.eq_ignore_ascii_case("none") {
                        notes.value(label, &name, value);
                    }
                },
                _ => notes.property(label, &name, value),
            }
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

fn margin_box_border(value: &str) -> Option<Option<(Rgb, f64)>> {
    let border = parse_border_value(value)?;
    Some(border.map(|(color, width)| (color.unwrap_or([0.78, 0.80, 0.84]), width)))
}

pub(super) fn apply_margin_box(
    mbox: &mut MarginBoxRule,
    decls: &[(String, String)],
    notes: &mut Notes,
    label: &str,
) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        if notes.capturing() && has_var(value) {
            notes.value(label, name, value);
        }
        weavon_ast::match_name! { name.as_str(),
            "content" => {
                if let Some(parsed) = parse_content(value) {
                    mbox.content = Some(parsed);
                } else {
                    notes.value(label, name, value);
                }
            },
            "font-size" => assign(notes, label, name, value, &mut mbox.font_size, size(value)),
            "color" => assign(notes, label, name, value, &mut mbox.color, parse_color(value)),
            "font-weight" => assign(notes, label, name, value, &mut mbox.bold, is_bold(&lower)),
            "font-style" => assign(notes, label, name, value, &mut mbox.italic, is_slanted(&lower)),
            "font-family" => assign(
                notes,
                label,
                name,
                value,
                &mut mbox.family,
                FontFamily::parse(value),
            ),
            "text-align" => assign(notes, label, name, value, &mut mbox.text_align, Align::parse(value)),
            "border-top" => assign(
                notes,
                label,
                name,
                value,
                &mut mbox.border_top,
                margin_box_border(value),
            ),
            "border-bottom" => assign(
                notes,
                label,
                name,
                value,
                &mut mbox.border_bottom,
                margin_box_border(value),
            ),
            _ => notes.property(label, name, value),
        }
    }
}

/// Parses a CSS `@page { size: ... }` value, supporting paper names with
/// optional `landscape`/`portrait` orientation and two whitespace-separated
/// lengths (e.g. `6in 9in`).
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
pub(super) fn parse_page_counter_reset(value: &str) -> Option<u64> {
    let mut tokens = value.split_whitespace();
    let name = tokens.next()?;
    if name.eq_ignore_ascii_case("none") {
        return None;
    }
    if !name.eq_ignore_ascii_case("page") {
        return None;
    }
    let value = tokens.next()?;
    if tokens.next().is_some() {
        return None;
    }
    value.parse::<u64>().ok()
}

pub(super) fn parse_non_neg_pts(value: &str) -> Option<f64> {
    parse_points(value).filter(|p| p.is_finite() && *p >= 0.0)
}

pub(super) fn parse_four_margins(value: &str) -> Option<(f64, f64, f64, f64)> {
    let mut parts = [0.0f64; 5];
    let mut n = 0usize;
    for tok in value.split_whitespace() {
        if n == 5 {
            return None;
        }
        parts[n] = parse_non_neg_pts(tok)?;
        n += 1;
    }
    match &parts[..n] {
        [a] => Some((*a, *a, *a, *a)),
        [v, h] => Some((*v, *h, *v, *h)),
        [t, h, b] => Some((*t, *h, *b, *h)),
        [t, r, b, l] => Some((*t, *r, *b, *l)),
        _ => None,
    }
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
    let parts = split_top_level_commas(args);
    let (Some(&p0), Some(&p1)) = (parts.first(), parts.get(1)) else {
        return None;
    };
    if parts.len() > 3 {
        return None;
    }
    let url_arg = p0.trim();
    let (attr_head, attr_rest) = url_arg.split_at_checked(5)?;
    let attr_inner = attr_rest.strip_suffix(')')?;
    if !attr_head.eq_ignore_ascii_case("attr(") {
        return None;
    }
    let attr_tokens: Vec<&str> = attr_inner.split_whitespace().collect();
    let valid_href = match attr_tokens.as_slice() {
        [name] => name.eq_ignore_ascii_case("href"),
        [name, kind] => name.eq_ignore_ascii_case("href") && kind.eq_ignore_ascii_case("url"),
        _ => false,
    };
    if !valid_href {
        return None;
    }
    if !p1.trim().eq_ignore_ascii_case("page") {
        return None;
    }
    match parts.get(2) {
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
pub(crate) fn parse_content(value: &str) -> Option<Option<Vec<ContentItem>>> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.eq_ignore_ascii_case("none") || trimmed.eq_ignore_ascii_case("normal") {
        return Some(None);
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    let mut items = Vec::new();
    let mut total_text_bytes = 0usize;
    let mut parsed_any = false;
    while i < bytes.len() && items.len() < MAX_CONTENT_ITEMS {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let (text, next_i) = parse_css_string(trimmed, i)?;
            parsed_any = true;
            if !text.is_empty() && total_text_bytes < MAX_CONTENT_TEXT_BYTES {
                let remaining = MAX_CONTENT_TEXT_BYTES - total_text_bytes;
                let clipped = truncate_utf8(&text, remaining);
                if !clipped.is_empty() {
                    total_text_bytes += clipped.len();
                    items.push(ContentItem::Text(clipped.to_owned()));
                }
            }
            i = next_i;
            continue;
        }
        // Function call token like `counter(...)`, `string(...)`, `target-counter(...)`.
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
        {
            i += 1;
        }
        let func = str_range(trimmed, start, i);
        if bytes.get(i) == Some(&b'(') {
            let (args, next_i) = scan_parens(trimmed, i)?;
            i = next_i;
            weavon_ast::match_name! { func.to_ascii_lowercase().as_str(),
                "counter" => {
                    let parts = split_top_level_commas(args);
                    let first = parts.first().map_or("", |p| p.trim());
                    let style = parts
                        .get(1)
                        .and_then(|s| CounterStyle::parse(s))
                        .unwrap_or_default();
                    if first.eq_ignore_ascii_case("page") {
                        items.push(ContentItem::CounterPage(style));
                        parsed_any = true;
                    } else if first.eq_ignore_ascii_case("pages") {
                        items.push(ContentItem::CounterPages);
                        parsed_any = true;
                    } else if first.eq_ignore_ascii_case("group-pages") {
                        items.push(ContentItem::CounterGroupPages);
                        parsed_any = true;
                    }
                },
                "string" => {
                    let mut parts = args.split(',');
                    let name = parts.next().unwrap_or("").trim();
                    if !name.is_empty() && name.len() <= MAX_STRING_NAME_BYTES && is_css_ident(name)
                    {
                        let policy = match parts
                            .next()
                            .unwrap_or("")
                            .trim()
                            .to_ascii_lowercase()
                            .as_str()
                        {
                            "last" => StringPolicy::Last,
                            "start" => StringPolicy::Start,
                            "first-except" => StringPolicy::FirstExcept,
                            _ => StringPolicy::First,
                        };
                        items.push(ContentItem::StringRef(name.to_owned(), policy));
                        parsed_any = true;
                    }
                },
                "target-counter" => {
                    if let Some(style) = parse_target_counter_page(args) {
                        items.push(ContentItem::TargetCounterPage(style));
                        parsed_any = true;
                    }
                },
                "leader" => {
                    if let Some(kind) = parse_leader(args) {
                        items.push(ContentItem::Leader(kind));
                        parsed_any = true;
                    }
                },
                _ => {}
            }
            continue;
        }
        // Unknown bare token: advance to next whitespace to avoid stalling.
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
            i += 1;
        }
    }
    parsed_any.then_some(Some(items))
}

pub(super) fn parse_string_set(value: &str) -> Option<StringSet> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let split = trimmed.find(char::is_whitespace)?;
    let name = trimmed[..split].trim();
    let rest = trimmed[split..].trim();
    if name.is_empty()
        || name.len() > MAX_STRING_NAME_BYTES
        || !is_css_ident(name)
        || rest.is_empty()
    {
        return None;
    }
    let lower = rest.to_ascii_lowercase();
    if lower.starts_with("content(") && lower.ends_with(')') {
        let inner = rest[..rest.len() - 1].get("content(".len()..)?;
        if inner.chars().all(|c| !matches!(c, '(' | ')')) {
            return Some(StringSet {
                name: name.to_owned(),
                literal: None,
            });
        }
    }
    let quote = rest.as_bytes().first().copied()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let (text, end) = parse_css_string(rest, 0)?;
    if end != rest.len() {
        return None;
    }
    let limited = truncate_utf8(&text, MAX_STRING_SET_LITERAL_BYTES);
    Some(StringSet {
        name: name.to_owned(),
        literal: Some(limited.to_owned()),
    })
}
