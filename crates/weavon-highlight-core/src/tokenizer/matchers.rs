use std::rc::Rc;

use crate::regex;
use crate::syntax::{CharSet, KeywordList, Matcher, Re, Rule, fold_case};

use super::frames::{CaptureSet, Captures, Dynamic};
use super::{Attempt, HighlightError, Span, Tokenizer};

/// On a line of this many bytes or less, the set search of a dynamic pattern is
/// faster than the ordered search.
const SHORT_LINE: usize = 64;

impl<'s, 'l> Tokenizer<'s, 'l> {
    #[inline(never)]
    pub(super) fn match_text(
        &mut self,
        rule: &'s Rule,
        matcher: &'s Matcher,
        precompiled: Option<&'s regex::Compiled>,
    ) -> Attempt<Span> {
        let delims = &rule.word_delimiters;
        Ok(match matcher {
            Matcher::DetectChar(c) if !rule.dynamic && c.is_ascii() => {
                let b = *c as u8;
                (self.rest().as_bytes().first() == Some(&b))
                    .then(|| self.take_ascii(1))
                    .flatten()
            }
            Matcher::Detect2Chars(c, d) if !rule.dynamic && c.is_ascii() && d.is_ascii() => {
                let bytes = self.rest().as_bytes();
                (bytes.len() >= 2 && bytes[0] == *c as u8 && bytes[1] == *d as u8)
                    .then(|| self.take_ascii(2))
                    .flatten()
            }
            Matcher::DetectChar(c) => self.detect_chars(rule.dynamic, &[*c]),
            Matcher::Detect2Chars(c, d) => self.detect_chars(rule.dynamic, &[*c, *d]),
            Matcher::AnyChar(set) => {
                let bytes = self.rest().as_bytes();
                match bytes.first() {
                    Some(&b) if b < 128 => set
                        .contains(char::from(b))
                        .then(|| self.take_ascii(1))
                        .flatten(),
                    Some(_) => self
                        .rest()
                        .chars()
                        .next()
                        .filter(|c| set.contains(*c))
                        .and_then(|_| self.take_chars(1)),
                    None => None,
                }
            }
            Matcher::RangeDetect(c, d) => self.range_detect(*c, *d),
            Matcher::RegExpr(re) => return self.reg_expr(rule.dynamic, re, precompiled),
            Matcher::Int => self.number(delims, scan_int),
            Matcher::HlCOct => self.number(delims, scan_oct),
            Matcher::HlCHex => self.number(delims, scan_hex),
            Matcher::Float => self.number(delims, scan_float),
            Matcher::HlCStringChar => {
                let n = scan_cstring_char(self.rest().as_bytes());
                n.and_then(|n| self.take_chars(n))
            }
            Matcher::HlCChar => {
                let n = scan_cchar(self.rest().as_bytes());
                n.and_then(|n| self.take_chars(n))
            }
            Matcher::Keyword(attr, list) => match list {
                KeywordList::Unresolved(name) => {
                    return Err(format!("Keyword with unresolved list {name:?}").into());
                }
                KeywordList::Resolved(words) => self.keyword(&attr.delims, |w| words.contains(w)),
            },
            Matcher::StringDetect(s) => self.string_detect(rule.dynamic, rule.case_sensitive, s),
            Matcher::WordDetect(s) => self.word_detect(rule.case_sensitive, delims, s),
            Matcher::LineContinue(c) => {
                let mut buf = [0u8; 4];
                if self.rest() == c.encode_utf8(&mut buf) {
                    self.line_continuation = true;
                    self.take_chars(1)
                } else {
                    None
                }
            }
            Matcher::DetectSpaces => {
                let bytes = self.rest().as_bytes();
                let mut n = 0;
                let mut all_ascii = true;
                while n < bytes.len() {
                    let b = bytes[n];
                    if b == b' ' || (9..=13).contains(&b) {
                        n += 1;
                    } else if b == 0xa0 {
                        all_ascii = false;
                        n += 1;
                    } else {
                        break;
                    }
                }
                self.charge(n);
                if all_ascii {
                    self.take_ascii(n)
                } else {
                    self.take_chars(n)
                }
            }
            Matcher::DetectIdentifier => {
                let bytes = self.rest().as_bytes();
                match bytes.first() {
                    Some(b) if b.is_ascii_alphabetic() || *b == b'_' => {
                        let mut n = 1;
                        while n < bytes.len()
                            && (bytes[n].is_ascii_alphanumeric() || bytes[n] == b'_')
                        {
                            n += 1;
                        }
                        self.take_ascii(n)
                    }
                    _ => None,
                }
            }
            Matcher::IncludeRules(_) => None,
        })
    }

