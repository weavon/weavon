use weavon_highlight_core::regex::characters::{
    CC, CategorySet, CharClass, LETTER, LL, LT, LU, NOT_PRINT, NUMBER, PUNCTUATION, WORD, bit,
};
use weavon_highlight_core::syntax::SecondFilter;

#[allow(dead_code, reason = "used by tokenizer/rule_index.rs, not build.rs")]
pub(crate) const ASCII_DIGITS_MASK: u128 = 0x03ffu128 << b'0';

#[allow(dead_code, reason = "used by tokenizer/rule_index.rs, not build.rs")]
pub(crate) const ASCII_OCT_DIGITS_MASK: u128 = 0x00ffu128 << b'0';

#[allow(dead_code, reason = "used by tokenizer/rule_index.rs, not build.rs")]
pub(crate) const ASCII_SPACES_MASK: u128 =
    (1u128 << 9) | (1u128 << 10) | (1u128 << 11) | (1u128 << 12) | (1u128 << 13) | (1u128 << 32);

const ASCII_HSPACE_MASK: u128 = (1u128 << 9) | (1u128 << 32);

#[allow(dead_code, reason = "used by tokenizer/rule_index.rs, not build.rs")]
pub(crate) const ASCII_IDENT_MASK: u128 =
    (0x03ff_ffffu128 << b'A') | (0x03ff_ffffu128 << b'a') | (1u128 << b'_');

const ASCII_WORD_MASK: u128 = ASCII_IDENT_MASK | ASCII_DIGITS_MASK;

/// ASCII letters whose Unicode case-folding includes non-ASCII code points
/// (`i`/`I` <-> U+0130 `İ` / U+0131 `ı`, `k`/`K` <-> U+212A Kelvin sign,
/// `s`/`S` <-> U+017F long s).
const ASCII_WIDE_FOLD_MASK: u128 = (1u128 << b'i')
    | (1u128 << b'I')
    | (1u128 << b'k')
    | (1u128 << b'K')
    | (1u128 << b's')
    | (1u128 << b'S');

#[allow(dead_code, reason = "used by tokenizer/rule_index.rs, not build.rs")]
pub(crate) const CSTRING_ESC_MASK: u128 = (1u128 << b'x')
    | (1u128 << b'X')
    | (1u128 << b'0')
    | (1u128 << b'a')
    | (1u128 << b'b')
    | (1u128 << b'e')
    | (1u128 << b'f')
    | (1u128 << b'n')
    | (1u128 << b'r')
    | (1u128 << b't')
    | (1u128 << b'v')
    | (1u128 << b'"')
    | (1u128 << b'\'')
    | (1u128 << b'?')
    | (1u128 << b'\\');

#[inline(always)]
fn fold_ascii_mask(m: u128) -> u128 {
    let upper = (m >> b'A') & 0x03ff_ffff;
    let lower = (m >> b'a') & 0x03ff_ffff;
    m | (upper << b'a') | (lower << b'A')
}

#[derive(Clone, Copy)]
pub(crate) struct Prefix2 {
    pub(crate) min_len: u8,
    pub(crate) nullable: bool,
    pub(crate) len1_possible: bool,
    pub(crate) b0_ascii: u128,
    pub(crate) b0_wide: bool,
    pub(crate) b1_ascii: u128,
    pub(crate) b1_wide: bool,
}

impl Prefix2 {
    pub(crate) const EPS: Self = Self {
        min_len: 0,
        nullable: true,
        len1_possible: false,
        b0_ascii: 0,
        b0_wide: false,
        b1_ascii: 0,
        b1_wide: false,
    };

    #[inline(always)]
    pub(crate) fn single(ascii: u128, wide: bool) -> Self {
        Self {
            min_len: 1,
            nullable: false,
            len1_possible: true,
            b0_ascii: ascii,
            b0_wide: wide,
            b1_ascii: 0,
            b1_wide: false,
        }
    }

