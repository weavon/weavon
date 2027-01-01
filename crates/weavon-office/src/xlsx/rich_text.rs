use weavon_ast::Inline;

use super::cells::StringItem;
use super::text_inlines;

#[cold]
#[inline(never)]
pub(super) fn struck_inlines(item: &StringItem<'_>) -> Option<Vec<Inline>> {
    if item.plain.is_some() || !item.runs.iter().any(|run| run.struck) {
        return None;
    }
    let whitespace = |inline: &Inline| matches!(inline, Inline::Space | Inline::SoftBreak);
    let mut tokens = Vec::<(bool, Inline)>::new();
    for run in &item.runs {
        for inline in text_inlines(&run.text) {
            if whitespace(&inline)
                && let Some((previous_strike, previous)) = tokens.last_mut()
                && whitespace(previous)
            {
                if matches!(inline, Inline::SoftBreak) {
                    *previous = inline;
                }
                *previous_strike &= run.struck;
            } else {
                tokens.push((run.struck, inline));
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
