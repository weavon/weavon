use super::*;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};

/// No word of a run of text starts after this number of bytes. The reader does
/// not check the deadline between the words of a run.
pub(crate) const MAX_TEXT_RUN: usize = 512;

const CLS_OTHER: u8 = 0;

const CLS_DOLLAR: u8 = 1;

const CLS_TAB: u8 = 2;

const CLS_SUP: u8 = 3;

const CLS_SUB: u8 = 4;

const CLS_TILDE: u8 = 5;

const CLS_ALNUM: u8 = 6;

const CLS_SPACE: u8 = 7;

const CLS_BACKSLASH: u8 = 8;

const CLS_NEWLINE: u8 = 9;

const CLS_OPEN: u8 = 10;

const CLS_CLOSE: u8 = 11;

const CLS_HASH: u8 = 12;

const CLS_PERCENT: u8 = 13;

const CLS_NON_ASCII: u8 = 14;

const ONE_BYTE_TAGS: [KindTag; 6] = [
    KindTag::Other,
    KindTag::Dollar,
    KindTag::Tab,
    KindTag::Sup,
    KindTag::Sub,
    KindTag::Tilde,
];

const BYTE_CLASS: [u8; 256] = {
    let mut t = [CLS_OTHER; 256];
    let mut b = b'a';
    while b <= b'z' {
        t[b as usize] = CLS_ALNUM;
        b += 1;
    }
    let mut b = b'A';
    while b <= b'Z' {
        t[b as usize] = CLS_ALNUM;
        b += 1;
    }
    let mut b = b'0';
    while b <= b'9' {
        t[b as usize] = CLS_ALNUM;
        b += 1;
    }
    t[b' ' as usize] = CLS_SPACE;
    t[b'\t' as usize] = CLS_SPACE;
    t[b'\\' as usize] = CLS_BACKSLASH;
    t[b'\n' as usize] = CLS_NEWLINE;
    t[b'{' as usize] = CLS_OPEN;
    t[b'}' as usize] = CLS_CLOSE;
    t[b'$' as usize] = CLS_DOLLAR;
    t[b'&' as usize] = CLS_TAB;
    t[b'^' as usize] = CLS_SUP;
    t[b'_' as usize] = CLS_SUB;
    t[b'~' as usize] = CLS_TILDE;
    t[b'#' as usize] = CLS_HASH;
    t[b'%' as usize] = CLS_PERCENT;
    let mut b = 0x80usize;
    while b < 256 {
        t[b] = CLS_NON_ASCII;
        b += 1;
    }
    t
};

const IS_ASCII_ALPHA: [bool; 256] = {
    let mut t = [false; 256];
    let mut b = b'a';
    while b <= b'z' {
        t[b as usize] = true;
        b += 1;
    }
    let mut b = b'A';
    while b <= b'Z' {
        t[b as usize] = true;
        b += 1;
    }
    t
};

/// Returns `true` if a control word beginning with `(b0, b1)` of length `word_len`
/// may require special tokenizer handling (`begingroup`, `begin`, `chapter`,
/// `endgroup`, `ExplSyntax*`, `href`, `lstinline`, `makeat*`, `mintinline`,
/// `nolinkurl`, `par`, `part`, `url`, `verb`).
#[inline(always)]
fn is_tokenizer_special_word(b0: u8, b1: u8, word_len: usize) -> bool {
    match (b0, b1) {
        (b'b', b'e') => matches!(word_len, 5 | 10),
        (b'c', b'h') => word_len == 7,
        (b'e', b'n') => word_len == 8,
        (b'E', b'x') => matches!(word_len, 12 | 13),
        (b'h', b'r') => word_len == 4,
        (b'l', b's') => word_len == 9,
        (b'm', b'a') => matches!(word_len, 11 | 12),
        (b'm', b'i') => word_len == 10,
        (b'n', b'o') => word_len == 9,
        (b'p', b'a') => matches!(word_len, 3 | 4),
        (b'u', b'r') => word_len == 3,
        (b'v', b'e') => word_len == 4,
        _ => false,
    }
}