    /// `detectChar` and `detect2Chars`. In a dynamic rule, a digit `N`
    /// stands for the first character of capture N.
    #[inline(never)]
    fn detect_chars(&mut self, dynamic: bool, chars: &[char]) -> Option<Span> {
        let mut rest = self.rest().chars();
        for &c in chars {
            let want = if dynamic && c.is_ascii_digit() {
                let n = c.to_digit(10)? as usize;
                self.get_capture(n)?.chars().next()?
            } else {
                c
            };
            if rest.next()? != want {
                return None;
            }
        }
        self.take_chars(chars.len())
    }

    #[inline(never)]
    fn range_detect(&mut self, c: char, d: char) -> Option<Span> {
        if self.rest().chars().next()? != c {
            return None;
        }
        let from = self.cursor.byte_pos + c.len_utf8();
        let end = self.find_from(d, from)?;
        let inner = self.line.get(from..end)?.chars().count();
        self.take_chars(inner + 2)
    }

    /// The first position of `d` at or after `from`. The memo makes the
    /// searches of one line linear in total.
    fn find_from(&mut self, d: char, from: usize) -> Option<usize> {
        if let Some(&(_, start, found)) = self.range_memo.iter().find(|&&(k, _, _)| k == d)
            && start <= from
            && found.is_none_or(|f| f >= from)
        {
            return found;
        }
        let tail = self.line.get(from..)?;
        let found = tail.find(d).map(|i| from + i);
        self.charge(found.map_or(tail.len(), |f| f - from));
        if let Some(entry) = self.range_memo.iter_mut().find(|(k, _, _)| *k == d) {
            entry.1 = from;
            entry.2 = found;
        } else {
            self.range_memo.push((d, from, found));
        }
        found
    }

    #[inline(never)]
    fn reg_expr(
        &mut self,
        dynamic: bool,
        re: &'s Re,
        precompiled: Option<&'s regex::Compiled>,
    ) -> Attempt<Span> {
        let rest = self.rest();
        if re.source.starts_with("\\b")
            && let Some(d) = rest.chars().next()
            && regex::is_word_char(self.cursor.prev_char) == regex::is_word_char(d)
        {
            return Ok(None);
        }
        let compiled = match precompiled {
            Some(c) => c,
            None => match re.compiled_with(self.hooks.compile) {
                Ok(x) => x,
                Err(e) => return Err(format!("Error compiling regex {}: {e}", re.source).into()),
            },
        };
        if self.regex_budget == 0 {
            return Ok(None);
        }
        let budget = self.regex_budget;
        let (found, steps) = if dynamic {
            let Some(sub) = self.dynamic_pattern(re, &compiled.expression)? else {
                return Ok(None);
            };
            let long = self.line.len() > SHORT_LINE;
            // The probe keys are addresses, and the frame can drop the pattern
            // before the end of the line.
            let probe = std::mem::take(&mut self.memory.probe);
            let search = regex::Search {
                max_steps: budget,
                // The flag of the pattern with `%1` also holds after the
                // substitution, because a capture gives only fixed characters.
                ordered: Some(long && compiled.ordered.unwrap_or(false)),
                probe: Some(false),
                program: long.then_some(&sub.program),
                memory: &mut self.memory,
                base: self.cursor.byte_pos,
            };
            let (m, steps) = (self.hooks.match_budgeted)(&sub.groups, &sub.re, rest, search);
            self.memory.probe = probe;
            (regex::FastMatch::from_option(m), steps)
        } else {
            let result = if precompiled.is_some() {
                compiled.search_after_prefix_fast(
                    rest,
                    budget,
                    &mut self.memory,
                    self.cursor.byte_pos,
                    self.hooks.match_budgeted,
                )
            } else {
                let Some(result) = compiled.search_fast(
                    rest,
                    budget,
                    &mut self.memory,
                    self.cursor.byte_pos,
                    self.hooks.match_budgeted,
                ) else {
                    return Ok(None);
                };
                result
            };
            #[cfg(any(test, feature = "test-hooks"))]
            if let Some(check) = &mut self.compare_engines {
                let set = (check.set_search)(&compiled.groups, &compiled.expression, rest, budget);
                check.calls += 1;
                // The set search can stop at the budget where the ordered
                // search ends below it.
                if set.0 != result.0.clone().into_option() && set.1 < budget {
                    check.diffs += 1;
                }
            }
            result
        };
        self.regex_budget = self.regex_budget.saturating_sub(steps);
        #[cfg(any(test, feature = "test-hooks"))]
        {
            self.regex_steps += steps;
            let e = self
                .regex_profile
                .entry(re.source.as_str())
                .or_insert((0, 0));
            e.0 += steps;
            e.1 += 1;
        }
        self.charge(steps);
        self.spend(steps)?;
        let match_len = match found {
            regex::FastMatch::None => return Ok(None),
            regex::FastMatch::NoCaptures(len) => len,
            regex::FastMatch::SingleCapture {
                len,
                group,
                off,
                cap_len,
            } => {
                let base = self.cursor.byte_pos;
                self.captures = Captures::Single {
                    line: self.line,
                    group,
                    start: base + off,
                    end: base + off + cap_len,
                };
                len
            }
            regex::FastMatch::Many(rm) => {
                let base = self.cursor.byte_pos;
                let groups = rm
                    .captures
                    .iter()
                    .map(|(k, (off, len))| (*k, base + off..base + off + len))
                    .collect();
                self.captures = Captures::Many(Rc::new(CaptureSet {
                    line: self.line,
                    groups,
                }));
                rm.len
            }
        };
        Ok(self.take_bytes(match_len))
    }

