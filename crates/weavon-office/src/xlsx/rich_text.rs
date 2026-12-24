use weavon_ast::Inline;

use super::cells::StringItem;
use super::text_inlines;

pub(super) fn struck_inlines(item: &StringItem<'_>) -> Option<Vec<Inline>> {
    if item.plain.is_some() || !item.runs.iter().any(|&(_, strike)| strike) {
        return None;
    }
    let whitespace = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
    let mut tokens = Vec::<(bool, Inline)>::new();
    for &(ref text, strike) in &item.runs {
        for inline in text_inlines(text) {
            if whitespace(&inline)
                && let Some((previous_strike, previous)) = tokens.last_mut()
                && whitespace(previous)
            {
                if matches!(inline, Inline::SoftBreak) {
                    *previous = inline;
                }
                *previous_strike &= strike;
            } else {
                tokens.push((strike, inline));
            }
        }
    }
    let mut output = Vec::new();
    let mut group = Vec::new();
    for (strike, inline) in tokens {
        if strike {
            group.push(inline);
        } else {
            if !group.is_empty() {
                output.push(Inline::Strikeout(std::mem::take(&mut group)));
            }
            output.push(inline);
        }
    }
    if !group.is_empty() {
        output.push(Inline::Strikeout(group));
    }
    Some(output)
}
