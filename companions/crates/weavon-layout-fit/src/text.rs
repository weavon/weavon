use super::*;
use core::ops::Range;

pub(crate) struct Chunk<'a> {
    pub span: Range<usize>,
    pub language: Language,
    pub ruby: Option<&'a str>,
}

#[derive(Default)]
pub(crate) struct Break {
    pub end: usize,
    pub next: usize,
    pub hyphen: bool,
    pub isolates: String,
}

pub(crate) struct Story<'a> {
    pub text: String,
    pub chunks: Vec<Chunk<'a>>,
    pub cuts: Vec<Break>,
    pub direction: TextDirection,
}

fn east_asian(c: char) -> bool {
    matches!(c,'\u{2e80}'..='\u{30ff}'|'\u{31f0}'..='\u{31ff}'|'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{ff61}'..='\u{ff9f}'|'\u{1b000}'..='\u{1b16f}'|'\u{20000}'..='\u{323af}')
}
fn word(c: char) -> bool {
    c.is_alphanumeric() && !east_asian(c)
}
fn joins(a: char, middle: char, b: char) -> bool {
    matches!(middle, '\'' | '’' | 'ʼ') && word(a) && word(b)
        || matches!(
            middle,
            '.' | ',' | '/' | ':' | '٫' | '٬' | '．' | '，' | '\u{202f}'
        ) && a.is_numeric()
            && b.is_numeric()
}
fn quote(ch: char) -> bool {
    matches!(
        ch,
        '"' | '\'' | '«' | '»' | '‹' | '›' | '\u{2018}'..='\u{201f}' | '＂' | '＇'
    )
}
fn allowed(prev: char, a: char, b: char, next: char, ja: bool, mode: KinsokuMode) -> bool {
    if matches!(
        a,
        '\u{a0}' | '\u{2011}' | '\u{2060}' | '\u{2066}'..='\u{2068}'
    ) || matches!(b, '\u{a0}' | '\u{2011}' | '\u{2060}' | '\u{2069}')
        || a == b && matches!(a, '…' | '‥' | '―' | '—')
        || quote(a)
        || quote(b)
        || matches!(a, '-' | '‐') && b.is_numeric()
        || word(a) && word(b)
        || joins(prev, a, b)
        || joins(a, b, next)
    {
        return false;
    }
    if ja || east_asian(a) || east_asian(b) {
        return flow::can_break_between(a, b, mode);
    }
    matches!(
        a,
        '-' | '‐' | '–' | '—' | '/' | '،' | '؛' | ';' | ',' | '!' | '?' | '。' | '、'
    ) && b != '/'
        && flow::can_break_between(a, b, KinsokuMode::Loose)
}

impl<'a> Story<'a> {
    pub fn new(para: &'a Paragraph, a: &Assignment<'a>, p: &Policy, f: &mut Fuel) -> Result<Self> {
        let mut text = String::new();
        let mut chunks: Vec<Chunk<'a>> = Vec::new();
        let mut protected = Vec::new();
        charge(f, 80, para.content.len())?;
        for inline in &para.content {
            let (s, language, ruby) = match inline {
                Inline::Literal(s) | Inline::Nonbreaking(s) => (s.as_str(), para.language, None),
                Inline::Ruby { base, reading } => {
                    (base.as_str(), para.language, Some(reading.as_str()))
                }
                Inline::Slot(id) => {
                    let c = a.get(id).ok_or(Error::Invalid("slot"))?;
                    (c.text.as_str(), c.language, None)
                }
            };
            f.step(s.len())?;
            f.reserve(s.len())?;
            let start = text.len();
            text.push_str(s);
            if matches!(inline, Inline::Nonbreaking(_) | Inline::Ruby { .. }) {
                protected.push(start..text.len());
            }
            if let Some(last) = chunks.last_mut()
                && last.language == language
                && last.ruby.is_none()
                && ruby.is_none()
            {
                last.span.end = text.len();
            } else {
                chunks.push(Chunk {
                    span: start..text.len(),
                    language,
                    ruby,
                });
            }
        }
        let mut hyphens = BTreeSet::new();
        for c in &chunks {
            if c.language == Language::De && !p.dictionary.is_empty() {
                let mut start = c.span.start;
                for word in text[c.span.clone()].split(' ') {
                    if let Some(points) = p.dictionary.german_breaks(word) {
                        charge(f, 32, points.len())?;
                        hyphens.extend(points.iter().map(|pos| start + pos));
                    }
                    start += word.len() + 1;
                }
            }
        }
        charge(f, 16, text.chars().count())?;
        let clusters: Vec<_> = grapheme_boundaries(&text)
            .filter_map(|i| text[i..].chars().next().map(|ch| (i, ch)))
            .collect();
        let mut cuts = vec![Break::default()];
        let mut isolates = String::new();
        let mut chunk = 0;
        let mut guard = 0;
        let mut space = None;
        let mut previous = '\0';
        for (index, &(at, ch)) in clusters.iter().enumerate() {
            let before = |n| index.checked_sub(n).map_or('\0', |i: usize| clusters[i].1);
            let next = clusters.get(index + 1).map_or('\0', |x| x.1);
            while guard < protected.len() && protected[guard].end <= at {
                guard += 1;
            }
            let inside = protected.get(guard).is_some_and(|r| at > r.start);
            let prev_lang = chunks[chunk].language;
            while chunks[chunk].span.end <= at {
                chunk += 1;
            }
            let ja = prev_lang == Language::Ja || chunks[chunk].language == Language::Ja;
            if ch == ' ' && !inside {
                space.get_or_insert(at);
                continue;
            }
            let end = space.take().unwrap_or(at);
            let hyphen = hyphens.contains(&at);
            let space_break = end < at
                && !matches!(previous, '\u{2066}'..='\u{2068}')
                && ch != '\u{2069}'
                && (!ja || flow::can_break_between(previous, ch, p.kinsoku));
            previous = ch;
            let last = cuts.last_mut().ok_or(Error::Mismatch)?;
            if end == 0 {
                last.next = at;
            } else if !inside
                && last.next < end
                && (space_break
                    || hyphen
                    || end == at && allowed(before(2), before(1), ch, next, ja, p.kinsoku))
            {
                f.reserve(48 + isolates.len())?;
                cuts.push(Break {
                    end,
                    next: at,
                    hyphen,
                    isolates: isolates.clone(),
                });
            }
            match ch {
                '\u{2066}' | '\u{2067}' => isolates.push(ch),
                '\u{2068}' => {
                    let rest = &text[at + ch.len_utf8()..];
                    let (n, rtl) = bidi::isolate_end(rest);
                    f.step(n)?;
                    isolates.push(if rtl { '\u{2067}' } else { '\u{2066}' });
                }
                '\u{2069}' => {
                    isolates.pop();
                }
                _ => {}
            }
            require(isolates.len() <= 125 * 3, "bidi depth")?;
        }
        let end = space.unwrap_or(text.len());
        require(end > 0, "empty text")?;
        cuts.push(Break {
            end,
            next: text.len(),
            isolates,
            hyphen: false,
        });
        Ok(Self {
            text,
            chunks,
            cuts,
            direction: para.language.direction(),
        })
    }
    pub fn span(&self, start: usize, end: usize) -> Range<usize> {
        self.cuts[start].next..self.cuts[end].end
    }
}