pub(super) struct Tokenizer<'a, 'p> {
    pub(super) context: &'p Context,
    pub(super) input: &'a str,
    pub(super) bytes: &'a [u8],
    pub(super) pos: usize,
    pub(super) at_letter: bool,
    pub(super) expl_syntax: bool,
    pub(super) literate_haskell: bool,
    pub(super) coalesce_text_runs: bool,
    pub(super) extra_logical_tokens: usize,
    pub(super) has_text_runs: bool,
    pub(super) out: Vec<Tok>,
    /// The end byte offset of the line that `line_last` describes.
    pub(super) line_end: usize,
    /// For the rest of the line before `line_end`: the last byte offset of
    /// each character, so that a `\verb` without its end delimiter is
    /// found in constant time.
    pub(super) line_last: HashMap<char, usize>,
    pub(super) pool: &'p mut TextPool,
    /// `0` for source spans, or `base | ARENA_BIT` for arena spans (branchless).
    pub(super) base_start: u32,
    pub(super) has_part: bool,
    pub(super) has_chapter: bool,
    /// When true, stops tokenizing at the first top-level `\endinput`.
    pub(super) stop_at_endinput: bool,
    /// Tracks `{` / `\begingroup` nesting for `stop_at_endinput`.
    pub(super) open_groups: usize,
    pub(super) error: Option<Stop>,
}