    #[inline(always)]
    pub(crate) fn alt(self, other: Self) -> Self {
        Self {
            min_len: self.min_len.min(other.min_len),
            nullable: self.nullable || other.nullable,
            len1_possible: self.len1_possible || other.len1_possible,
            b0_ascii: self.b0_ascii | other.b0_ascii,
            b0_wide: self.b0_wide || other.b0_wide,
            b1_ascii: self.b1_ascii | other.b1_ascii,
            b1_wide: self.b1_wide || other.b1_wide,
        }
    }

    #[inline(always)]
    pub(crate) fn concat(self, other: Self) -> Self {
        let mut b0_ascii = self.b0_ascii;
        let mut b0_wide = self.b0_wide;
        let mut b1_ascii = self.b1_ascii;
        let mut b1_wide = self.b1_wide;
        if self.nullable {
            b0_ascii |= other.b0_ascii;
            b0_wide |= other.b0_wide;
            b1_ascii |= other.b1_ascii;
            b1_wide |= other.b1_wide;
        }
        if self.len1_possible {
            if self.b0_wide {
                b1_ascii = u128::MAX;
                b1_wide = true;
            } else {
                b1_ascii |= other.b0_ascii;
                b1_wide |= other.b0_wide;
            }
        }
        Self {
            min_len: self.min_len.saturating_add(other.min_len).min(2),
            nullable: self.nullable && other.nullable,
            len1_possible: (self.nullable && other.len1_possible)
                || (self.len1_possible && other.nullable),
            b0_ascii,
            b0_wide,
            b1_ascii,
            b1_wide,
        }
    }
}

struct StaticRegexParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    case_sensitive: bool,
    depth: usize,
}

