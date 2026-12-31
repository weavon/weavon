use crate::*;
use Error::Invalid;
pub(crate) fn stored(text: &str, scale: i8) -> Result<i128> {
    if text.len() > 128 || !(-30..=30).contains(&scale) {
        return Err(Invalid);
    }
    let (raw, exp) = match text.split_once(['e', 'E']) {
        Some((a, b)) => (a, b.parse::<i16>().map_err(|_| Invalid)?),
        None => (text, 0),
    };
    let digits = raw.strip_prefix('-').map_or(raw, |v| v);
    let (whole, fraction) = match digits.split_once('.') {
        Some(parts) => parts,
        None => (digits, ""),
    };
    if whole.is_empty()
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return Err(Invalid);
    }
    let mut digits = raw.replace('.', "");
    let mut power = exp
        .checked_sub(fraction.len() as i16)
        .and_then(|p| p.checked_sub(scale.into()))
        .ok_or(Invalid)?;
    while power < 0 && digits.ends_with('0') {
        digits.pop();
        power += 1;
    }
    if digits.is_empty() || digits == "-" {
        return Ok(0);
    }
    ratio(
        digits.parse().map_err(|_| Error::Unrepresentable)?,
        1,
        power,
    )
}

pub fn coefficient(text: &str, scale: i8) -> Result<i128> {
    if text.len() > 128 || !(-30..=30).contains(&scale) {
        return Err(Invalid);
    }
    let s = text.trim();
    let negative = s.starts_with('(');
    let s = if negative {
        s[1..].strip_suffix(')').ok_or(Invalid)?
    } else {
        s
    };
    let s = s.strip_suffix('%').unwrap_or(s);
    let signed = s.starts_with('-');
    if negative && signed {
        return Err(Invalid);
    }
    let s = s.strip_prefix('-').unwrap_or(s);
    let s = s.strip_prefix(['$', '£', '€', '¥']).unwrap_or(s);
    if (negative || signed) && s.starts_with(['+', '-']) {
        return Err(Invalid);
    }
    if s.contains(',') {
        let integer = s
            .trim_start_matches('-')
            .split(['.', 'E', 'e'])
            .next()
            .ok_or(Invalid)?;
        let mut parts = integer.split(',');
        if !(1..=3).contains(&parts.next().ok_or(Invalid)?.len())
            || parts.any(|p| p.len() != 3)
            || s.matches(',').count() != integer.matches(',').count()
        {
            return Err(Invalid);
        }
    }
    let mut digits = s.replace(',', "");
    if negative || signed {
        digits.insert(0, '-')
    }
    stored(&digits, scale.min(0))
}

pub(crate) fn printed_scale(raw: &str, site: &Site) -> i8 {
    if raw.trim().trim_end_matches(')').ends_with('%') && site.unit_id == "ratio" {
        site.scale + 2
    } else {
        site.scale.min(0)
    }
}
pub(crate) fn printed(raw: &str, site: &Site) -> Result<i128> {
    if !(-30..=30).contains(&site.scale) {
        return Err(Invalid);
    }
    if raw.contains('%') && !matches!(site.unit_id.as_str(), "percent" | "%" | "ratio") {
        return Err(Invalid);
    }
    let scale = printed_scale(raw, site);
    if scale > 0 {
        return Err(Error::Unrepresentable);
    }
    coefficient(raw, scale)
}

pub(crate) fn replacement(node: &Node, raw: Option<&String>) -> Result<String> {
    let Value::Number(x) = node.value else {
        return display(node);
    };
    if !matches!(
        node.site.kind,
        Kind::DocxTableCell | Kind::TexMacroOrValue | Kind::PdfExtractedValue
    ) {
        return display(node);
    }
    let before = raw.ok_or(Error::MissingEvidence)?.trim();
    let scale = printed_scale(before, &node.site);
    let value = weavon_resolve::Decimal::new(x, scale.into())
        .ok_or(Invalid)?
        .to_string();
    let digits = value.trim_start_matches('-');
    let (integer, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    let mut out = String::new();
    let parens = before.starts_with('(');
    if x < 0 {
        out.push(if parens { '(' } else { '-' })
    }
    if let Some(mark) = before
        .trim_start_matches(['(', '-'])
        .chars()
        .next()
        .filter(|c| "$€£¥".contains(*c))
    {
        out.push(mark)
    }
    for (i, c) in integer.char_indices() {
        if before.contains(',') && i > 0 && (integer.len() - i) % 3 == 0 {
            out.push(',')
        }
        out.push(c);
    }
    let decimals = before.split_once('.').map_or(0, |(_, tail)| {
        tail.bytes().take_while(u8::is_ascii_digit).count()
    });
    if decimals > 0 || !fraction.is_empty() {
        out.push('.');
        out.push_str(fraction);
        out.extend(std::iter::repeat_n(
            '0',
            decimals.saturating_sub(fraction.len()),
        ));
    }
    if before.trim_end_matches(')').ends_with('%') {
        out.push('%')
    }
    if x < 0 && parens {
        out.push(')')
    }
    Ok(out)
}

pub(crate) fn restatements(text: &str, source: &Node) -> usize {
    let Value::Number(value) = source.value else {
        return 0;
    };
    let mut count = 0;
    let mut start = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        if c.is_ascii_digit() || "$£¥€-+.,()%".contains(c) {
            start.get_or_insert(at);
        } else if let Some(begin) = start.take() {
            let token = text[begin..at]
                .trim_matches(['.', ','])
                .trim_start_matches('+');
            if !token.bytes().any(|b| b.is_ascii_digit())
                || text[..begin].ends_with(char::is_alphabetic)
                || c.is_alphabetic()
            {
                continue;
            }
            let token = if token.starts_with('(') == token.ends_with(')') {
                token
            } else {
                token.trim_matches(['(', ')'])
            };
            if printed(token, &source.site) == Ok(value) {
                count += 1;
            }
        }
    }
    count
}
