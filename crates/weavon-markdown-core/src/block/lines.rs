use super::*;
use weavon_ast::slicing::CellExt as _;
use weavon_core::shared::PushCold as _;

/// Line byte-presence flags computed once in a single SWAR pass.
/// Each bit is a conservative superset: if cleared, the corresponding byte(s)
/// are guaranteed absent from the line (and any suffix produced by `dedent`/`tail`).
pub const LN_HAS_TOKEN_SPECIAL: u16 = 1 << 0;
pub const LN_HAS_TOKEN_START: u16 = 1 << 1;
pub const LN_HAS_LT: u16 = 1 << 2;
pub const LN_HAS_BSLASH: u16 = 1 << 3;
pub const LN_HAS_LBRACKET: u16 = 1 << 4;
pub const LN_HAS_EAGER_BLOCKER: u16 = 1 << 5;
pub const LN_HAS_CR: u16 = 1 << 6;
pub const LN_HAS_TAB: u16 = 1 << 7;
/// Conservative bit for bytes that unconditionally cause `try_parse_plain_inlines`
/// to bail out (inline delimiters, control chars other than `\t`/`\n`, non-ASCII).
pub const LN_HAS_PLAIN_BAIL: u16 = 1 << 8;

const LINE_FLAGS: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut b = 0usize;
    while b < 256 {
        if (b < 0x20 && b != b'\t' as usize && b != b'\n' as usize) || b >= 0x7f {
            t[b] |= LN_HAS_PLAIN_BAIL;
        }
        b += 1;
    }
    let plain_bail = b"*_`\\[]!^~<$&@\"'={";
    let mut i = 0;
    while i < plain_bail.len() {
        t[plain_bail[i] as usize] |= LN_HAS_PLAIN_BAIL;
        i += 1;
    }
    let token_special = b"<>\"'}$\\()`]%";
    let mut i = 0;
    while i < token_special.len() {
        t[token_special[i] as usize] |= LN_HAS_TOKEN_SPECIAL;
        i += 1;
    }
    let token_start = b"`$\\<]{";
    let mut i = 0;
    while i < token_start.len() {
        t[token_start[i] as usize] |= LN_HAS_TOKEN_START;
        i += 1;
    }
    let eager_blocker = b"[@\\$<^{";
    let mut i = 0;
    while i < eager_blocker.len() {
        t[eager_blocker[i] as usize] |= LN_HAS_EAGER_BLOCKER;
        i += 1;
    }
    t[b'<' as usize] |= LN_HAS_LT;
    t[b'\\' as usize] |= LN_HAS_BSLASH;
    t[b'[' as usize] |= LN_HAS_LBRACKET;
    t[b'\r' as usize] |= LN_HAS_CR;
    t[b'\t' as usize] |= LN_HAS_TAB;
    t
};

/// Computes the conservative trigger-byte flags for a line slice.
#[inline]
pub fn scan_line_flags(bytes: &[u8]) -> u16 {
    let mut f0 = 0u16;
    let mut f1 = 0u16;
    let (chunks, rem) = bytes.as_chunks::<8>();
    for c in chunks {
        f0 |= LINE_FLAGS[usize::from(c[0])]
            | LINE_FLAGS[usize::from(c[1])]
            | LINE_FLAGS[usize::from(c[2])]
            | LINE_FLAGS[usize::from(c[3])];
        f1 |= LINE_FLAGS[usize::from(c[4])]
            | LINE_FLAGS[usize::from(c[5])]
            | LINE_FLAGS[usize::from(c[6])]
            | LINE_FLAGS[usize::from(c[7])];
    }
    let mut flags = f0 | f1;
    for &b in rem {
        flags |= LINE_FLAGS[usize::from(b)];
    }
    flags
}

/// Computes leading space count and blank-line status in one pass.
#[inline]
#[cfg_attr(weavon_dist, optimize(speed))]
fn indent_and_blank(bytes: &[u8], has_tab: bool) -> (usize, bool) {
    let mut spaces = 0usize;
    while spaces < bytes.len() && bytes[spaces] == b' ' {
        spaces += 1;
    }
    crate::step(spaces);
    let is_blank = if spaces == bytes.len() {
        true
    } else if has_tab && bytes[spaces] == b'\t' {
        let mut k = spaces + 1;
        while k < bytes.len() && matches!(bytes[k], b' ' | b'\t') {
            k += 1;
        }
        crate::step(k - spaces);
        k == bytes.len()
    } else {
        false
    };
    (spaces, is_blank)
}

