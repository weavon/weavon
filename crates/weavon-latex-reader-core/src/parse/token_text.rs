use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

pub fn name_in_cow<'a, 't>(
    mut tokens: impl Iterator<Item = &'t Tok>,
    input: &'a str,
    pool: &TextPool,
) -> Option<std::borrow::Cow<'a, str>> {
    let mut first = tokens.next()?;
    while first.tag() == KindTag::Space {
        first = tokens.next()?;
    }
    if first.tag() != KindTag::Open {
        return None;
    }
    let second = tokens.next()?;
    if second.tag() == KindTag::Close {
        return Some(std::borrow::Cow::Borrowed(""));
    }
    let third = tokens.next()?;
    if third.tag() == KindTag::Close {
        if second.span.is_source() {
            let start = second.span.byte_start();
            return Some(std::borrow::Cow::Borrowed(
                input.at(start..start + second.span.len()),
            ));
        }
        return Some(std::borrow::Cow::Owned(second.text(input, pool).to_owned()));
    }
    let mut name = String::new();
    name.push_str(second.text(input, pool));
    name.push_str(third.text(input, pool));
    for tok in tokens {
        if tok.tag() == KindTag::Close {
            return Some(std::borrow::Cow::Owned(name));
        }
        name.push_str(tok.text(input, pool));
    }
    None
}

pub fn name_in<'a>(
    tokens: impl Iterator<Item = &'a Tok>,
    input: &str,
    pool: &TextPool,
) -> Option<Text> {
    name_in_cow(tokens, input, pool).map(|name| text_from(&name))
}

pub fn without_comments() -> impl FnMut(&Tok) -> bool {
    let mut comment = false;
    move |tok| {
        let keep = tok.tag() != KindTag::Comment && !(comment && tok.tag() == KindTag::Newline);
        comment = tok.tag() == KindTag::Comment;
        keep
    }
}

pub fn tokens_text_in(tokens: &[Tok], input: &str, pool: &TextPool) -> Text {
    tokens_text_impl(tokens, input, pool, None).unwrap_or_default()
}

pub fn tokens_text_in_checked(
    tokens: &[Tok],
    input: &str,
    pool: &TextPool,
    context: &Context,
) -> R<Text> {
    tokens_text_impl(tokens, input, pool, Some(context))
}

#[inline(never)]
fn tokens_text_impl(
    tokens: &[Tok],
    input: &str,
    pool: &TextPool,
    context: Option<&Context>,
) -> R<Text> {
    if tokens.is_empty() {
        return Ok(Text::default());
    }
    let mut cap = 0usize;
    for (ci, chunk) in tokens.chunks(DEADLINE_STEPS).enumerate() {
        if ci > 0 && context.is_some_and(|ctx| ctx.check_deadline().is_err()) {
            return Err(Stop::Late);
        }
        for tok in chunk {
            cap += tok.span.len();
        }
    }
    let mut out = Text::with_capacity(cap);
    let mut src_start: Option<usize> = None;
    let mut src_end = 0usize;
    for (ci, chunk) in tokens.chunks(DEADLINE_STEPS).enumerate() {
        if ci > 0 && context.is_some_and(|ctx| ctx.check_deadline().is_err()) {
            return Err(Stop::Late);
        }
        for tok in chunk {
            if tok.span.is_source() {
                let s = tok.span.byte_start();
                let e = s + tok.span.len();
                match src_start {
                    Some(_) if s == src_end => src_end = e,
                    Some(start) => {
                        out.push_str(input.at(start..src_end));
                        src_start = Some(s);
                        src_end = e;
                    }
                    None => {
                        src_start = Some(s);
                        src_end = e;
                    }
                }
            } else {
                if let Some(start) = src_start.take() {
                    out.push_str(input.at(start..src_end));
                }
                out.push_str(tok.text(input, pool));
            }
        }
    }
    if let Some(start) = src_start {
        out.push_str(input.at(start..src_end));
    }
    Ok(out)
}

pub fn skip_option_gap(tokens: &mut Ahead, line_ends: usize) -> (usize, bool) {
    let mut seen = 0;
    let mut skip = 0;
    while let Some(tok) = tokens.next_if(|tok| match tok.kind() {
        Kind::Space | Kind::Comment => true,
        Kind::Newline => seen < line_ends,
        _ => false,
    }) {
        seen += usize::from(tok.tag() == KindTag::Newline);
        skip += 1;
    }
    (skip, seen > 0)
}

/// The number of `[n]`. A number too large for `usize` is `usize::MAX`:
/// no input has so many arguments.
pub fn parameter_count(text: &str) -> Option<usize> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(text.parse().unwrap_or(usize::MAX))
}

impl Parser<'_, '_> {
    pub fn tokenize(&mut self, text: &str, literate_haskell: bool) -> R<Vec<Tok>> {
        crate::tokens::tokenize_into_arena(text, &mut self.pool, literate_haskell, self.context)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub fn pool_arena_len(&self) -> usize {
        self.pool.arena_len()
    }
}