    /// `subDynamic` of `re` with the captures of the top frame. The frame
    /// keeps the result, so the work grows with the delimiter once per
    /// frame, not once per line.
    #[cold]
    #[inline(never)]
    fn dynamic_pattern(&mut self, re: &'s Re, compiled: &regex::Regex) -> Attempt<Rc<Dynamic>> {
        let Some(top) = self.stack.last_mut() else {
            return Ok(None);
        };
        let key = std::ptr::from_ref(re);
        if let Some((_, found)) = top.dynamic.iter().find(|(k, _)| *k == key) {
            return Ok(found.clone());
        }
        let captures = &top.captures;
        let work = std::cell::Cell::new(0);
        let sub = (self.hooks.substitute_dynamic)(compiled, &|n| {
            let text = captures.get(n)?;
            work.set(work.get() + text.len());
            Some(text)
        })
        .map_err(|err| {
            HighlightError::Failed(weavon_ast::join_text!(
                "Dynamic regular expression exceeds its budget: ",
                err
            ))
        })?
        .map(|re| {
            Rc::new(Dynamic {
                groups: (self.hooks.capturing_groups)(&re),
                re,
                program: regex::ProgramCell::default(),
            })
        });
        top.dynamic.push((key, sub.clone()));
        self.charge(work.get());
        Ok(sub)
    }

    /// `parseInt`, `parseOct`, `parseHex` and `parseFloat`: the previous
    /// character must be a word delimiter.
    #[inline(never)]
    fn number(&mut self, delims: &CharSet, scan: fn(&[u8]) -> Option<usize>) -> Option<Span> {
        if !delims.contains(self.cursor.prev_char) {
            return None;
        }
        let n = scan(self.rest().as_bytes())?;
        self.charge(n);
        self.take_chars(n)
    }

    fn keyword(&mut self, delims: &CharSet, contains: impl Fn(&str) -> bool) -> Option<Span> {
        if !delims.contains(self.cursor.prev_char) {
            return None;
        }
        let rest = self.rest();
        // The keyword rules of a context mostly share their delimiters, so
        // the end of the word at the cursor is found once.
        let pos = self.cursor.byte_pos;
        let end = match (self.word_end, delims.ascii_only()) {
            (Some((at, set, end)), Some(ascii)) if at == pos && set == ascii => end,
            (_, Some(ascii)) => {
                let bytes = rest.as_bytes();
                let mut i = 0;
                while i < bytes.len() {
                    let b = bytes[i];
                    if b < 128 && (ascii & (1u128 << b)) != 0 {
                        break;
                    }
                    i += 1;
                }
                self.word_end = Some((pos, ascii, i));
                i
            }
            (_, None) => rest.find(|c| delims.contains(c)).unwrap_or(rest.len()),
        };
        self.charge(end);
        let word = rest.get(..end)?;
        if word.is_empty() || !contains(word) {
            return None;
        }
        self.take_bytes(end)
    }