/// SWAR test for any `b'\n'` byte in an 8-byte word.
#[inline(always)]
fn swar_has_newline(word: u64) -> u64 {
    const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    let x = word ^ NL;
    x.wrapping_sub(LO) & !x & HI
}

/// Splits `doc_src`, which starts on line `first` of the document, into lines
/// in a single SWAR pass, collecting line-start offsets and per-line trigger
/// flags without separate `\n` or `\t` scans.
#[cfg_attr(weavon_dist, optimize(speed))]
pub fn scan_document_lines(
    doc_src: &Arc<str>,
    tab_stop: usize,
    first: u32,
    lines: &mut Vec<Ln>,
    mut check_cancel: impl FnMut() -> bool,
) -> bool {
    let bytes = doc_src.as_bytes();
    let mut emit_line = |start: usize, end: usize, fl: u16| -> bool {
        if !check_cancel() {
            return false;
        }
        let n = u32::try_from(lines.len())
            .unwrap_or(u32::MAX)
            .saturating_add(first);
        if (fl & LN_HAS_TAB) == 0 {
            lines.push(Ln::from_shared_flagged(
                Arc::clone(doc_src),
                start,
                end,
                fl,
                n,
            ));
        } else {
            let line = doc_src.get(start..end).unwrap_or("");
            let mut ln = Ln::new(expand_tabs(line, tab_stop), n);
            ln.raw = Some(Arc::from(line));
            lines.push(ln);
        }
        true
    };

    let (chunks, rem) = bytes.as_chunks::<8>();
    let mut line_start = 0usize;
    let mut flags = 0u16;
    for (ci, c) in chunks.iter().enumerate() {
        let word = u64::from_ne_bytes(*c);
        if swar_has_newline(word) == 0 {
            flags |= LINE_FLAGS[usize::from(c[0])]
                | LINE_FLAGS[usize::from(c[1])]
                | LINE_FLAGS[usize::from(c[2])]
                | LINE_FLAGS[usize::from(c[3])]
                | LINE_FLAGS[usize::from(c[4])]
                | LINE_FLAGS[usize::from(c[5])]
                | LINE_FLAGS[usize::from(c[6])]
                | LINE_FLAGS[usize::from(c[7])];
        } else {
            let base = ci * 8;
            for (k, &b) in c.iter().enumerate() {
                if b == b'\n' {
                    if !emit_line(line_start, base + k, flags) {
                        return false;
                    }
                    line_start = base + k + 1;
                    flags = 0;
                } else {
                    flags |= LINE_FLAGS[usize::from(b)];
                }
            }
        }
    }
    let rem_base = chunks.len() * 8;
    for (k, &b) in rem.iter().enumerate() {
        if b == b'\n' {
            if !emit_line(line_start, rem_base + k, flags) {
                return false;
            }
            line_start = rem_base + k + 1;
            flags = 0;
        } else {
            flags |= LINE_FLAGS[usize::from(b)];
        }
    }
    emit_line(line_start, bytes.len(), flags)
}

/// One input line after tab expansion, with its 1-based line number.
///
/// A line of a nested container shares the text of the outer line, so that
/// removing a marker or an indentation does not copy the text.
#[derive(Debug, Clone)]
pub struct Ln {
    pub src: Arc<str>,
    /// The start of the line in `src`. `gobble` moves it in place, so that a
    /// block inside a raw HTML element starts with no copy of its lines.
    pub off: Cell<usize>,
    /// The exclusive end of the line in `src`.
    pub end: usize,
    /// The number of leading spaces. Each level of a nested container asks
    /// for it, so the line keeps it and does not count the spaces again.
    spaces: Cell<usize>,
    kind: LineKind,
    /// Conservative bitmask of trigger bytes present in the line.
    flags: u16,
    /// The input text of the line when it has a tab: code blocks keep the
    /// tabs (`--preserve-tabs`).
    pub raw: Option<Arc<str>>,
    pub n: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineKind {
    Text,
    /// Only spaces and tabs.
    Blank,
    /// See [`Ln::past`].
    Past,
}

impl LineKind {
    fn new(blank: bool) -> Self {
        if blank {
            LineKind::Blank
        } else {
            LineKind::Text
        }
    }
}

/// The start of a [`Ln::past`] line that the parser did not read.
const UNREAD: usize = usize::MAX - 1;

/// The table parser reads the lines of a container in place.
impl AsRef<str> for Ln {
    fn as_ref(&self) -> &str {
        self.t()
    }
}

impl Ln {
    pub fn new(t: impl AsRef<str>, n: u32) -> Self {
        let t = t.as_ref();
        let bytes = t.as_bytes();
        crate::step(bytes.len());
        let flags = scan_line_flags(bytes);
        let (spaces, blank) = indent_and_blank(bytes, (flags & LN_HAS_TAB) != 0);
        Ln {
            spaces: Cell::new(spaces),
            kind: LineKind::new(blank),
            flags,
            src: Arc::from(t),
            off: Cell::new(0),
            end: bytes.len(),
            raw: None,
            n,
        }
    }

