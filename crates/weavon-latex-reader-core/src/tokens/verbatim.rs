use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{IntoText, text_from};
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

const LOWERCASE_LANGUAGES: &[&str] = &[
    "ABAP",
    "ACSL",
    "Ada",
    "Algol",
    "Ant",
    "Awk",
    "C++",
    "Clean",
    "Cobol",
    "Delphi",
    "Eiffel",
    "Elan",
    "Euphoria",
    "Fortran",
    "GAP",
    "GCL",
    "Gnuplot",
    "Go",
    "HTML",
    "Haskell",
    "IDL",
    "JVMIS",
    "Java",
    "LLVM",
    "Lingo",
    "Logo",
    "Lua",
    "ML",
    "Mathematica",
    "Matlab",
    "Mercury",
    "MetaPost",
    "Miranda",
    "Mizar",
    "MuPAD",
    "NASTRAN",
    "OCL",
    "OORexx",
    "Octave",
    "Oz",
    "PHP",
    "POV",
    "PSTricks",
    "Pascal",
    "Perl",
    "Plasm",
    "PostScript",
    "Prolog",
    "Promela",
    "Python",
    "R",
    "RSL",
    "Reduce",
    "Rexx",
    "Ruby",
    "S",
    "SAS",
    "SHELXL",
    "SPARQL",
    "SQL",
    "Scala",
    "Scilab",
    "Simula",
    "Swift",
    "VBScript",
    "VHDL",
    "VRML",
    "Verilog",
    "XML",
    "XSLT",
];

#[inline(never)]
pub fn listings_language(value: &str) -> Text {
    let mapped = weavon_ast::match_name! { value,
        "Assembler" => "gnuassembler",
        "Basic" => "purebasic",
        "C" => "objectivec",
        "Caml" => "ocaml",
        "Lisp" => "commonlisp",
        "make" => "makefile",
        "Modula-2" => "modula2",
        "Oberon-2" => "oberon2",
        "PL/I" => "pli",
        "TeX" => "latex",
        _ => {
            if weavon_ast::is_name!(value, in LOWERCASE_LANGUAGES) {
                return weavon_core::shared::text_owned(value.to_ascii_lowercase());
            }
            value
        },
    };
    mapped.into_text()
}