impl<'a> StaticRegexParser<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn literal(&self, b: u8) -> Prefix2 {
        let mut m = 1u128 << b;
        let mut wide = false;
        if !self.case_sensitive {
            m = fold_ascii_mask(m);
            if (m & ASCII_WIDE_FOLD_MASK) != 0 {
                wide = true;
            }
        }
        Prefix2::single(m, wide)
    }

    fn parse_alts(&mut self) -> Option<Prefix2> {
        let mut acc = self.parse_seq()?;
        let mut branches = 1usize;
        while self.peek() == Some(b'|') {
            branches += 1;
            if branches >= 512 {
                return None;
            }
            self.pos += 1;
            acc = acc.alt(self.parse_seq()?);
        }
        Some(acc)
    }

    fn parse_seq(&mut self) -> Option<Prefix2> {
        let mut acc = Prefix2::EPS;
        while let Some(b) = self.peek() {
            if b == b'|' || b == b')' {
                break;
            }
            acc = acc.concat(self.parse_part()?);
        }
        Some(acc)
    }

    fn parse_part(&mut self) -> Option<Prefix2> {
        let (atom, is_anchor) = self.parse_atom()?;
        if is_anchor {
            if matches!(self.peek(), Some(b'*' | b'+' | b'?' | b'{')) {
                return None;
            }
            return Some(atom);
        }
        self.parse_quantifier(atom)
    }

    fn parse_quantifier(&mut self, atom: Prefix2) -> Option<Prefix2> {
        let Some(b) = self.peek() else {
            return Some(atom);
        };
        let out = match b {
            b'*' => {
                self.pos += 1;
                Prefix2::EPS.alt(atom).alt(atom.concat(atom))
            }
            b'+' => {
                self.pos += 1;
                atom.alt(atom.concat(atom))
            }
            b'?' => {
                self.pos += 1;
                Prefix2::EPS.alt(atom)
            }
            b'{' => {
                let save = self.pos;
                if let Some((min_opt, max_opt)) = self.parse_brace_shape() {
                    let min = min_opt.unwrap_or(0);
                    if max_opt.is_some_and(|m| min > m) {
                        return None;
                    }
                    let cap = if self.depth == 0 { 64 } else { 8 };
                    if min > cap || max_opt.is_some_and(|m| m > cap) {
                        return None;
                    }
                    match (min, max_opt) {
                        (0, Some(0)) => Prefix2::EPS,
                        (0, Some(1)) => Prefix2::EPS.alt(atom),
                        (0, _) => Prefix2::EPS.alt(atom).alt(atom.concat(atom)),
                        (1, Some(1)) => atom,
                        (1, _) => atom.alt(atom.concat(atom)),
                        (_, _) => atom.concat(atom),
                    }
                } else {
                    self.pos = save;
                    return Some(atom);
                }
            }
            _ => return Some(atom),
        };
        if matches!(self.peek(), Some(b'?' | b'+')) {
            self.pos += 1;
        }
        Some(out)
    }

    /// Parses a `{m}`, `{m,}`, `{m,n}`, or `{,n}` quantifier shape, matching
    /// `compile.rs::p_quantifier_shape` even when `min > max` or counts are huge,
    /// so invalid quantifiers like `a{3,2}` fall back to full compilation.
    fn parse_brace_shape(&mut self) -> Option<(Option<usize>, Option<usize>)> {
        if self.next() != Some(b'{') {
            return None;
        }
        let min = self.parse_digits();
        let has_comma = self.peek() == Some(b',');
        let max = if has_comma {
            self.pos += 1;
            self.parse_digits()
        } else {
            min
        };
        if self.next() != Some(b'}') {
            return None;
        }
        if min.is_none() && (!has_comma || max.is_none()) {
            return None;
        }
        Some((min, max))
    }

    fn parse_digits(&mut self) -> Option<usize> {
        let start = self.pos;
        let mut val = 0usize;
        while let Some(b) = self.peek() {
            if !b.is_ascii_digit() {
                break;
            }
            self.pos += 1;
            val = val.saturating_mul(10).saturating_add(usize::from(b - b'0'));
        }
        (self.pos > start).then_some(val)
    }

    fn parse_atom(&mut self) -> Option<(Prefix2, bool)> {
        let b = self.next()?;
        match b {
            b'(' => {
                if self.depth >= 24 {
                    return None;
                }
                self.depth += 1;
                let res = self.parse_group();
                self.depth -= 1;
                res.map(|p| (p, false))
            }
            b'[' => self.parse_char_class().map(|p| (p, false)),
            b'.' => Some((Prefix2::single(u128::MAX, true), false)),
            b'^' | b'$' => Some((Prefix2::EPS, true)),
            b'%' => {
                if self.peek().is_some_and(|d| d.is_ascii_digit()) {
                    None
                } else {
                    Some((self.literal(b'%'), false))
                }
            }
            b'\\' => self.parse_escape(),
            b'{' => {
                let save = self.pos;
                self.pos -= 1;
                if self.parse_brace_shape().is_some() {
                    return None;
                }
                self.pos = save;
                Some((self.literal(b'{'), false))
            }
            b'*' | b'+' | b'?' | b'|' | b')' => None,
            _ => Some((self.literal(b), false)),
        }
    }

    #[inline(never)]
    fn parse_group(&mut self) -> Option<Prefix2> {
        let old_cs = self.case_sensitive;
        let mut is_look = false;
        if self.peek() == Some(b'?') {
            self.pos += 1;
            match self.peek()? {
                b':' | b'>' | b'|' => {
                    self.pos += 1;
                }
                b'=' | b'!' => {
                    self.pos += 1;
                    is_look = true;
                }
                b'<' => {
                    self.pos += 1;
                    match self.next()? {
                        b'=' | b'!' => is_look = true,
                        _ => return None,
                    }
                }
                _ => {
                    let (mut on_i, mut off_i) = (false, false);
                    while let Some(b) = self.peek() {
                        if matches!(b, b'i' | b'm' | b's' | b'U') {
                            on_i |= b == b'i';
                            self.pos += 1;
                        } else {
                            break;
                        }
                    }
                    if self.peek() == Some(b'-') {
                        self.pos += 1;
                        while let Some(b) = self.peek() {
                            if matches!(b, b'i' | b'm' | b'n' | b's' | b'x' | b'U') {
                                off_i |= b == b'i';
                                self.pos += 1;
                            } else {
                                break;
                            }
                        }
                    }
                    let new_cs = if on_i && !off_i {
                        false
                    } else {
                        off_i || self.case_sensitive
                    };
                    match self.next()? {
                        b')' => {
                            self.case_sensitive = new_cs;
                            return Some(Prefix2::EPS);
                        }
                        b':' => {
                            self.case_sensitive = new_cs;
                        }
                        _ => return None,
                    }
                }
            }
        }
        let inner = self.parse_alts()?;
        self.case_sensitive = old_cs;
        if self.next() != Some(b')') {
            return None;
        }
        Some(if is_look { Prefix2::EPS } else { inner })
    }

    fn parse_hex_escape(&mut self, fixed_len: Option<usize>) -> Option<u32> {
        let mut val = 0u32;
        if let Some(n) = fixed_len {
            for _ in 0..n {
                let d = char::from(self.next()?).to_digit(16)?;
                val = val * 16 + d;
            }
            return (val <= 0x10_ffff).then_some(val);
        }
        if self.peek() == Some(b'{') {
            self.pos += 1;
            let start = self.pos;
            while let Some(b) = self.peek() {
                if b == b'}' {
                    self.pos += 1;
                    return (self.pos > start + 1 && val <= 0x10_ffff).then_some(val);
                }
                let d = char::from(b).to_digit(16)?;
                self.pos += 1;
                val = val.checked_mul(16)?.checked_add(d)?;
                if val > 0x10_ffff {
                    return None;
                }
            }
            return None;
        }
        self.parse_hex_escape(Some(2))
    }

    fn parse_octal(&mut self, init: u32) -> u32 {
        let mut val = init;
        for _ in 0..2 {
            match self.peek() {
                Some(b @ b'0'..=b'7') => {
                    self.pos += 1;
                    val = val * 8 + u32::from(b - b'0');
                }
                _ => break,
            }
        }
        val
    }

    fn code_point_prefix(&self, cp: u32) -> Prefix2 {
        if cp < 128 {
            self.literal(cp as u8)
        } else {
            Prefix2::single(0, true)
        }
    }

    #[inline(never)]
    fn parse_escape(&mut self) -> Option<(Prefix2, bool)> {
        let c = self.next()?;
        match c {
            b'b' | b'B' | b'A' | b'G' => Some((Prefix2::EPS, true)),
            b'd' => Some((Prefix2::single(ASCII_DIGITS_MASK, true), false)),
            b'D' => Some((Prefix2::single(!ASCII_DIGITS_MASK, true), false)),
            b'w' => Some((Prefix2::single(ASCII_WORD_MASK, true), false)),
            b'W' => Some((Prefix2::single(!ASCII_WORD_MASK, true), false)),
            b's' => Some((Prefix2::single(ASCII_SPACES_MASK, true), false)),
            b'S' => Some((Prefix2::single(!ASCII_SPACES_MASK, true), false)),
            b'h' => Some((Prefix2::single(ASCII_HSPACE_MASK, true), false)),
            b'H' => Some((Prefix2::single(!ASCII_HSPACE_MASK, true), false)),
            b'\\' => Some((self.literal(b'\\'), false)),
            b'a' => Some((self.literal(0x07), false)),
            b'f' => Some((self.literal(0x0c), false)),
            b'n' => Some((self.literal(0x0a), false)),
            b'r' => Some((self.literal(0x0d), false)),
            b't' => Some((self.literal(0x09), false)),
            b'v' => Some((self.literal(0x0b), false)),
            b'0' => {
                let cp = self.parse_octal(0);
                Some((self.code_point_prefix(cp), false))
            }
            b'x' => {
                let cp = self.parse_hex_escape(None)?;
                Some((self.code_point_prefix(cp), false))
            }
            b'z' => {
                let cp = self.parse_hex_escape(Some(4))?;
                Some((self.code_point_prefix(cp), false))
            }
            b'{' => {
                let save = self.pos;
                if self.parse_digits().is_some() && self.peek() == Some(b'}') {
                    return None;
                }
                self.pos = save;
                Some((self.literal(b'{'), false))
            }
            _ if (!c.is_ascii_alphanumeric() && (0x20..0x7f).contains(&c))
                || (9..=13).contains(&c) =>
            {
                Some((self.literal(c), false))
            }
            _ => None,
        }
    }

    fn parse_posix_class(&mut self) -> Option<(u128, bool)> {
        if self.bytes.get(self.pos..self.pos + 2) != Some(b"[:") {
            return None;
        }
        self.pos += 2;
        let negated = self.peek() == Some(b'^');
        if negated {
            self.pos += 1;
        }
        let cats = |mask| CharClass::Categories(CategorySet(mask));
        let table: &[(&[u8], CharClass, bool)] = &[
            (b"alnum", cats(LETTER | NUMBER), true),
            (b"alpha", cats(LETTER), true),
            (b"ascii", CharClass::Ascii, false),
            (b"blank", CharClass::Blank, true),
            (b"cntrl", cats(bit(CC)), true),
            (b"digit", CharClass::Digit, false),
            (b"graph", CharClass::Graph, true),
            (b"lower", cats(bit(LL)), true),
            (b"upper", cats(bit(LU) | bit(LT)), true),
            (b"print", cats(!NOT_PRINT & 0x3fff_ffff), true),
            (b"punct", cats(PUNCTUATION), true),
            (b"space", CharClass::Space, true),
            (b"word", cats(WORD), true),
            (b"xdigit", CharClass::HexDigit, false),
        ];
        let (cls, base_wide) = table.iter().find_map(|&(name, cls, w)| {
            let end = self.pos + name.len();
            if self.bytes.get(self.pos..end) == Some(name) {
                self.pos = end;
                Some((cls, w))
            } else {
                None
            }
        })?;
        if self.bytes.get(self.pos..self.pos + 2) != Some(b":]") {
            return None;
        }
        self.pos += 2;
        let bits = cls.ascii_bits();
        Some(if negated {
            (!bits, true)
        } else {
            (bits, base_wide)
        })
    }

    fn parse_class_char(&mut self) -> Option<u32> {
        let b = self.peek()?;
        if b == b']' {
            return None;
        }
        if b == b'\\' {
            self.pos += 1;
            let c = self.next()?;
            return match c {
                b'\\' => Some(u32::from(b'\\')),
                b'a' => Some(0x07),
                b'b' => Some(0x08),
                b'f' => Some(0x0c),
                b'n' => Some(0x0a),
                b'r' => Some(0x0d),
                b't' => Some(0x09),
                b'v' => Some(0x0b),
                b'0'..=b'7' => Some(self.parse_octal(u32::from(c - b'0'))),
                b'x' => self.parse_hex_escape(None),
                b'z' => self.parse_hex_escape(Some(4)),
                _ if (!c.is_ascii_alphanumeric() && (0x20..0x7f).contains(&c))
                    || (9..=13).contains(&c) =>
                {
                    Some(u32::from(c))
                }
                _ => None,
            };
        }
        self.pos += 1;
        Some(u32::from(b))
    }

    #[inline(never)]
    fn parse_char_class(&mut self) -> Option<Prefix2> {
        let negated = self.peek() == Some(b'^');
        if negated {
            self.pos += 1;
        }
        let mut ascii = 0u128;
        let mut wide = false;
        let mut first_item = true;
        loop {
            let b = self.peek()?;
            if b == b']' && !first_item {
                self.pos += 1;
                break;
            }
            first_item = false;
            if b == b'[' && self.bytes.get(self.pos + 1) == Some(&b':') {
                let save = self.pos;
                if let Some((cls_ascii, cls_wide)) = self.parse_posix_class() {
                    ascii |= cls_ascii;
                    wide |= cls_wide;
                    continue;
                }
                self.pos = save;
            }
            if b == b'\\'
                && let Some(&next) = self.bytes.get(self.pos + 1)
            {
                match next {
                    b'd' => {
                        self.pos += 2;
                        ascii |= ASCII_DIGITS_MASK;
                        wide = true;
                        continue;
                    }
                    b'D' => {
                        self.pos += 2;
                        ascii |= !ASCII_DIGITS_MASK;
                        wide = true;
                        continue;
                    }
                    b'w' => {
                        self.pos += 2;
                        ascii |= ASCII_WORD_MASK;
                        wide = true;
                        continue;
                    }
                    b'W' => {
                        self.pos += 2;
                        ascii |= !ASCII_WORD_MASK;
                        wide = true;
                        continue;
                    }
                    b's' => {
                        self.pos += 2;
                        ascii |= ASCII_SPACES_MASK;
                        wide = true;
                        continue;
                    }
                    b'S' => {
                        self.pos += 2;
                        ascii |= !ASCII_SPACES_MASK;
                        wide = true;
                        continue;
                    }
                    b'h' => {
                        self.pos += 2;
                        ascii |= ASCII_HSPACE_MASK;
                        wide = true;
                        continue;
                    }
                    b'H' => {
                        self.pos += 2;
                        ascii |= !ASCII_HSPACE_MASK;
                        wide = true;
                        continue;
                    }
                    b'Q' | b'p' | b'P' => return None,
                    _ => {}
                }
            }
            let c = if b == b']' {
                self.pos += 1;
                u32::from(b']')
            } else {
                self.parse_class_char()?
            };
            if self.peek() == Some(b'-') && self.bytes.get(self.pos + 1).is_some_and(|&x| x != b']')
            {
                self.pos += 1;
                let d = self.parse_class_char()?;
                if c > d {
                    return None;
                }
                if c < 128 {
                    let hi = d.min(127);
                    ascii |= (u128::MAX >> (127 - hi)) & (u128::MAX << c);
                }
                if d >= 128 {
                    wide = true;
                }
            } else if c < 128 {
                ascii |= 1u128 << c;
            } else {
                wide = true;
            }
        }
        if !self.case_sensitive {
            ascii = fold_ascii_mask(ascii);
            if !negated && (ascii & ASCII_WIDE_FOLD_MASK) != 0 {
                wide = true;
            }
        }
        if negated {
            ascii = !ascii;
            wide = true;
        }
        Some(Prefix2::single(ascii, wide))
    }
}

