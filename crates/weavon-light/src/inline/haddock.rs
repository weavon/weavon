use std::ops::ControlFlow::{self, Break, Continue};
use weavon_ast::{Attr, Inline, MathType};
use weavon_core::shared::is_haskell_alphanum;

use super::{Atom, Cursor, DISPLAY_MATH_CLOSE, INLINE_MATH_CLOSE, Matches, Parser};

impl Parser<'_> {
    pub(super) fn haddock_escape(
        &self,
        at: &Cursor<'_>,
        look: &mut Matches<'_>,
    ) -> ControlFlow<Atom> {
        let Cursor {
            text,
            pos,
            rest,
            ch,
            after_char,
            ..
        } = *at;
        if ch == '\\' {
            let math = match rest.as_bytes().get(1) {
                Some(b'(') => Some((INLINE_MATH_CLOSE, MathType::InlineMath)),
                Some(b'[') => Some((DISPLAY_MATH_CLOSE, MathType::DisplayMath)),
                _ => None,
            };
            if let Some((close, math)) = math
                && let Some(end) = look.next_tag(close, pos + 2)
                && end > pos + 2
                && look.next('\n', pos + 2).is_none_or(|line| line > end)
            {
                return Break(Some((
                    end + 2,
                    Inline::Math(
                        math,
                        weavon_core::shared::text_from(weavon_core::shared::str_range(
                            text,
                            pos + 2,
                            end,
                        )),
                    ),
                )));
            }
            return Break(after_char.chars().next().map(|next| {
                let mut buf = [0u8; 4];
                (
                    pos + 1 + next.len_utf8(),
                    Inline::Str(weavon_core::shared::text_from(next.encode_utf8(&mut buf))),
                )
            }));
        }
        Continue(())
    }

    pub(super) fn haddock_markup(
        &self,
        at: &Cursor<'_>,
        look: &mut Matches<'_>,
    ) -> ControlFlow<Atom> {
        let Cursor {
            text,
            pos,
            ch,
            prev,
            ..
        } = *at;
        if matches!(ch, '@' | '"' | '\'' | '`' | '#')
            && (matches!(ch, '@' | '#') || !prev.is_some_and(is_haskell_alphanum))
            && let Some(end) = look.next(ch, pos + 1)
            && let Some(body) = text.get(pos + 1..end)
            && !body.is_empty()
        {
            let attr = match ch {
                '#' => {
                    return Break(Some((
                        end + 1,
                        Inline::span(
                            Attr::new(body, vec![weavon_core::shared::text_from("anchor")], vec![]),
                            vec![],
                        ),
                    )));
                }
                '"' if haddock_module(body) => Attr::new(
                    "",
                    vec![
                        weavon_core::shared::text_from("haskell"),
                        weavon_core::shared::text_from("module"),
                    ],
                    vec![],
                ),
                '\'' | '`' if !body.contains(char::is_whitespace) => Attr::new(
                    "",
                    vec![
                        weavon_core::shared::text_from("haskell"),
                        weavon_core::shared::text_from("identifier"),
                    ],
                    vec![],
                ),
                '@' => Attr::default(),
                _ => return Break(None),
            };
            return Break(Some((
                end + 1,
                Inline::code(
                    attr,
                    weavon_core::shared::text_from(body.trim_matches('\n')),
                ),
            )));
        }
        Continue(())
    }
}

fn haddock_module(body: &str) -> bool {
    let (module, anchor) = body.split_once('#').unwrap_or((body, ""));
    module.starts_with(char::is_uppercase)
        && module
            .chars()
            .all(|c| is_haskell_alphanum(c) || "._'".contains(c))
        && !anchor.contains(char::is_whitespace)
}