impl<'a> Tokenizer<'a, '_> {
    /// `\verb` takes the text up to the next delimiter on the same line.
    #[cold]
    #[inline(never)]
    pub(super) fn verb(&mut self) {
        let bytes = self.bytes;
        let star = usize::from(bytes.get(self.pos) == Some(&b'*'));
        let delim_pos = self.pos + star;
        let Some(delimiter) = self.input.at(delim_pos..).chars().next() else {
            return;
        };
        if is_haskell_alpha(delimiter) || delimiter == ' ' || delimiter == '\n' {
            return;
        }
        let delim_len = delimiter.len_utf8();
        let body_start = delim_pos + delim_len;
        if body_start >= self.line_end {
            let line_end = self.run_end(body_start, |bytes, at| bytes[at] != b'\n');
            if self.error.is_some() {
                return;
            }
            self.line_end = line_end;
            self.line_last.clear();
            let chars = self.input.at(body_start..line_end).char_indices();
            for (read, (offset, ch)) in (1..).zip(chars) {
                if read % BYTES_PER_DEADLINE_CHECK == 0 && self.must_stop() {
                    return;
                }
                self.line_last.insert(ch as usize, body_start + offset);
            }
        }
        if !crate::parse::plain_scans()
            && self
                .line_last
                .get(&(delimiter as usize))
                .is_none_or(|&last| last < body_start)
        {
            return;
        }
        let mut close_pos = None;
        let chars = self.input.at(body_start..).char_indices();
        for (read, (offset, ch)) in (1..).zip(chars) {
            if ch == delimiter {
                close_pos = Some(body_start + offset);
                break;
            }
            if ch == '\n' || read % BYTES_PER_DEADLINE_CHECK == 0 && self.must_stop() {
                break;
            }
        }
        let Some(close_pos) = close_pos else {
            return;
        };
        let end = close_pos + delim_len;
        self.take_to(
            Kind::Verb {
                trim_start: (star + delim_len) as u8,
                trim_end: delim_len as u8,
            },
            end,
        );
    }

    #[cold]
    #[inline(never)]
    pub(super) fn inline_listing(&mut self, name: &str) {
        let bytes = self.bytes;
        let mut cur = self.pos + usize::from(bytes.get(self.pos) == Some(&b'*'));
        cur = self.skip_spaces_from(cur);
        let opt_cur = if name == "mintinline" {
            self.skip_spaces_and_single_newline_from(cur)
        } else {
            cur
        };
        let mut language = None;
        if bytes.get(opt_cur) == Some(&b'[') {
            let opt_start = opt_cur + 1;
            let mut opt_end = None;
            let mut brace_depth = 0usize;
            for (chars_seen, (offset, ch)) in self.input.at(opt_start..).char_indices().enumerate()
            {
                if ch == '{' {
                    brace_depth += 1;
                } else if ch == '}' {
                    brace_depth = brace_depth.saturating_sub(1);
                } else if ch == ']' && brace_depth == 0 {
                    opt_end = Some(opt_start + offset);
                    break;
                }
                if ch == '\n' || chars_seen >= MAX_URL_LENGTH {
                    break;
                }
            }
            let Some(opt_end) = opt_end else {
                return;
            };
            if name == "lstinline" {
                let text = self.input.at(opt_start..opt_end);
                language = text
                    .split(',')
                    .filter_map(|pair| pair.split_once('='))
                    .find(|(key, _)| key.trim() == "language")
                    .map(|(_, value)| {
                        let trimmed = value.trim();
                        let unbraced = trimmed
                            .strip_prefix('{')
                            .and_then(|rest| rest.strip_suffix('}'))
                            .unwrap_or(trimmed);
                        listings_language(unbraced)
                    });
            }
            cur = self.skip_spaces_and_single_newline_from(opt_end + 1);
        } else if name == "mintinline" && opt_cur != cur {
            // A newline before `{lang}` without `[...]` is a parse error in Pandoc.
            return;
        }
        if name == "mintinline" {
            let Some((body_start, body_end)) = self.group_bounds(cur) else {
                return;
            };
            language = Some(text_from(self.input.at(body_start..body_end)));
            cur = body_end + 1;
        }
        let Some(delimiter) = self.input.at(cur..).chars().next() else {
            return;
        };
        let (body_start, body_end, total_end) = if delimiter == '{' {
            let Some((bs, be)) = self.group_bounds(cur) else {
                return;
            };
            (bs, be, be + 1)
        } else {
            if is_haskell_alphanum(delimiter) || delimiter.is_whitespace() {
                return;
            }
            let delim_len = delimiter.len_utf8();
            let bs = cur + delim_len;
            let mut be = None;
            for (chars_seen, (offset, ch)) in self.input.at(bs..).char_indices().enumerate() {
                if ch == delimiter {
                    be = Some(bs + offset);
                    break;
                }
                if ch == '\n' || chars_seen >= MAX_URL_LENGTH {
                    break;
                }
            }
            let Some(be) = be else {
                return;
            };
            (bs, be, be + delim_len)
        };
        let body_span = self.make_span(body_start, body_end);
        let Ok(idx) = self.pool.push_inline_code(language, body_span) else {
            self.error = Some(SpanLimit.into());
            self.pos = self.bytes.len();
            return;
        };
        self.take_to(Kind::InlineCode(idx), total_end);
    }

    #[inline(never)]
    fn group_bounds(&self, open_pos: usize) -> Option<(usize, usize)> {
        let bytes = self.bytes;
        if bytes.get(open_pos) != Some(&b'{') {
            return None;
        }
        let start = open_pos + 1;
        let mut depth = 0usize;
        let mut i = start;
        let max_end = (start + MAX_URL_LENGTH).min(bytes.len());
        while i < max_end {
            let b = bytes[i];
            if b < 0x80 {
                match b {
                    b'{' => depth += 1,
                    b'}' if depth > 0 => depth -= 1,
                    b'}' => return Some((start, i)),
                    b'\n' => return None,
                    _ => {}
                }
                i += 1;
            } else {
                for (chars_seen, (offset, ch)) in
                    (i - start..).zip(self.input.at(i..).char_indices())
                {
                    match ch {
                        '{' => depth += 1,
                        '}' if depth > 0 => depth -= 1,
                        '}' => return Some((start, i + offset)),
                        '\n' => return None,
                        _ => {}
                    }
                    if chars_seen >= MAX_URL_LENGTH {
                        return None;
                    }
                }
                return None;
            }
        }
        if i < bytes.len() && bytes[i] == b'}' && depth == 0 {
            return Some((start, i));
        }
        None
    }

    /// The argument of `\url` and the first argument of `\href` are
    /// verbatim: `%` and `#` are characters there.
    #[inline(never)]
    pub(super) fn verbatim_argument(&mut self) {
        let bytes = self.bytes;
        let star = usize::from(bytes.get(self.pos) == Some(&b'*'));
        let space1_start = self.pos + star;
        let space1_end = self.skip_spaces_from(space1_start);
        let mut cur = space1_end;
        let mut comment_span: Option<(usize, usize)> = None;
        let mut nl_pos: Option<usize> = None;
        let mut space2_span: Option<(usize, usize)> = None;
        if bytes.get(cur) == Some(&b'%') {
            let c_end = self.run_end(cur + 1, |bytes, at| bytes[at] != b'\n');
            if bytes.get(c_end) == Some(&b'\n') {
                let after_nl = self.skip_spaces_from(c_end + 1);
                if bytes.get(after_nl) != Some(&b'\n') {
                    comment_span = Some((cur, c_end));
                    nl_pos = Some(c_end);
                    if after_nl > c_end + 1 {
                        space2_span = Some((c_end + 1, after_nl));
                    }
                    cur = after_nl;
                }
            }
        } else if bytes.get(cur) == Some(&b'\n') {
            let after_nl = self.skip_spaces_from(cur + 1);
            if bytes.get(after_nl) != Some(&b'\n') {
                nl_pos = Some(cur);
                if after_nl > cur + 1 {
                    space2_span = Some((cur + 1, after_nl));
                }
                cur = after_nl;
            }
        }
        let Some((body_start, body_end)) = self.group_bounds(cur) else {
            return;
        };
        if star != 0 {
            self.push_ascii(Kind::Other('*'), star);
        }
        if space1_end > space1_start {
            self.push_ascii(Kind::Space, space1_end - space1_start);
        }
        if let Some((c_start, c_end)) = comment_span {
            debug_assert_eq!(self.pos, c_start);
            self.take_to(Kind::Comment, c_end);
        }
        if let Some(nl) = nl_pos {
            debug_assert_eq!(self.pos, nl);
            self.push_ascii(Kind::Newline, 1);
        }
        if let Some((s2_start, s2_end)) = space2_span {
            debug_assert_eq!(self.pos, s2_start);
            self.push_ascii(Kind::Space, s2_end - s2_start);
        }
        self.push_ascii(Kind::Open, 1);
        debug_assert_eq!(self.pos, body_start);
        self.take_to(
            Kind::Verb {
                trim_start: 0,
                trim_end: 0,
            },
            body_end,
        );
        self.push_ascii(Kind::Close, 1);
    }

    /// After `\begin{NAME}` of a verbatim environment, the text up to
    /// `\end{NAME}` is one token.
    #[inline(never)]
    pub(super) fn verbatim_environment(&mut self) {
        let bytes = self.bytes;
        let space_end = self.skip_spaces_from(self.pos);
        if bytes.get(space_end) != Some(&b'{') {
            return;
        }
        let name_start = space_end + 1;
        let Some(&first_b) = bytes.get(name_start) else {
            return;
        };
        if !matches!(first_b, b'V' | b'c' | b'l' | b'm' | b'v' | b'f') {
            return;
        }
        let max_end = (name_start + MAX_NAME_LENGTH).min(bytes.len());
        let mut name_end = None;
        for (i, &b) in bytes[name_start..max_end].iter().enumerate() {
            if b == b'}' {
                name_end = Some(name_start + i);
                break;
            }
            if b == b'\n' || b >= 0x80 {
                return;
            }
        }
        let Some(name_end) = name_end else {
            return;
        };
        let name = self.input.at(name_start..name_end);
        let is_verbatim_env = matches!(
            name,
            "Verbatim"
                | "comment"
                | "lstlisting"
                | "minted"
                | "verbatim"
                | "filecontents"
                | "filecontents*"
        ) || (self.literate_haskell && name == "code");
        if !is_verbatim_env {
            return;
        }
        if space_end > self.pos {
            self.push_ascii(Kind::Space, space_end - self.pos);
        }
        self.push_ascii(Kind::Open, 1);
        self.take_to(Kind::Letters, name_end);
        self.push_ascii(Kind::Close, 1);
        let end_marker = weavon_ast::join_text!("\\end{", name, "}");
        let mut body_end = self.pos;
        loop {
            // The marker can cross the end of a window.
            let next = self.ceil_char_boundary(body_end + BYTES_PER_DEADLINE_CHECK);
            let window = body_end..self.ceil_char_boundary(next + end_marker.len());
            if let Some(found) = self.input.at(window).find(&end_marker) {
                body_end += found;
                break;
            }
            body_end = next;
            if next == bytes.len() || self.must_stop() {
                break;
            }
        }
        self.take_to(Kind::Verbatim, body_end);
    }

    fn ceil_char_boundary(&self, pos: usize) -> usize {
        let mut end = pos.min(self.bytes.len());
        while !self.input.is_char_boundary(end) {
            end += 1;
        }
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listings_language_table_is_sorted_and_maps_known_names() {
        assert!(LOWERCASE_LANGUAGES.is_sorted());
        assert_eq!(listings_language("C"), "objectivec");
        assert_eq!(listings_language("C++"), "c++");
        assert_eq!(listings_language("TeX"), "latex");
        assert_eq!(listings_language("Python"), "python");
        assert_eq!(listings_language("HTML"), "html");
        assert_eq!(listings_language("Haskell"), "haskell");
        assert_eq!(listings_language("UnknownLang"), "UnknownLang");
    }
}
