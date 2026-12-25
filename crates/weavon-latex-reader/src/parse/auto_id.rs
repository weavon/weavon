use super::*;
use weavon_core::shared::auto_identifier;

struct AsciiIdState {
    out: Text,
    gfm: bool,
    in_word: bool,
    pending_dash: bool,
    seen_letter: bool,
}

impl AsciiIdState {
    fn new(gfm: bool) -> Self {
        Self {
            out: Text::new(""),
            gfm,
            in_word: false,
            pending_dash: false,
            seen_letter: false,
        }
    }

    fn push_space(&mut self) {
        if self.gfm {
            self.out.push('-');
        } else if self.in_word {
            self.in_word = false;
            self.pending_dash = true;
        }
    }

    fn push_byte(&mut self, b: u8) {
        if self.gfm {
            match b {
                b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' => self.out.push(char::from(b)),
                b'A'..=b'Z' => self.out.push(char::from(b | 0x20)),
                b' ' | b'\t'..=b'\r' => self.out.push('-'),
                _ => {}
            }
            return;
        }
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'-' | b'.' => {
                if !self.in_word {
                    if self.pending_dash && self.seen_letter {
                        self.out.push('-');
                    }
                    self.pending_dash = false;
                    self.in_word = true;
                }
                if b.is_ascii_alphabetic() {
                    self.seen_letter = true;
                    self.out.push(char::from(b | 0x20));
                } else if self.seen_letter {
                    self.out.push(char::from(b));
                }
            }
            b' ' | b'\t'..=b'\r' => self.push_space(),
            _ => {}
        }
    }

    fn finish(self) -> Text {
        if self.gfm || self.seen_letter {
            self.out
        } else {
            Text::default()
        }
    }
}

pub(super) fn auto_identifier_large(
    inlines: &[Inline],
    extensions: Extensions,
    context: &Context,
) -> R<Text> {
    let gfm = extensions.contains(Extension::GfmAutoIdentifiers);
    let use_emoji = gfm || extensions.contains(Extension::AsciiIdentifiers);
    let mut state = AsciiIdState::new(gfm);
    let mut stack: Vec<&Inline> = inlines.iter().rev().collect();
    let mut nodes = 0usize;
    let mut bytes_seen = 0usize;
    while let Some(inline) = stack.pop() {
        nodes += 1;
        if nodes & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
            return Err(Stop::Late);
        }
        let text: Option<&str> = match inline {
            Inline::Str(s) | Inline::Math(_, s) => Some(s.as_str()),
            Inline::Code(b) => Some(b.1.as_str()),
            Inline::Space | Inline::SoftBreak | Inline::LineBreak => {
                state.push_space();
                None
            }
            Inline::RawInline(b) => {
                let (fmt, raw) = &**b;
                let t = raw.trim();
                if fmt.as_str().as_bytes().eq_ignore_ascii_case(b"html")
                    && (t.eq_ignore_ascii_case("<br>")
                        || t.eq_ignore_ascii_case("<br/>")
                        || t.eq_ignore_ascii_case("<br />"))
                {
                    state.push_space();
                }
                None
            }
            Inline::Note(_) => None,
            Inline::Span(b) => {
                let attr = &b.0;
                if use_emoji
                    && attr.id.is_empty()
                    && let [class] = attr.classes.as_slice()
                    && class == "emoji"
                    && let [(key, alias)] = attr.attributes.as_slice()
                    && key == "data-emoji"
                {
                    Some(alias.as_str())
                } else {
                    stack.extend(b.1.iter().rev());
                    None
                }
            }
            Inline::Quoted(_, c)
            | Inline::Emph(c)
            | Inline::Underline(c)
            | Inline::Strong(c)
            | Inline::Strikeout(c)
            | Inline::Superscript(c)
            | Inline::Subscript(c)
            | Inline::SmallCaps(c) => {
                stack.extend(c.iter().rev());
                None
            }
            Inline::Cite(b) => {
                stack.extend(b.1.iter().rev());
                None
            }
            Inline::Link(b) | Inline::Image(b) => {
                stack.extend(b.1.iter().rev());
                None
            }
        };
        if let Some(s) = text {
            for chunk in s.as_bytes().chunks(BYTES_PER_DEADLINE_CHECK) {
                bytes_seen += chunk.len();
                if bytes_seen >= BYTES_PER_DEADLINE_CHECK {
                    bytes_seen = 0;
                    if context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                }
                if !chunk.is_ascii() {
                    if context.check_deadline().is_err() {
                        return Err(Stop::Late);
                    }
                    return Ok(auto_identifier(inlines, extensions));
                }
                for &b in chunk {
                    state.push_byte(b);
                }
            }
        }
    }
    Ok(state.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_auto_identifier_matches_core_on_ascii_and_gfm() {
        let ctx = Context::pure();
        let big = format!("3.14 Hello, World! {}", "a.b_c-1 ".repeat(3_000));
        let heading = vec![
            Inline::Str("  99. ".into()),
            Inline::Emph(vec![Inline::Str(big.into())]),
            Inline::Space,
            Inline::code(Attr::default(), "End_9".into()),
        ];
        for exts in [
            Extensions::default(),
            Extensions::from_list(&[Extension::GfmAutoIdentifiers]),
            Extensions::from_list(&[Extension::AsciiIdentifiers]),
            Extensions::from_list(&[Extension::GfmAutoIdentifiers, Extension::AsciiIdentifiers]),
        ] {
            let checked = auto_identifier_large(&heading, exts, &ctx).expect("auto id");
            let direct = auto_identifier(&heading, exts);
            assert_eq!(checked, direct, "{exts:?}");
        }
    }
}