impl<'a> Tokenizer<'a, '_> {
    #[inline]
    pub(super) fn make_span(&self, start: usize, end: usize) -> TextSpan {
        TextSpan {
            start: self.base_start + start as u32,
            len: (end - start) as u32,
        }
    }

    #[inline]
    pub(super) fn push_ascii(&mut self, kind: Kind, byte_len: usize) {
        let start = self.pos;
        let end = start + byte_len;
        self.pos = end;
        self.out.push(Tok::new(kind, self.make_span(start, end)));
    }

    /// Emits a token spanning `self.pos..end`.
    #[inline]
    pub(super) fn take_to(&mut self, kind: Kind, end: usize) {
        let start = self.pos;
        self.pos = end;
        self.out.push(Tok::new(kind, self.make_span(start, end)));
    }

    /// After a stop, the end can be too early, and `self.error` is set.
    #[inline(always)]
    pub(super) fn run_end(
        &mut self,
        mut pos: usize,
        in_run: impl Fn(&'a [u8], usize) -> bool,
    ) -> usize {
        let bytes = self.bytes;
        loop {
            let end = bytes.len().min(pos + BYTES_PER_DEADLINE_CHECK);
            while pos < end && in_run(bytes, pos) {
                pos += 1;
            }
            if pos < end || end == bytes.len() || self.must_stop() {
                return pos;
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn must_stop(&mut self) -> bool {
        let stops = self.context.check_deadline().is_err();
        if stops {
            self.error = Some(Stop::Late);
        }
        stops
    }

    #[inline(always)]
    pub(super) fn skip_spaces_from(&mut self, pos: usize) -> usize {
        if matches!(self.bytes.get(pos), Some(b' ' | b'\t')) {
            self.spaces_end(pos + 1)
        } else {
            pos
        }
    }

    fn spaces_end(&mut self, pos: usize) -> usize {
        self.run_end(pos, |bytes, at| matches!(bytes[at], b' ' | b'\t'))
    }

    pub(super) fn run(&mut self) -> R<()> {
        let bytes = self.bytes;
        let len = bytes.len();
        let track_groups = self.stop_at_endinput;
        let mut fast_bs = !self.at_letter && !self.expl_syntax && !track_groups;
        let mut out = std::mem::take(&mut self.out);
        let mut pos = self.pos;
        let mut prev_escaped_nl = false;
        let mut reserved_dense = false;
        'input: while pos < len {
            if self.must_stop() {
                break;
            }
            if !reserved_dense && pos >= BYTES_PER_DEADLINE_CHECK {
                if !track_groups
                    && out.len() > pos / 2
                    && len <= isize::MAX as usize / size_of::<Tok>()
                {
                    reserved_dense = true;
                    out.reserve_exact(len - pos);
                } else if !track_groups
                    && out.len() >= 65_536
                    && out.len() + BYTES_PER_DEADLINE_CHECK > out.capacity()
                {
                    reserved_dense = true;
                    let remaining = len - pos;
                    let est = ((remaining as u64).saturating_mul(out.len() as u64) / (pos as u64))
                        .saturating_add(BYTES_PER_DEADLINE_CHECK as u64)
                        as usize;
                    let want = est.min(remaining);
                    if out.len().saturating_add(want) <= isize::MAX as usize / size_of::<Tok>() {
                        out.reserve_exact(want);
                    }
                }
            } else if !track_groups
                && out.capacity() >= 65_536
                && out.len() + BYTES_PER_DEADLINE_CHECK > out.capacity()
            {
                let remaining = len - pos;
                let want = remaining
                    .min(out.capacity() / 2)
                    .max(BYTES_PER_DEADLINE_CHECK);
                if out.len().saturating_add(want) <= isize::MAX as usize / size_of::<Tok>() {
                    out.reserve_exact(want);
                }
            }
            let next_check = len.min(pos + BYTES_PER_DEADLINE_CHECK);
            let window = &bytes[..next_check];
            while pos < window.len() {
                let b = window[pos];
                let cls = BYTE_CLASS[usize::from(b)];
                if cls <= CLS_TILDE {
                    prev_escaped_nl = false;
                    let payload = if cls == CLS_OTHER { u32::from(b) } else { 0 };
                    pos = self.one_byte(&mut out, ONE_BYTE_TAGS[usize::from(cls)], payload, pos);
                    continue;
                }
                match cls {
                    CLS_ALNUM => {
                        prev_escaped_nl = false;
                        pos = self.alnum_run(&mut out, pos, window);
                    }
                    CLS_SPACE => pos = self.space_run(&mut out, pos, window),
                    CLS_BACKSLASH => {
                        pos = self.backslash(
                            &mut out,
                            pos,
                            window,
                            &mut fast_bs,
                            &mut prev_escaped_nl,
                        );
                        if self.error.is_some() {
                            break 'input;
                        }
                    }
                    CLS_NEWLINE => {
                        pos = self.newline(&mut out, pos, &mut prev_escaped_nl);
                        if self.error.is_some() {
                            break 'input;
                        }
                    }
                    CLS_OPEN => {
                        prev_escaped_nl = false;
                        if track_groups {
                            self.open_groups += 1;
                        }
                        pos = self.one_byte(&mut out, KindTag::Open, 0, pos);
                    }
                    CLS_CLOSE => {
                        prev_escaped_nl = false;
                        if track_groups {
                            self.open_groups = self.open_groups.saturating_sub(1);
                        }
                        pos = self.one_byte(&mut out, KindTag::Close, 0, pos);
                    }
                    CLS_HASH => {
                        prev_escaped_nl = false;
                        pos = self.hash(&mut out, pos);
                    }
                    CLS_PERCENT => {
                        prev_escaped_nl = false;
                        pos = self.percent_comment(&mut out, pos);
                    }
                    _ => {
                        prev_escaped_nl = false;
                        let Some(next) = self.non_ascii(&mut out, pos) else {
                            break 'input;
                        };
                        pos = next;
                    }
                }
            }
        }
        self.out = out;
        self.pos = pos;
        self.error.take().map_or(Ok(()), Err)
    }

    #[inline(always)]
    fn one_byte(&self, out: &mut Vec<Tok>, tag: KindTag, payload: u32, pos: usize) -> usize {
        out.push(Tok::from_raw(
            tag,
            payload,
            TextSpan {
                start: self.base_start + pos as u32,
                len: 1,
            },
        ));
        pos + 1
    }

    #[inline(always)]
    fn alnum_run(&mut self, out: &mut Vec<Tok>, mut pos: usize, window: &'a [u8]) -> usize {
        let bytes = self.bytes;
        let len = bytes.len();
        let base_start = self.base_start;
        let start = pos;
        pos += 1;
        while pos < window.len() && BYTE_CLASS[usize::from(window[pos])] == CLS_ALNUM {
            pos += 1;
        }
        if pos == window.len() && pos < len {
            pos = self.run_end(pos, |bytes, at| {
                BYTE_CLASS[usize::from(bytes[at])] == CLS_ALNUM
            });
        }
        if pos < len && bytes[pos] >= 0x80 {
            self.out = std::mem::take(out);
            self.pos = start;
            self.letters_unicode(pos);
            pos = self.pos;
            *out = std::mem::take(&mut self.out);
        } else if self.coalesce_text_runs
            && pos + 1 < len
            && bytes[pos] == b' '
            && BYTE_CLASS[usize::from(bytes[pos + 1])] == CLS_ALNUM
        {
            let mut run_end = pos;
            let mut words = 1u32;
            let mut scan = pos;
            let run_limit = len.min(start + MAX_TEXT_RUN);
            let run_window = &bytes[..run_limit];
            let fast_window = &bytes[..run_limit.min(window.len())];
            while scan + 1 < run_window.len()
                && run_window[scan] == b' '
                && BYTE_CLASS[usize::from(run_window[scan + 1])] == CLS_ALNUM
            {
                let mut w_end = scan + 2;
                while w_end < fast_window.len()
                    && BYTE_CLASS[usize::from(fast_window[w_end])] == CLS_ALNUM
                {
                    w_end += 1;
                }
                if w_end < fast_window.len() {
                    let b = fast_window[w_end];
                    if b >= 0x80 {
                        break;
                    }
                    run_end = w_end;
                    words += 1;
                    if b != b' ' {
                        break;
                    }
                    scan = w_end;
                    continue;
                }
                if w_end < len {
                    w_end = self.run_end(w_end, |bytes, at| {
                        BYTE_CLASS[usize::from(bytes[at])] == CLS_ALNUM
                    });
                }
                if w_end < len && bytes[w_end] >= 0x80 {
                    break;
                }
                run_end = w_end;
                words += 1;
                scan = w_end;
            }
            if words >= 2 {
                out.push(Tok::from_raw(
                    KindTag::TextRun,
                    words,
                    TextSpan {
                        start: base_start + start as u32,
                        len: (run_end - start) as u32,
                    },
                ));
                self.extra_logical_tokens += (words as usize) * 2 - 2;
                self.has_text_runs = true;
                pos = run_end;
            } else {
                out.push(Tok::from_raw(
                    KindTag::Letters,
                    0,
                    TextSpan {
                        start: base_start + start as u32,
                        len: (pos - start) as u32,
                    },
                ));
            }
        } else {
            out.push(Tok::from_raw(
                KindTag::Letters,
                0,
                TextSpan {
                    start: base_start + start as u32,
                    len: (pos - start) as u32,
                },
            ));
            if pos < len && bytes[pos] == b' ' {
                pos = self.space_run(out, pos, window);
            }
        }
        pos
    }

    #[inline(always)]
    fn space_run(&mut self, out: &mut Vec<Tok>, start: usize, window: &'a [u8]) -> usize {
        let mut pos = start + 1;
        while pos < window.len() && matches!(window[pos], b' ' | b'\t') {
            pos += 1;
        }
        if pos == window.len() && pos < self.bytes.len() {
            pos = self.spaces_end(pos);
        }
        out.push(Tok::from_raw(
            KindTag::Space,
            0,
            TextSpan {
                start: self.base_start + start as u32,
                len: (pos - start) as u32,
            },
        ));
        pos
    }

    #[inline(always)]
    pub(super) fn backslash(
        &mut self,
        out: &mut Vec<Tok>,
        pos: usize,
        window: &'a [u8],
        fast_bs: &mut bool,
        prev_escaped_nl: &mut bool,
    ) -> usize {
        let bytes = self.bytes;
        let len = bytes.len();
        let base_start = self.base_start;
        if *fast_bs {
            let start = pos;
            let mut end = start + 1;
            while end < window.len() && IS_ASCII_ALPHA[usize::from(window[end])] {
                end += 1;
            }
            if end == window.len() && end < len {
                end = self.run_end(end, |bytes, at| IS_ASCII_ALPHA[usize::from(bytes[at])]);
            }
            if end == len || bytes[end] < 0x80 {
                let word_len = end - (start + 1);
                if word_len == 0 {
                    if end < len {
                        let next_b = bytes[end];
                        if next_b != b'\n' {
                            *prev_escaped_nl = false;
                            out.push(Tok::from_raw(
                                KindTag::Symbol,
                                u32::from(next_b),
                                TextSpan {
                                    start: base_start + start as u32,
                                    len: 2,
                                },
                            ));
                            return start + 2;
                        }
                    }
                } else if word_len < 3
                    || !is_tokenizer_special_word(bytes[start + 1], bytes[start + 2], word_len)
                    || (word_len == 5
                        && &bytes[start + 1..end] == b"begin"
                        && bytes.get(end) == Some(&b'{')
                        && !matches!(
                            bytes.get(end + 1),
                            Some(b'V' | b'c' | b'l' | b'm' | b'v' | b'f')
                        ))
                {
                    *prev_escaped_nl = false;
                    out.push(Tok::from_raw(
                        KindTag::Word,
                        0,
                        TextSpan {
                            start: base_start + start as u32,
                            len: (end - start) as u32,
                        },
                    ));
                    return end;
                }
            }
        }
        self.out = std::mem::take(out);
        self.pos = pos;
        self.control_sequence();
        *out = std::mem::take(&mut self.out);
        *fast_bs = !self.at_letter && !self.expl_syntax && !self.stop_at_endinput;
        *prev_escaped_nl = out
            .last()
            .is_some_and(|t| t.tag == KindTag::Symbol && t.payload == u32::from(b'\n'));
        self.pos
    }

    #[inline(always)]
    pub(super) fn newline(
        &mut self,
        out: &mut Vec<Tok>,
        pos: usize,
        prev_escaped_nl: &mut bool,
    ) -> usize {
        let bytes = self.bytes;
        let len = bytes.len();
        let base_start = self.base_start;
        let start = pos;
        let mut end = start + 1;
        if !*prev_escaped_nl && end < len && !matches!(bytes[end], b' ' | b'\t' | b'\n') {
            out.push(Tok::from_raw(
                KindTag::Newline,
                0,
                TextSpan {
                    start: base_start + start as u32,
                    len: 1,
                },
            ));
            return end;
        }
        let mut after_spaces;
        loop {
            after_spaces = self.skip_spaces_from(end);
            if self.error.is_some() || after_spaces >= len || bytes[after_spaces] != b'\n' {
                break;
            }
            let last_end = std::mem::replace(&mut end, after_spaces + 1);
            let check = |at: usize| at / BYTES_PER_DEADLINE_CHECK;
            if check(end) != check(last_end) && self.must_stop() {
                break;
            }
        }
        let at_end = !self.stop_at_endinput && after_spaces >= len;
        let tag = if end == start + 1 && !at_end && !*prev_escaped_nl {
            KindTag::Newline
        } else {
            KindTag::Par
        };
        *prev_escaped_nl = false;
        out.push(Tok::from_raw(
            tag,
            0,
            TextSpan {
                start: base_start + start as u32,
                len: (end - start) as u32,
            },
        ));
        end
    }

    #[inline(always)]
    fn hash(&self, out: &mut Vec<Tok>, pos: usize) -> usize {
        let (param, n) = match self.bytes.get(pos + 1).copied() {
            Some(d @ b'0'..=b'9') => (u32::from(d - b'0'), 2u32),
            _ => (0u32, 1u32),
        };
        out.push(Tok::from_raw(
            KindTag::Param,
            param,
            TextSpan {
                start: self.base_start + pos as u32,
                len: n,
            },
        ));
        pos + n as usize
    }

    #[inline(never)]
    fn percent_comment(&mut self, out: &mut Vec<Tok>, start: usize) -> usize {
        let end = self.run_end(start + 1, |bytes, at| bytes[at] != b'\n');
        out.push(Tok::from_raw(
            KindTag::Comment,
            0,
            TextSpan {
                start: self.base_start + start as u32,
                len: (end - start) as u32,
            },
        ));
        end
    }

    #[cold]
    #[inline(never)]
    fn non_ascii(&mut self, out: &mut Vec<Tok>, pos: usize) -> Option<usize> {
        let ch = self.input.at(pos..).chars().next()?;
        if is_haskell_alphanum(ch) {
            self.out = std::mem::take(out);
            self.pos = pos;
            self.letters_unicode(pos + ch.len_utf8());
            *out = std::mem::take(&mut self.out);
            return Some(self.pos);
        }
        let start = pos;
        let n = ch.len_utf8();
        out.push(Tok::from_raw(
            KindTag::Other,
            ch as u32,
            TextSpan {
                start: self.base_start + start as u32,
                len: n as u32,
            },
        ));
        Some(pos + n)
    }

    /// Continues scanning a `Kind::Letters` run that contains non-ASCII chars.
    fn letters_unicode(&mut self, mut end: usize) {
        let input = self.input;
        for (read, ch) in (1..).zip(input.at(end..).chars()) {
            if !is_haskell_alphanum(ch) || read % BYTES_PER_DEADLINE_CHECK == 0 && self.must_stop()
            {
                break;
            }
            end += ch.len_utf8();
        }
        self.take_to(Kind::Letters, end);
    }

    fn control_sequence(&mut self) {
        let bytes = self.bytes;
        let len = bytes.len();
        let start = self.pos;
        let mut end = start + 1;
        for read in 1usize.. {
            if end >= len || read.is_multiple_of(BYTES_PER_DEADLINE_CHECK) && self.must_stop() {
                break;
            }
            let b = bytes[end];
            if b.is_ascii_alphabetic()
                || (self.at_letter && b == b'@')
                || (self.expl_syntax && matches!(b, b':' | b'_'))
            {
                end += 1;
            } else if b >= 0x80 {
                if let Some(ch) = self.input.at(end..).chars().next()
                    && is_haskell_alpha(ch)
                {
                    end += ch.len_utf8();
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        if end == start + 1 {
            if start + 1 >= len {
                self.push_ascii(Kind::Other('\\'), 1);
                return;
            }
            let next_b = bytes[start + 1];
            if next_b == b'\n' {
                self.push_ascii(Kind::Symbol('\n'), 2);
                return;
            }
            if next_b < 0x80 {
                self.push_ascii(Kind::Symbol(next_b as char), 2);
            } else if let Some(ch) = self.input.at(start + 1..).chars().next() {
                let tok_end = start + 1 + ch.len_utf8();
                self.pos = tok_end;
                self.out
                    .push(Tok::new(Kind::Symbol(ch), self.make_span(start, tok_end)));
            }
            return;
        }
        let name = self.input.at(start + 1..end);
        if matches!(name, "begingroup" | "endgroup") {
            let after_spaces = self.skip_spaces_from(end);
            let open = name == "begingroup";
            self.open_groups = if open {
                self.open_groups + 1
            } else {
                self.open_groups.saturating_sub(1)
            };
            self.push_ascii(Kind::Word, after_spaces - start);
            if let Some(tok) = self.out.last_mut() {
                tok.set_group_word(open);
            }
            return;
        }
        if name == "par" {
            self.push_ascii(Kind::Par, end - start);
            return;
        }
        if self.stop_at_endinput && self.open_groups == 0 && name == "endinput" {
            self.pos = len;
            return;
        }
        self.take_to(Kind::Word, end);
        weavon_ast::match_name! { name,
            "begin" => self.verbatim_environment(),
            "url" | "href" | "nolinkurl" | "path" => self.verbatim_argument(),
            "part" => self.has_part = true,
            "chapter" => self.has_chapter = true,
            "makeatletter" => self.at_letter = true,
            "makeatother" => self.at_letter = false,
            "ExplSyntaxOn" => self.expl_syntax = true,
            "ExplSyntaxOff" => self.expl_syntax = false,
            "verb" => self.verb(),
            "lstinline" | "mintinline" => self.inline_listing(name),
            _ => {}
        }
    }

    pub(super) fn skip_spaces_and_single_newline_from(&mut self, mut pos: usize) -> usize {
        pos = self.skip_spaces_from(pos);
        if self.bytes.get(pos) == Some(&b'\n') {
            let after_nl = self.skip_spaces_from(pos + 1);
            if self.bytes.get(after_nl) != Some(&b'\n') {
                return after_nl;
            }
        }
        pos
    }
}