    /// Makes a line that slices `start..end` of a shared buffer `src` with
    /// precomputed trigger flags (guaranteed tab-free).
    pub fn from_shared_flagged(
        src: Arc<str>,
        start: usize,
        end: usize,
        flags: u16,
        n: u32,
    ) -> Self {
        let bytes = src.as_bytes().get(start..end).unwrap_or(&[]);
        crate::step(bytes.len());
        let (spaces, blank) = indent_and_blank(bytes, false);
        Ln {
            spaces: Cell::new(spaces),
            kind: LineKind::new(blank),
            flags,
            src,
            off: Cell::new(start),
            end,
            raw: None,
            n,
        }
    }

    /// Makes an empty blank line sharing `src` at `self.end..self.end` (zero allocation,
    /// unique `(src_id, text_start)` per line).
    pub fn as_empty(&self) -> Self {
        self.as_empty_with_n(self.n)
    }

    /// Like [`Ln::as_empty`], with an explicit line number `n`.
    pub fn as_empty_with_n(&self, n: u32) -> Self {
        Ln {
            src: Arc::clone(&self.src),
            off: Cell::new(self.end),
            end: self.end,
            spaces: Cell::new(0),
            kind: LineKind::Blank,
            flags: 0,
            raw: None,
            n,
        }
    }

    /// Returns the precomputed conservative byte-presence flags of this line.
    #[inline(always)]
    pub fn flags(&self) -> u16 {
        self.flags
    }

    #[inline(always)]
    pub fn has_plain_bail(&self) -> bool {
        (self.flags & LN_HAS_PLAIN_BAIL) != 0
    }

    #[inline(always)]
    pub fn has_token_special(&self) -> bool {
        (self.flags & LN_HAS_TOKEN_SPECIAL) != 0
    }

    #[inline(always)]
    pub fn has_token_start(&self) -> bool {
        (self.flags & LN_HAS_TOKEN_START) != 0
    }

    #[inline(always)]
    pub fn has_lt(&self) -> bool {
        (self.flags & LN_HAS_LT) != 0
    }

    #[inline(always)]
    pub fn has_bslash(&self) -> bool {
        (self.flags & LN_HAS_BSLASH) != 0
    }

    #[inline(always)]
    pub fn has_lbracket(&self) -> bool {
        (self.flags & LN_HAS_LBRACKET) != 0
    }

    #[inline(always)]
    pub fn has_cr(&self) -> bool {
        (self.flags & LN_HAS_CR) != 0
    }

    /// Returns the text of the line without up to `cols` columns of
    /// indentation, with the tabs of the input. A tab that the indentation
    /// covers only in part becomes spaces. An indented code line (`indented`)
    /// loses a whole leading tab (oracle probes with `--preserve-tabs`).
    pub fn code_text(&self, cols: usize, tab_stop: usize, indented: bool) -> Cow<'_, str> {
        let t = self.t();
        let Some(raw) = self.raw.as_deref() else {
            return Cow::Borrowed(dedent(t, cols));
        };
        crate::step(raw.len());
        // Find the input position of the start of `t`. A start inside a
        // tab keeps the expanded text.
        let target = self.off.get();
        let (mut at, mut expanded, mut col) = (0, 0, 0);
        for c in raw.chars() {
            if expanded >= target {
                break;
            }
            // A tab becomes spaces: one byte for each column.
            let (width, bytes) = match c {
                '\t' => (tab_stop - col % tab_stop, tab_stop - col % tab_stop),
                _ => (1, c.len_utf8()),
            };
            expanded += bytes;
            col += width;
            at += c.len_utf8();
        }
        if expanded != target {
            return Cow::Borrowed(dedent(t, cols));
        }
        let rest = raw.get(at..).unwrap_or("");
        if indented && let Some(code) = rest.strip_prefix('\t') {
            return Cow::Borrowed(code);
        }
        let (mut left, mut i) = (cols, 0);
        while left > 0 {
            match rest.as_bytes().get(i) {
                Some(b' ') => {
                    left -= 1;
                    col += 1;
                    i += 1;
                }
                Some(b'\t') => {
                    let width = tab_stop - col % tab_stop;
                    if width > left {
                        let after = rest.get(i + 1..).unwrap_or("");
                        return Cow::Owned(format!("{}{after}", " ".repeat(width - left)));
                    }
                    left -= width;
                    col += width;
                    i += 1;
                }
                _ => break,
            }
        }
        Cow::Borrowed(rest.get(i..).unwrap_or(""))
    }