    /// Calls `f` with each piece of `s` after replacing `%N` with capture N.
    /// Returns `None` when a referenced capture is missing.
    #[cold]
    #[inline(never)]
    fn for_dynamic_pieces<'a>(&'a self, s: &'a str, f: &mut dyn FnMut(&'a str)) -> Option<()> {
        let mut parts = s.split('%');
        f(parts.next().unwrap_or(""));
        for part in parts {
            match part.chars().next() {
                Some(c) if c.is_ascii_digit() => {
                    f(self.get_capture(c.to_digit(10)? as usize)?);
                    f(part.get(1..).unwrap_or(""));
                }
                _ => {
                    f("%");
                    f(part);
                }
            }
        }
        Some(())
    }

    fn prefix_chars(&self, n: usize) -> &'l str {
        let rest = self.rest();
        let end = rest.char_indices().nth(n).map_or(rest.len(), |(i, _)| i);
        rest.get(..end).unwrap_or("")
    }

    #[inline(never)]
    fn string_detect(&mut self, dynamic: bool, case_sensitive: bool, s: &str) -> Option<Span> {
        if !dynamic && case_sensitive {
            return self
                .rest()
                .starts_with(s)
                .then(|| self.take_bytes(s.len()))
                .flatten();
        }
        self.string_detect_slow(dynamic, case_sensitive, s)
    }

    #[cold]
    #[inline(never)]
    fn string_detect_slow(&mut self, dynamic: bool, case_sensitive: bool, s: &str) -> Option<Span> {
        if case_sensitive {
            let sb = s.as_bytes();
            if sb.len() == 2 && sb[0] == b'%' && sb[1].is_ascii_digit() {
                let cap = self.get_capture(usize::from(sb[1] - b'0'))?;
                let matched = self.rest().starts_with(cap);
                let len = cap.len();
                return matched.then(|| self.take_bytes(len)).flatten();
            }
            // A failed comparison stops at the first different byte. A
            // missing capture gives no match, also after a difference.
            let rest = self.rest();
            let mut at = 0;
            let mut equal = true;
            self.for_dynamic_pieces(s, &mut |piece| {
                equal = equal && rest.get(at..).is_some_and(|tail| tail.starts_with(piece));
                at += piece.len();
            })?;
            return equal.then(|| self.take_bytes(at)).flatten();
        }
        let owned;
        let target = if dynamic {
            let mut buf = String::with_capacity(s.len());
            self.for_dynamic_pieces(s, &mut |piece| buf.push_str(piece))?;
            owned = buf;
            owned.as_str()
        } else {
            s
        };
        let n = target.chars().count();
        if fold_case(target) != fold_case(self.prefix_chars(n)) {
            return None;
        }
        self.take_chars(n)
    }

    #[inline(never)]
    fn word_detect(&mut self, case_sensitive: bool, delims: &CharSet, s: &str) -> Option<Span> {
        if !case_sensitive {
            return self.word_detect_ci(delims, s);
        }
        if !self.rest().starts_with(s) {
            return None;
        }
        let first = s.chars().next()?;
        let last = s.chars().next_back()?;
        if !(delims.contains(self.cursor.prev_char) || delims.contains(first)) {
            return None;
        }
        let after = self
            .rest()
            .get(s.len()..)
            .and_then(|t| t.chars().next())
            .unwrap_or('\n');
        if !(delims.contains(after) || delims.contains(last)) {
            return None;
        }
        self.take_bytes(s.len())
    }

    #[cold]
    #[inline(never)]
    fn word_detect_ci(&mut self, delims: &CharSet, s: &str) -> Option<Span> {
        let n = s.chars().count();
        let t = self.prefix_chars(n);
        if fold_case(s) != fold_case(t) {
            return None;
        }
        let first = t.chars().next()?;
        let last = t.chars().next_back()?;
        if !(delims.contains(self.cursor.prev_char) || delims.contains(first)) {
            return None;
        }
        let after = self
            .rest()
            .get(t.len()..)
            .and_then(|tail| tail.chars().next())
            .unwrap_or('\n');
        if !(delims.contains(after) || delims.contains(last)) {
            return None;
        }
        self.take_bytes(t.len())
    }

    /// The fallthrough of a context without a matching rule: a run of
    /// spaces, a word that starts with an ASCII letter or digit, or one
    /// character.
    #[inline(never)]
    pub(super) fn normal_chunk(&mut self) -> Option<Span> {
        let rest = self.rest();
        let bytes = rest.as_bytes();
        let &first = bytes.first()?;
        if first == b' ' {
            let mut n = 1;
            while n < bytes.len() && bytes[n] == b' ' {
                n += 1;
            }
            return self.take_ascii(n);
        }
        if first.is_ascii_alphanumeric() {
            let mut n = 1;
            while n < bytes.len() {
                let b = bytes[n];
                if b < 128 {
                    if !b.is_ascii_alphanumeric() {
                        return self.take_ascii(n);
                    }
                    n += 1;
                } else {
                    let tail = rest
                        .get(n..)?
                        .chars()
                        .take_while(|c| regex::is_alpha_num(*c))
                        .count();
                    return self.take_chars(n + tail);
                }
            }
            return self.take_ascii(n);
        }
        if first < 128 {
            self.take_ascii(1)
        } else {
            self.take_chars(1)
        }
    }
}