/// Conservative `(first_ascii, allow_non_ascii, second_filter)` masks computed
/// directly from `source` without compiling the regex AST. Returns `None` for
/// non-ASCII or complex syntax so the caller falls back to full compilation.
#[cold]
#[inline(never)]
pub(crate) fn static_regex_prefix_full(
    source: &str,
    case_sensitive: bool,
) -> Option<(u128, bool, SecondFilter)> {
    if !source.is_ascii() || source.len() > 8192 {
        return None;
    }
    let mut parser = StaticRegexParser {
        bytes: source.as_bytes(),
        pos: 0,
        case_sensitive,
        depth: 0,
    };
    let p = parser.parse_alts()?;
    if parser.pos != parser.bytes.len() {
        return None;
    }
    if p.nullable {
        return Some((u128::MAX, true, SecondFilter::ANY));
    }
    let second = if p.min_len >= 2 && !p.b0_wide {
        SecondFilter {
            ascii: p.b1_ascii,
            allow_other: p.b1_wide,
        }
    } else {
        SecondFilter::ANY
    };
    Some((p.b0_ascii, p.b0_wide, second))
}

/// Conservative first- and second-byte masks computed directly from `source`
/// without compiling the regex AST. Returns `None` for non-ASCII or complex
/// syntax so the caller falls back to full compilation.
#[allow(dead_code, reason = "build.rs only calls static_regex_prefix_full")]
pub(crate) fn static_regex_prefix(
    source: &str,
    case_sensitive: bool,
) -> Option<(u128, SecondFilter)> {
    static_regex_prefix_full(source, case_sensitive).map(|(ascii, _, second)| (ascii, second))
}