    /// Returns the number of leading spaces.
    #[inline(always)]
    pub fn indent(&self) -> usize {
        self.spaces.get()
    }

    /// Moves the start of this line `k` bytes forward, for each reader of it,
    /// and returns the old start for `restore`.
    pub fn skip_to(&self, k: usize) -> (usize, usize) {
        let saved = (self.off.get(), self.spaces.get());
        self.off.set(saved.0 + k);
        self.spaces.set(indent(self.t()));
        saved
    }

    /// Gives this line the start that `skip_to` returned.
    pub fn restore(&self, (off, spaces): (usize, usize)) {
        self.off.set(off);
        self.spaces.set(spaces);
    }

    /// Removes up to `n` leading spaces from this line, for each reader of it.
    pub fn gobble(&self, n: usize) {
        let k = self.spaces.get().min(n);
        self.off.set(self.off.get() + k);
        self.spaces.set(self.spaces.get() - k);
    }

    /// Returns the position of the first character after the leading spaces
    /// in the shared text. `gobble`, `dedent` and `tail` keep it, so it names
    /// the line in a cache.
    pub fn text_start(&self) -> usize {
        self.off.get() + self.spaces.get()
    }

    /// Names the shared text of the line. With `text_start` it names a
    /// position of the input, also for a line that a parse made from the
    /// rest of a line. A cache keeps the text alive, so no later text can
    /// reuse the name.
    pub fn src_id(&self) -> usize {
        Arc::as_ptr(&self.src).cast::<u8>() as usize
    }

    /// Returns the input offsets of the text after the leading spaces and
    /// of the end of the line, when the line shares the input text `src`.
    pub fn source_bounds(&self, src: &Arc<str>) -> Option<(usize, usize)> {
        Arc::ptr_eq(&self.src, src).then(|| (self.text_start(), self.end))
    }

    /// Returns true when the line has only spaces and tabs.
    #[inline(always)]
    pub fn is_blank(&self) -> bool {
        match self.kind {
            LineKind::Text => false,
            LineKind::Blank => true,
            LineKind::Past => !self.look_past().is_empty(),
        }
    }

    /// Makes a line without up to `n` leading spaces. It shares the text.
    pub fn dedent(&self, n: usize) -> Ln {
        let k = self.indent().min(n);
        crate::step(1);
        Ln {
            src: Arc::clone(&self.src),
            off: Cell::new(self.off.get() + k),
            end: self.end,
            spaces: Cell::new(self.indent() - k),
            kind: self.kind,
            flags: self.flags,
            raw: self.raw.clone(),
            n: self.n,
        }
    }

    /// Returns the text of the line.
    #[inline(always)]
    pub fn t(&self) -> &str {
        match self.src.get(self.off.get()..self.end) {
            Some(text) => text,
            None => self.look_past(),
        }
    }

    /// Returns the text, and leaves no record in a [`Ln::past`] line.
    pub fn peek(&self) -> &str {
        self.src.get(self.off.get()..self.end).unwrap_or("")
    }

    /// Makes the line after the last line that a thread can read. It is not
    /// blank and has no text. It records a call of `t` or `is_blank`.
    pub fn past() -> Self {
        Ln {
            src: Arc::from(""),
            off: Cell::new(UNREAD),
            end: 0,
            spaces: Cell::new(0),
            kind: LineKind::Past,
            flags: u16::MAX,
            raw: None,
            n: u32::MAX,
        }
    }