fn digits(bytes: &[u8], f: impl Fn(u8) -> bool) -> usize {
    bytes.iter().take_while(|b| f(**b)).count()
}

/// `Int`: one or more decimal digits.
fn scan_int(bytes: &[u8]) -> Option<usize> {
    let n = digits(bytes, |b| b.is_ascii_digit());
    (n > 0).then_some(n)
}

/// `HlCOct`: `0` and one or more octal digits.
fn scan_oct(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'0') {
        return None;
    }
    let n = digits(bytes.get(1..)?, |b| (b'0'..=b'7').contains(&b));
    (n > 0).then_some(1 + n)
}

/// `HlCHex`: `0x` or `0X` and one or more hexadecimal digits.
fn scan_hex(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'0') || !matches!(bytes.get(1), Some(b'x' | b'X')) {
        return None;
    }
    let n = digits(bytes.get(2..)?, |b| b.is_ascii_hexdigit());
    (n > 0).then_some(2 + n)
}

/// `Float`: digits, a dot and digits (one side not empty), and an
/// optional complete exponent.
#[inline(never)]
fn scan_float(bytes: &[u8]) -> Option<usize> {
    let before = digits(bytes, |b| b.is_ascii_digit());
    if bytes.get(before) != Some(&b'.') {
        return None;
    }
    let after = digits(bytes.get(before + 1..)?, |b| b.is_ascii_digit());
    if before == 0 && after == 0 {
        return None;
    }
    let mut n = before + 1 + after;
    if matches!(bytes.get(n), Some(b'e' | b'E')) {
        let mut m = n + 1;
        if matches!(bytes.get(m), Some(b'+' | b'-')) {
            m += 1;
        }
        let exp = digits(bytes.get(m..).unwrap_or(&[]), |b| b.is_ascii_digit());
        if exp > 0 {
            n = m + exp;
        }
    }
    Some(n)
}

/// `HlCStringChar`: a C escape sequence.
#[inline(never)]
fn scan_cstring_char(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'\\') {
        return None;
    }
    let next = *bytes.get(1)?;
    let tail = bytes.get(2..).unwrap_or(&[]);
    match next {
        b'x' | b'X' => {
            let n = digits(tail, |b| b.is_ascii_hexdigit());
            (n > 0).then_some(2 + n)
        }
        b'0' => Some(2 + digits(tail, |b| (b'0'..=b'7').contains(&b))),
        _ if b"abefnrtv\"'?\\".contains(&next) => Some(2),
        _ => None,
    }
}

/// `HlCChar`: a C character literal such as `'a'` or `'\n'`.
#[inline(never)]
fn scan_cchar(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&b'\'') {
        return None;
    }
    let body = bytes.get(1..)?;
    let n = match scan_cstring_char(body) {
        Some(n) => n,
        None => match body.first() {
            Some(b) if *b != b'\'' && *b != b'\\' => 1,
            _ => return None,
        },
    };
    (body.get(n) == Some(&b'\'')).then_some(n + 2)
}
