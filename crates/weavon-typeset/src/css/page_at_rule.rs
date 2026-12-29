use super::box_declarations::{
    apply_border_property, parse_flex_basis, parse_four_values, parse_padding_value,
};
use super::*;
use weavon_ast::slicing::SliceExt as _;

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

/// Parses `:first`, `:left`, `:right`, `:blank`, `:nth(An+B)`, or
/// `:nth(An+B of <name>)`.
pub(super) fn parse_page_pseudo(rest: &str) -> Option<PagePseudo> {
    if rest.eq_ignore_ascii_case(":first") {
        Some(PagePseudo::First)
    } else if rest.eq_ignore_ascii_case(":left") {
        Some(PagePseudo::Left)
    } else if rest.eq_ignore_ascii_case(":right") {
        Some(PagePseudo::Right)
    } else if rest.eq_ignore_ascii_case(":blank") {
        Some(PagePseudo::Blank)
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
    let lower = inner.to_ascii_lowercase();
    let Some(at) = lower.find(" of ") else {
        return Some((inner.trim(), None));
    };
    let an_plus_b = inner.get(..at)?.trim();
    let name = inner.get(at + 4..)?.trim();
    if !is_css_ident(name) || name.len() > MAX_STRING_NAME_BYTES {
        return None;
    }
    Some((an_plus_b, Some(name.to_owned())))
}

/// Parses a CSS `An+B` microsyntax expression, e.g. `1`, `odd`, `2n+1`,
/// `-n+3`, `n`, `3n`.
pub(super) fn parse_an_plus_b(expr: &str) -> Option<(i64, i64)> {
    let compact: String = expr
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    weavon_ast::match_name! { compact.as_str(),
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        "" => return None,
        _ => {}
    }
    let Some(n_at) = compact.find('n') else {
        return Some((0, compact.parse().ok()?));
    };
    let a = match compact.at(..n_at) {
        "" | "+" => 1,
        "-" => -1,
        digits => digits.parse().ok()?,
    };
    let tail = compact.at(n_at + 1..);
    let b = if tail.is_empty() {
        0
    } else {
        tail.parse().ok()?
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
) -> bool {
    let trimmed = prelude.trim();
    if strip_at_page_prefix(trimmed).is_none() {
        return false;
    }
    for part in trimmed.split(',') {
        if *selector_budget == 0 {
            break;
        }
        *selector_budget -= 1;
        let part = part.trim();
        let rest = strip_at_page_prefix(part).unwrap_or(part);
        if let Some(page) = parse_page_selector_body(rest)
            && !targets.pages.contains(&page)
        {
            targets.pages.push(page);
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
pub(super) fn parse_page_block(body: &str, rule: &mut PageRule) {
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
            if let Some(pos) = MarginBoxPos::parse(at_name) {
                let decls = declarations(box_body);
                let mut mbox = MarginBoxRule::default();
                apply_margin_box(&mut mbox, &decls);
                match &mut rule.boxes[pos.index()] {
                    Some(existing) => existing.merge(&mbox),
                    slot @ None => *slot = Some(mbox),
                }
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
            let lower = value.to_ascii_lowercase();
            weavon_ast::match_name! { name.as_str(),
                "size" => rule.size = parse_page_size(value).or(rule.size),
                "margin" => {
                    if let Some((t, r, b, l)) = parse_four_margins(value) {
                        rule.margin_top = Some(t);
                        rule.margin_right = Some(r);
                        rule.margin_bottom = Some(b);
                        rule.margin_left = Some(l);
                    }
                },
                "margin-top" => {
                    rule.margin_top = parse_non_neg_pts(value).or(rule.margin_top);
                },
                "margin-right" => {
                    rule.margin_right = parse_non_neg_pts(value).or(rule.margin_right);
                },
                "margin-bottom" => {
                    rule.margin_bottom = parse_non_neg_pts(value).or(rule.margin_bottom);
                },
                "margin-left" => {
                    rule.margin_left = parse_non_neg_pts(value).or(rule.margin_left);
                },
                "padding" => {
                    if let Some([t, r, b, l]) = parse_padding_value(value) {
                        rule.pad_top = Some(t);
                        rule.pad_right = Some(r);
                        rule.pad_bottom = Some(b);
                        rule.pad_left = Some(l);
                    }
                },
                "padding-top" => rule.pad_top = parse_non_neg_pts(value).or(rule.pad_top),
                "padding-right" => rule.pad_right = parse_non_neg_pts(value).or(rule.pad_right),
                "padding-bottom" => rule.pad_bottom = parse_non_neg_pts(value).or(rule.pad_bottom),
                "padding-left" => rule.pad_left = parse_non_neg_pts(value).or(rule.pad_left),
                "background" => {
                    if let Some(color) = parse_background_shorthand(value) {
                        rule.fill = Some(color);
                    }
                },
                "background-color" => {
                    if let Some(color) = parse_background_color(value) {
                        rule.fill = Some(color);
                    }
                },
                "border" | "border-color" | "border-width" | "border-style" | "border-top"
                | "border-right" | "border-bottom" | "border-left" | "border-top-color"
                | "border-right-color" | "border-bottom-color" | "border-left-color"
                | "border-top-width" | "border-right-width" | "border-bottom-width"
                | "border-left-width" | "border-top-style" | "border-right-style"
                | "border-bottom-style" | "border-left-style" => {
                    apply_border_property(&name, value, &lower, &mut rule.borders);
                },
                "counter-reset" => {
                    if let Some(items) = parse_counter_items(value, 0) {
                        let mut custom = Vec::new();
                        for (name, value) in items {
                            if name.eq_ignore_ascii_case("page") {
                                if let Ok(start) = u64::try_from(value) {
                                    rule.page_counter_start = Some(start);
                                }
                            } else {
                                custom.push((name, value));
                            }
                        }
                        if !custom.is_empty() {
                            rule.counter_resets = custom;
                        }
                    }
                },
                "counter-increment" => {
                    if let Some(items) = parse_counter_items(value, 1) {
                        let custom: Vec<(String, i64)> = items
                            .into_iter()
                            .filter(|(name, _)| !name.eq_ignore_ascii_case("page"))
                            .collect();
                        if !custom.is_empty() {
                            rule.counter_increments = custom;
                        }
                    }
                },
                _ => {}
            }
        }
        if i < bytes.len() && bytes[i] == b';' {
            i += 1;
        }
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

/// Applies the declarations of one margin-box at-rule.
pub(super) fn apply_margin_box(mbox: &mut MarginBoxRule, decls: &[(String, String)]) {
    for (name, value) in decls {
        let lower = value.to_ascii_lowercase();
        weavon_ast::match_name! { name.as_str(),
            "content" => {
                if let Some(parsed) = parse_content(value) {
                    mbox.content = Some(parsed);
                }
            },
            "font-size" => mbox.font_size = size(value).or(mbox.font_size),
            "color" => mbox.color = parse_color(value).or(mbox.color),
            "font-weight" => mbox.bold = Some(is_bold(&lower)),
            "font-style" => mbox.italic = Some(is_slanted(&lower)),
            "font-family" => mbox.family = FontFamily::parse(value).or(mbox.family.take()),
            "text-align" => mbox.text_align = Align::parse(value).or(mbox.text_align),
            "width" => {
                if let Some(basis) = parse_flex_basis(value) {
                    mbox.width = Some(basis);
                }
            },
            "height" => {
                if let Some(basis) = parse_flex_basis(value) {
                    mbox.height = Some(basis);
                }
            },
            "vertical-align" => {
                mbox.vertical_align = MarginVAlign::parse(value).or(mbox.vertical_align);
            },
            "padding" => {
                if let Some([t, r, b, l]) = parse_padding_value(value) {
                    mbox.pad_top = Some(t);
                    mbox.pad_right = Some(r);
                    mbox.pad_bottom = Some(b);
                    mbox.pad_left = Some(l);
                }
            },
            "padding-top" => mbox.pad_top = parse_non_neg_pts(value).or(mbox.pad_top),
            "padding-right" => mbox.pad_right = parse_non_neg_pts(value).or(mbox.pad_right),
            "padding-bottom" => mbox.pad_bottom = parse_non_neg_pts(value).or(mbox.pad_bottom),
            "padding-left" => mbox.pad_left = parse_non_neg_pts(value).or(mbox.pad_left),
            "margin" => {
                if let Some([t, r, b, l]) = parse_four_values(value, parse_non_neg_pts) {
                    mbox.margin_top = Some(t);
                    mbox.margin_right = Some(r);
                    mbox.margin_bottom = Some(b);
                    mbox.margin_left = Some(l);
                }
            },
            "margin-top" => mbox.margin_top = parse_non_neg_pts(value).or(mbox.margin_top),
            "margin-right" => mbox.margin_right = parse_non_neg_pts(value).or(mbox.margin_right),
            "margin-bottom" => mbox.margin_bottom = parse_non_neg_pts(value).or(mbox.margin_bottom),
            "margin-left" => mbox.margin_left = parse_non_neg_pts(value).or(mbox.margin_left),
            "line-height" => mbox.line_height = line_height(value).or(mbox.line_height),
            "white-space" => mbox.white_space = WhiteSpace::parse(value).or(mbox.white_space),
            "overflow" => mbox.overflow = Overflow::parse(value).or(mbox.overflow),
            "text-overflow" => {
                mbox.text_overflow = TextOverflow::parse(value).or(mbox.text_overflow);
            },
            "background" => {
                if let Some(color) = parse_background_shorthand(value) {
                    mbox.fill = Some(color);
                }
            },
            "background-color" => {
                if let Some(color) = parse_background_color(value) {
                    mbox.fill = Some(color);
                }
            },
            "border" | "border-color" | "border-width" | "border-style" | "border-top"
            | "border-right" | "border-bottom" | "border-left" | "border-top-color"
            | "border-right-color" | "border-bottom-color" | "border-left-color"
            | "border-top-width" | "border-right-width" | "border-bottom-width"
            | "border-left-width" | "border-top-style" | "border-right-style"
            | "border-bottom-style" | "border-left-style" => {
                apply_border_property(name, value, &lower, &mut mbox.borders);
            },
            _ => {}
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
                    } else if is_css_ident(first) && first.len() <= MAX_STRING_NAME_BYTES {
                        items.push(ContentItem::CounterNamed(first.to_owned(), style));
                        parsed_any = true;
                    }
                },
                "attr" => {
                    let name = args.trim();
                    if is_css_ident(name) && !name.is_empty() && name.len() <= MAX_STRING_NAME_BYTES {
                        items.push(ContentItem::Attr(name.to_owned()));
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

/// Parses a CSS `string-set` declaration into its assignments. Each
/// assignment is a comma-separated `name <content-list>` pair.
pub(super) fn parse_string_sets(value: &str) -> Option<Vec<StringSet>> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let mut out = Vec::new();
    for part in split_top_level_commas(trimmed) {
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
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    let mut pieces = Vec::new();
    let mut text_bytes = 0usize;
    while i < bytes.len() && pieces.len() < MAX_CONTENT_ITEMS {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let b = bytes[i];
        if b == b'"' || b == b'\'' {
            let (text, next_i) = parse_css_string(rest, i)?;
            let remaining = MAX_STRING_SET_LITERAL_BYTES.saturating_sub(text_bytes);
            let clipped = truncate_utf8(&text, remaining);
            if !clipped.is_empty() {
                text_bytes += clipped.len();
                pieces.push(StringPiece::Text(clipped.to_owned()));
            }
            i = next_i;
            continue;
        }
        let start = i;
        while i < bytes.len()
            && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
        {
            i += 1;
        }
        let func = str_range(rest, start, i);
        if bytes.get(i) != Some(&b'(') {
            return None;
        }
        let (args, next_i) = scan_parens(rest, i)?;
        i = next_i;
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
    (!pieces.is_empty()).then_some(pieces)
}