    #[cold]
    #[inline(never)]
    fn look_past(&self) -> &str {
        if self.off.get() == UNREAD {
            self.off.set(usize::MAX);
        }
        ""
    }

    /// Tells whether this is a [`Ln::past`] line, and leaves no record in it.
    pub fn is_past(&self) -> bool {
        self.kind == LineKind::Past
    }

    /// Tells whether this is a [`Ln::past`] line that the parser read.
    pub(super) fn was_read(&self) -> bool {
        self.kind == LineKind::Past && self.off.get() != UNREAD
    }

    /// Makes a line from `rest`, which shares the text when it is the end of this line.
    pub fn tail(&self, rest: &str, n: u32) -> Ln {
        let t = self.t();
        let base = t.as_ptr() as usize;
        let start = rest.as_ptr() as usize;
        if start >= base && start + rest.len() == base + t.len() {
            crate::step(1);
            let removed = start - base;
            // Only spaces went away: the counts of this line give the new ones.
            let (spaces, kind, flags) = if removed <= self.indent() {
                (self.indent() - removed, self.kind, self.flags)
            } else {
                let has_tab = (self.flags & LN_HAS_TAB) != 0;
                let (spaces, blank) = indent_and_blank(rest.as_bytes(), has_tab);
                let mut flags = self.flags;
                if matches!(t.as_bytes().get(self.indent()), Some(b'*' | b'~')) {
                    flags &= !LN_HAS_PLAIN_BAIL;
                }
                (spaces, LineKind::new(blank), flags)
            };
            Ln {
                src: Arc::clone(&self.src),
                off: Cell::new(self.off.get() + removed),
                end: self.end,
                spaces: Cell::new(spaces),
                kind,
                flags,
                raw: self.raw.clone(),
                n,
            }
        } else {
            Ln::new(rest, n)
        }
    }
}

/// Tells whether `s` ends with a backslash that is not escaped.
#[inline]
pub fn ends_with_escape(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = bytes.len();
    if i == 0 || bytes[i - 1] != b'\\' {
        return false;
    }
    while i > 0 && bytes[i - 1] == b'\\' {
        i -= 1;
    }
    ((bytes.len() - i) & 1) == 1
}

/// Removes trailing Markdown `SPACE` bytes, keeping the first removed byte if escaped.
#[inline]
pub fn trim_end_unescaped_space(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    while end > 0 && matches!(bytes[end - 1], b' ' | b'\t' | b'\n' | b'\r') {
        end -= 1;
    }
    if end < bytes.len() && ends_with_escape(s.get(..end).unwrap_or("")) {
        end += 1;
    }
    s.get(..end).unwrap_or("")
}

/// Removes trailing copies of ASCII `byte`, keeping the first removed byte if escaped.
#[inline]
pub fn trim_end_unescaped_byte(s: &str, byte: u8) -> &str {
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == byte {
        end -= 1;
    }
    if end < bytes.len() && ends_with_escape(s.get(..end).unwrap_or("")) {
        end += 1;
    }
    s.get(..end).unwrap_or("")
}

/// Removes the characters of `strip` at the end of `s`, but keeps the
/// first removed character when a backslash escapes it: an escaped space
/// is a nonbreaking space and an escaped `#` is text, not a closing hash.
#[inline]
pub fn trim_end_unescaped<'a>(s: &'a str, strip: &[char]) -> &'a str {
    if strip == SPACE {
        return trim_end_unescaped_space(s);
    }
    if let [c] = *strip
        && c.is_ascii()
    {
        return trim_end_unescaped_byte(s, c as u8);
    }
    let trimmed = s.trim_end_matches(strip);
    if trimmed.len() < s.len() && ends_with_escape(trimmed) {
        s.get(..trimmed.len() + 1).unwrap_or(trimmed)
    } else {
        trimmed
    }
}

#[inline]
pub fn blank(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    crate::step(i);
    i == bytes.len()
}

#[inline]
pub fn indent(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut spaces = 0;
    while spaces < bytes.len() && bytes[spaces] == b' ' {
        spaces += 1;
    }
    crate::step(spaces);
    spaces
}

/// Removes up to `n` leading spaces.
pub fn dedent(s: &str, n: usize) -> &str {
    let k = indent(s).min(n);
    s.get(k..).unwrap_or("")
}

