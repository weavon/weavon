use crate::CrateResult as Result;
use std::ops::ControlFlow::{self, Break, Continue};
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Block, Format as RawFormat, Inline, QuoteType, Target};
use weavon_core::shared;
use weavon_core::shared::is_haskell_alphanum;

use super::{Atom, Cursor, Matches, Parser};
use crate::Format;

impl Parser<'_> {
    pub(super) fn atom(
        &mut self,
        text: &str,
        pos: usize,
        prev: Option<char>,
        look: &mut Matches<'_>,
        depth: usize,
        top_level: bool,
    ) -> Result<Option<(usize, Inline)>> {
        let Some((prefix, rest)) = text.split_at_checked(pos) else {
            return Ok(None);
        };
        let Some(ch) = rest.chars().next() else {
            return Ok(None);
        };
        let Some(after_char) = rest.get(ch.len_utf8()..) else {
            return Ok(None);
        };
        let at = Cursor {
            text,
            pos,
            prefix,
            rest,
            ch,
            after_char,
            prev,
            depth,
            top_level,
        };
        // Returns from `atom` with the result of the first reader that stops
        // the search.
        macro_rules! first {
            ($($found:expr),+ $(,)?) => {{
                $(if let Break(atom) = $found {
                    return Ok(atom);
                })+
            }};
        }
        match self.format {
            Format::Textile => first!(
                self.entity(&at, look),
                self.textile_glyphs(&at, look),
                self.code_span(&at, '@', look),
                self.note_reference(&at, look),
                self.textile_link(&at, look)?,
                self.textile_image(&at, look),
                self.textile_tt(&at, look),
                self.angle(&at, look)?,
            ),
            Format::Muse => first!(
                self.muse_anchor(&at),
                self.muse_breaks(&at),
                self.entity(&at, look),
                self.code_span(&at, '=', look),
                self.note_reference(&at, look),
                self.muse_link(&at, look)?,
                self.muse_raw_tag(&at, look),
                self.muse_literal(&at, look),
            ),
            Format::T2t => first!(
                self.t2t_emphasis(&at),
                self.t2t_macro_value(&at)?,
                self.t2t_verbatim(&at, look),
                self.t2t_link(&at, look)?,
                self.t2t_bare_url(&at),
            ),
            Format::Haddock => first!(
                self.haddock_escape(&at, look),
                self.entity(&at, look),
                self.haddock_markup(&at, look),
                self.angle(&at, look)?,
            ),
            Format::Opml => first!(self.opml_quotes(&at), self.entity(&at, look)),
            Format::Vimdoc => {}
        }
        Ok(None)
    }

    fn opml_quotes(&self, at: &Cursor<'_>) -> ControlFlow<Atom> {
        let Cursor {
            pos,
            rest,
            ch,
            after_char,
            prev,
            ..
        } = *at;
        if self.smart() && rest.starts_with("\"\"") {
            return Break(Some((
                pos + 2,
                Inline::Quoted(QuoteType::DoubleQuote, Vec::new()),
            )));
        }
        if self.smart()
            && ch == '\''
            && prev.is_some_and(is_haskell_alphanum)
            && after_char.starts_with(is_haskell_alphanum)
        {
            return Break(Some((
                pos + 1,
                Inline::Str(weavon_core::shared::text_from("’")),
            )));
        }
        Continue(())
    }

    fn entity(&self, at: &Cursor<'_>, look: &mut Matches<'_>) -> ControlFlow<Atom> {
        let Cursor { text, pos, ch, .. } = *at;
        if self.decode_entities
            && ch == '&'
            && let Some(end) = look.next(';', pos + 1)
            && end - pos <= 40
        {
            let name = weavon_core::shared::str_range(text, pos + 1, end);
            let entity = if let Some(number) = name.strip_prefix('#') {
                number
                    .strip_prefix(['x', 'X'])
                    .map_or_else(
                        || shared::numeric_entity(number, false),
                        |hex| shared::numeric_entity(hex, true),
                    )
                    .map(|c| {
                        let mut buf = [0u8; 4];
                        weavon_core::shared::text_from(c.encode_utf8(&mut buf))
                    })
            } else if self.format == Format::Haddock {
                None
            } else {
                shared::named_entity(name).map(weavon_ast::Text::new)
            };
            if let Some(entity) = entity {
                return Break(Some((end + 1, Inline::Str(entity))));
            }
        }
        Continue(())
    }

    fn code_span(&self, at: &Cursor<'_>, mark: char, look: &mut Matches<'_>) -> ControlFlow<Atom> {
        let Cursor { text, pos, ch, .. } = *at;
        if ch == mark
            && let Some(end) = look.next(ch, pos + 1)
            && end > pos + 1
            && look.next('\n', pos + 1).is_none_or(|line| line > end)
        {
            return Break(Some((
                end + 1,
                Inline::code(
                    Attr::default(),
                    weavon_core::shared::text_from(weavon_core::shared::str_range(
                        text,
                        pos + 1,
                        end,
                    )),
                ),
            )));
        }
        Continue(())
    }

    fn note_reference(&self, at: &Cursor<'_>, look: &mut Matches<'_>) -> ControlFlow<Atom> {
        let Cursor { text, pos, ch, .. } = *at;
        let muse = self.format == Format::Muse;
        if (ch == '[' || ch == '{' && muse)
            && let Some(end) = look.next(if ch == '[' { ']' } else { '}' }, pos + 1)
        {
            let name = weavon_core::shared::str_range(text, pos + 1, end);
            let key = if muse { text.at(pos..=end) } else { name };
            if !name.is_empty()
                && name.bytes().all(|c| c.is_ascii_digit())
                && self.notes.contains_key(key)
            {
                return Break(Some((
                    end + 1,
                    Inline::Note(vec![Block::raw_block(
                        RawFormat::new(""),
                        weavon_core::shared::text_from(key),
                    )]),
                )));
            }
        }
        Continue(())
    }

    fn angle(&mut self, at: &Cursor<'_>, look: &mut Matches<'_>) -> Result<ControlFlow<Atom>> {
        let Cursor {
            text,
            pos,
            ch,
            depth,
            ..
        } = *at;
        if ch == '<'
            && let Some(end) = look.next('>', pos + 1)
        {
            let body = weavon_core::shared::str_range(text, pos + 1, end);
            if self.format == Format::Haddock
                && !body.is_empty()
                && !body.starts_with("<<<")
                && look.next('\n', pos + 1).is_none_or(|line| line > end)
            {
                let image = body.starts_with('<')
                    && weavon_core::shared::str_from(text, end + 1).starts_with('>');
                let body = if image {
                    body.get(1..).unwrap_or_default()
                } else {
                    body
                };
                if look
                    .next('<', pos + 1 + usize::from(image))
                    .is_some_and(|next| next < end)
                {
                    return Ok(Break(None));
                }
                let (url, label) = body.split_once(char::is_whitespace).unwrap_or((body, body));
                if !url.is_empty() && !url.contains('<') {
                    let label = if image && label == url {
                        ""
                    } else {
                        label.trim()
                    };
                    let xs = if !image && label == url {
                        vec![Inline::Str(weavon_core::shared::text_from(url))]
                    } else {
                        self.parse_unresolved(label, depth + 1, true)?
                    };
                    let node = if image {
                        Inline::image(
                            Attr::default(),
                            xs,
                            Target::new(url, if label.is_empty() { url } else { label }),
                        )
                    } else {
                        Inline::link(Attr::default(), xs, Target::new(url, url))
                    };
                    return Ok(Break(Some((end + 1 + usize::from(image), node))));
                }
            }
            if self.format == Format::Textile
                && body
                    .trim_start_matches('/')
                    .starts_with(|c: char| c.is_ascii_alphabetic() || c == '!')
                && look.next('<', pos + 1).is_none_or(|next| next > end)
            {
                return Ok(Break(Some((
                    end + 1,
                    Inline::raw_inline(
                        RawFormat::new("html"),
                        weavon_core::shared::text_from(text.at(pos..=end)),
                    ),
                ))));
            }
        }
        Ok(Continue(()))
    }
}
