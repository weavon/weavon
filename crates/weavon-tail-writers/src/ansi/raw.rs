use super::RESET;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::terminal_text;
use weavon_layout::{Doc, literal};

#[derive(Default)]
pub(super) struct RawStyle {
    needs_reset: bool,
}

impl RawStyle {
    pub(super) fn render(&mut self, raw: &str) -> Doc {
        let mut pieces = raw.split('\x1b');
        let mut body = terminal_text(pieces.next().unwrap_or_default()).into_owned();
        for piece in pieces {
            let mut rest = piece;
            if let Some((params, after)) = sgr(piece) {
                self.needs_reset = !matches!(params, "0" | "");
                push_sgr(&mut body, params);
                rest = after;
            } else {
                body.push('␛');
            }
            body.push_str(&terminal_text(rest));
        }
        literal(body)
    }

    pub(super) fn finish(self, body: Doc) -> Doc {
        if self.needs_reset {
            let mut reset = String::new();
            push_sgr(&mut reset, "0");
            body + literal(reset)
        } else {
            body
        }
    }
}

fn sgr(piece: &str) -> Option<(&str, &str)> {
    let args = piece.strip_prefix('[')?;
    let tail = args.trim_start_matches(|c: char| matches!(c, '0'..='9' | ';' | ':'));
    Some((args.at(..args.len() - tail.len()), tail.strip_prefix('m')?))
}

// A narrow table cell can split a literal escape sequence across rows.
// Reserve zero-width C0 characters for the SGR alphabet during layout.
// These codes cannot occur in cleaned text. The encoding preserves byte
// limits and keeps heading capitalization from changing the final m.
const FIRST_PARAM: u8 = 0x0e;

fn push_sgr(body: &mut String, params: &str) {
    body.push_str("\x1b\x01");
    body.extend(params.bytes().map(|b| char::from(b - b'0' + FIRST_PARAM)));
    body.push('\x02');
}

pub(super) fn finish_document(out: &mut String) {
    if !out.contains("\x1b\x01") {
        return;
    }
    let mut text = String::with_capacity(out.len());
    for c in out.chars() {
        let c = match c {
            '\x01' => '[',
            '\x02' => 'm',
            '\x0e'..='\x19' => char::from(c as u8 - FIRST_PARAM + b'0'),
            c => c,
        };
        text.push(c);
        // The layout may also close a heading or the document at this point.
        if c == 'm' && text.ends_with("\x1b[0m\x1b[0m") {
            text.truncate(text.len() - RESET.len());
        }
    }
    *out = text;
}