pub fn expand_tabs(line: &str, tab_stop: usize) -> Text {
    if !line.contains('\t') {
        return weavon_core::shared::text_from(line);
    }
    let mut out = Text::default();
    let mut col = 0usize;
    for c in line.chars() {
        if c == '\t' {
            let n = tab_stop - col % tab_stop;
            out.extend(std::iter::repeat_n(' ', n));
            col += n;
        } else {
            out.push_cold(c);
            col += 1;
        }
    }
    out
}

/// The failed searches for a closing fence in one slice of lines. When a
/// search from line `at` for `n` or more fence characters finds no closer,
/// a later search for `n` or more of the same character finds none either.
#[derive(Default)]
pub struct FenceMemo {
    /// For a comment and a processing instruction: the line where the last
    /// search for the line of its end started, and the line that it found.
    pub raw_ends: [Option<(usize, Option<usize>)>; 2],
    pub tokens: Tokens,
    /// Local bracket-region fallback when an inner closed container cannot
    /// share the outer `Tokens` bracket cache because a `]` after the
    /// container matched a `[` inside it.
    pub local_brackets: Option<Box<dyn std::any::Any>>,
}

/// The token index of a slice of lines. The blocks of a container are a
/// part of the slice of the container, so they share its index: a token
/// with no end makes one search to the end of the lines, not one at each
/// level of nesting.
#[derive(Clone, Default)]
pub struct Tokens {
    pub index: Option<Rc<RefCell<Box<dyn std::any::Any>>>>,
    /// The line of the index that is the first line of the slice.
    pub offset: usize,
    /// The address of the slice, which names it while it is parsed.
    base: usize,
    pub len: usize,
    pub fences: Option<Rc<RefCell<FenceFailures>>>,
    pub brackets: Option<Rc<RefCell<Box<dyn std::any::Any>>>>,
}

/// Which closing line a fence search looks for: the closer of a fenced
/// code block, or the closer that an HTML closer scan skips to.
#[derive(Clone, Copy)]
pub enum FenceSearch {
    Block,
    Closer,
}

/// The last failed search for a closing fence of each search kind and
/// fence character, in lines of the token index: the opener line, the run
/// length and the end of the lines that the search read. The parts of a
/// slice share it, so that nested containers that each hold the same
/// unclosed fence make one search, not one at each level.
#[derive(Default)]
pub struct FenceFailures([Option<(usize, usize, usize)>; 4]);

impl FenceFailures {
    fn slot(search: FenceSearch, c: char) -> usize {
        2 * usize::from(matches!(search, FenceSearch::Closer)) + usize::from(c == '~')
    }

    /// Tells whether an earlier search proves that no line after `from`
    /// and before `end` closes a fence of `n` characters `c`.
    pub fn covers(&self, search: FenceSearch, c: char, from: usize, n: usize, end: usize) -> bool {
        self.0
            .get(Self::slot(search, c))
            .copied()
            .flatten()
            .is_some_and(|(line, len, read_to)| from >= line && n >= len && end <= read_to)
    }

    pub fn record(&mut self, search: FenceSearch, c: char, from: usize, n: usize, end: usize) {
        if let Some(slot) = self.0.get_mut(Self::slot(search, c))
            && slot.is_none_or(|(_, len, read_to)| n <= len && end >= read_to)
        {
            *slot = Some((from, n, end));
        }
    }
}

impl Tokens {
    pub fn ensure_index(
        &mut self,
        cold: &'static ColdHooks,
    ) -> &Rc<RefCell<Box<dyn std::any::Any>>> {
        self.index
            .get_or_insert_with(|| Rc::new(RefCell::new((cold.new_token_index)())))
    }

    pub fn ensure_fences(&mut self) -> &Rc<RefCell<FenceFailures>> {
        self.fences.get_or_insert_with(Rc::default)
    }

    pub fn ensure_brackets(
        &mut self,
        cold: &'static ColdHooks,
    ) -> &Rc<RefCell<Box<dyn std::any::Any>>> {
        self.brackets
            .get_or_insert_with(|| Rc::new(RefCell::new((cold.new_bracket_regions)())))
    }

    pub fn fences_cover(
        &self,
        search: FenceSearch,
        c: char,
        from: usize,
        n: usize,
        end: usize,
    ) -> bool {
        self.fences
            .as_ref()
            .is_some_and(|f| f.read_ref().covers(search, c, from, n, end))
    }

    /// Returns the last line of `all`, the slice of this index, that the
    /// complete tokens from line `j` on reach.
    #[cfg_attr(weavon_dist, optimize(speed))]
    pub fn reach(
        &mut self,
        all: &[Ln],
        j: usize,
        rules: TokenRules,
        cold: &'static ColdHooks,
    ) -> usize {
        if let Some(ln) = all.get(j) {
            if !ln.has_token_start() {
                return j;
            }
            let t = ln.t();
            if t.len() <= 2048 && crate::tokens::same_line_tokens_stay_on_line(t, rules) {
                crate::step(t.len());
                return j;
            }
        }
        let view = View {
            lines: all,
            at: self.offset,
        };
        let offset = self.offset;
        let idx = self.ensure_index(cold);
        let reached = (cold.token_reach)(idx.write_ref().as_mut(), view, offset + j, rules);
        reached - offset
    }

    /// Reads the lines of `all`, the slice of this index, up to line `j`, so
    /// that a part of the slice from line `j + 1` on can share the index.
    pub fn read_through(&self, all: &[Ln], j: usize, cold: &'static ColdHooks) {
        let Some(index) = &self.index else {
            return;
        };
        let view = View {
            lines: all,
            at: self.offset,
        };
        (cold.token_read_through)(index.write_ref().as_mut(), view, self.offset + j);
    }

    /// Advances the frontier to `j` without scanning lines `< j` that were
    /// already consumed by completed blocks.
    pub fn skip_to(&self, all: &[Ln], j: usize, cold: &'static ColdHooks) {
        let Some(index) = &self.index else {
            return;
        };
        let view = View {
            lines: all,
            at: self.offset,
        };
        (cold.token_skip_to)(index.write_ref().as_mut(), view, self.offset + j);
    }

    /// Returns the tokens of `lines` when they are a part of this slice and
    /// the index read the lines before them, so that it can go on with
    /// their lines.
    fn part(&self, lines: &[Ln], cold: &'static ColdHooks) -> Option<Tokens> {
        let index = self.index.as_ref()?;
        let size = std::mem::size_of::<Ln>();
        let distance = (lines.as_ptr() as usize).checked_sub(self.base)?;
        let k = distance / size;
        let inside = distance % size == 0 && k + lines.len() <= self.len;
        let offset = self.offset + k;
        (inside && (cold.token_frontier)(index.read_ref().as_ref()) >= offset).then(|| Tokens {
            index: Some(Rc::clone(index)),
            offset,
            base: lines.as_ptr() as usize,
            len: lines.len(),
            fences: self.fences.as_ref().map(Rc::clone),
            brackets: self.brackets.as_ref().map(Rc::clone),
        })
    }
}

impl Parser {
    /// Returns the token index for `lines`: a part of the index of the
    /// slice that `blocks` parses now when it can, or a new one. Short
    /// containers (`<= 8` lines, all `<= 256` bytes) stay lazy so they do
    /// not allocate a `TokenIndex` or `FenceFailures` unless actually queried.
    pub fn tokens_for(&self, lines: &[Ln]) -> Tokens {
        self.token_scopes
            .last()
            .and_then(|scope| scope.part(lines, self.cold))
            .unwrap_or_else(|| {
                let eager = lines.len() > 8 || lines.iter().any(|l| l.peek().len() > 256);
                let cold = self.cold;
                Tokens {
                    index: eager.then(|| Rc::new(RefCell::new((cold.new_token_index)()))),
                    offset: 0,
                    base: lines.as_ptr() as usize,
                    len: lines.len(),
                    fences: eager.then(Rc::default),
                    brackets: eager.then(|| Rc::new(RefCell::new((cold.new_bracket_regions)()))),
                }
            })
    }

    /// Reads the token index of the slice that `blocks` parses now up to
    /// line `j` of `lines`, a part of that slice.
    pub fn cover_tokens(&self, lines: &[Ln], j: usize) {
        if let Some(part) = self
            .token_scopes
            .last()
            .and_then(|scope| scope.part(lines, self.cold))
        {
            part.read_through(lines, j, self.cold);
        }
    }

    /// Makes the failed-search memory of `lines`.
    pub fn fence_memo(&self, lines: &[Ln]) -> FenceMemo {
        FenceMemo {
            raw_ends: Default::default(),
            tokens: self.tokens_for(lines),
            local_brackets: None,
        }
    }
}
