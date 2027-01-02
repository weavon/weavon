use super::*;
use unicode::{ccc, compose, decompose, mark, modifier};

/// A character that extends the cluster of the character before it.
fn continues(previous: char, c: char, flags: usize) -> bool {
    let flag = |c| matches!(c, '\u{1f1e6}'..='\u{1f1ff}');
    mark(c)
        || matches!(c, '\u{200c}' | '\u{200d}' | '\u{ff9e}' | '\u{ff9f}')
        || matches!(c, '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
        || previous == '\u{200d}' && unicode::pict(c)
        || flag(c) && flags % 2 == 1
}
fn veil(c: char) -> Veil {
    match c {
        '\u{200d}' => Veil::Joiner,
        '\u{200c}' => Veil::NonJoiner,
        '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{e0020}'..='\u{e007f}' => Veil::Selector,
        _ if unicode::ignorable(c) => Veil::Hidden,
        _ => Veil::Visible,
    }
}
fn selector(c: char) -> bool {
    matches!(c, '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}
/// The character that takes the place of one that the font lacks.
fn stand_in(c: char) -> Option<char> {
    match c {
        '\u{2011}' => Some('\u{2010}'),
        '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => Some(' '),
        _ => None,
    }
}
/// Thai and Lao SARA AM is a ring above the letter and a vowel after it.
fn sara_am(c: char) -> Option<(char, char)> {
    match c {
        '\u{e33}' => Some(('\u{e4d}', '\u{e32}')),
        '\u{eb3}' => Some(('\u{ecd}', '\u{eb2}')),
        _ => None,
    }
}
fn above(c: char) -> bool {
    let thai = u32::from(c) & !0x80;
    matches!(thai, 0xe31 | 0xe34..=0xe37 | 0xe3b | 0xe47..=0xe4c | 0xe4e)
}

/// Map a run of text to nominal glyphs in canonical order.
pub(super) struct Mapper<'a, 'b, 'c> {
    pub run: &'c mut Run<'a, 'b>,
    pub engine: Engine,
    pub level: u8,
    /// The first glyph of the Korean syllable that the next character follows.
    pub syllable: Option<usize>,
}
impl Mapper<'_, '_, '_> {
    /// Map the characters in `text`, which starts at byte `offset`.
    pub fn map(&mut self, text: &str, offset: usize, f: &mut Fuel) -> Result<()> {
        f.step(text.len())?;
        let mut rest = text;
        let mut previous = '\0';
        let mut cluster = offset;
        let mut flags = 0;
        while let Some(c) = rest.chars().next() {
            let at = offset + text.len() - rest.len();
            if !continues(previous, c, flags) && sara_am(c).is_none() || rest.len() == text.len() {
                cluster = at
            }
            flags = if matches!(c, '\u{1f1e6}'..='\u{1f1ff}') {
                flags + 1
            } else {
                0
            };
            previous = c;
            let mut used = 0;
            if self.engine == Engine::Hangul {
                used = self.hangul(rest, cluster, f)?
            }
            if used == 0 {
                self.syllable = None;
                used = self.scalar(rest, c, cluster, f)?
            }
            previous = rest[..used].chars().next_back().unwrap_or(previous);
            rest = &rest[used..]
        }
        reorder(&mut self.run.glyphs, self.engine == Engine::Joined, f)?;
        self.compose(f)
    }

    fn glyph(&self, c: char, start: usize) -> Result<Glyph> {
        let font = self.run.font;
        let mut mask = if jamo(c) {
            mask::ALL
        } else {
            mask::ALL | mask::WORD
        };
        let mut id = 0;
        if self.run.rtl {
            let other = mirrored(c);
            if other != c {
                id = font.glyph(other)?
            }
            if id == 0 {
                mask |= mask::UNMIRRORED
            }
        }
        if id == 0 {
            id = font.glyph(c)?
        }
        self.with_id(c, id, start, mask)
    }
    fn with_id(&self, source: char, id: u16, start: usize, mask: u32) -> Result<Glyph> {
        let class = if unicode::category(source) == unicode::Category::Mn {
            Class::Mark
        } else {
            Class::Base
        };
        Ok(Glyph {
            id,
            start,
            components: 1,
            source,
            level: self.level,
            state: State {
                mask,
                class: self.run.font.class_or(id, class)?,
                veil: veil(source),
                role: if self.engine == Engine::Indic {
                    indic::role(source)
                } else {
                    Role::default()
                },
                ..State::default()
            },
            ..Glyph::default()
        })
    }

    /// Map one character and the variation selector after it.
    fn scalar(&mut self, rest: &str, c: char, start: usize, f: &mut Fuel) -> Result<usize> {
        let mut after = rest[c.len_utf8()..].chars();
        let next = after.next();
        if let Some(s) = next.filter(|&s| selector(s))
            && let Some(id) = self.run.font.variant(c, s)?
        {
            let mut g = self.with_id(c, id, start, mask::ALL | mask::WORD)?;
            g.state.chosen = true;
            push(&mut self.run.glyphs, g, f)?;
            return Ok(c.len_utf8() + s.len_utf8());
        }
        let g = self.glyph(c, start)?;
        if let Some((ring, vowel)) = sara_am(c) {
            let ring = self.glyph(ring, start)?;
            let vowel = self.glyph(vowel, start)?;
            if ring.id != 0 && vowel.id != 0 {
                let v = &mut self.run.glyphs;
                let count = v.iter().rev().take_while(|g| above(g.source)).count();
                grow(v, 2, f)?;
                f.step(count)?;
                v.insert(v.len() - count, ring);
                v.push(vowel);
                return Ok(c.len_utf8());
            }
        }
        let whole = g.id != 0
            && match self.engine {
                Engine::Indic => matches!(c, '\u{9dc}' | '\u{9dd}' | '\u{b94}'),
                _ => !mark(c) && !next.is_some_and(mark),
            };
        if whole || !self.split(g, f)? {
            let g = match stand_in(c).filter(|_| g.id == 0) {
                Some(other) => {
                    let id = self.run.font.glyph(other)?;
                    self.with_id(c, id, start, g.state.mask)?
                }
                None => g,
            };
            push(&mut self.run.glyphs, g, f)?
        }
        Ok(c.len_utf8())
    }

    /// Decompose a character as far as the font has glyphs for its parts.
    fn split(&mut self, g: Glyph, f: &mut Fuel) -> Result<bool> {
        let Some((a, b)) = decompose(g.source) else {
            return Ok(false);
        };
        let b = b.map(|b| self.glyph(b, g.start)).transpose()?;
        if b.is_some_and(|b| b.id == 0) {
            return Ok(false);
        }
        let a = self.glyph(a, g.start)?;
        if !nested(f, |f| self.split(a, f))? {
            if a.id == 0 {
                return Ok(false);
            }
            push(&mut self.run.glyphs, a, f)?
        }
        if let Some(b) = b {
            push(&mut self.run.glyphs, b, f)?
        }
        Ok(true)
    }

    /// Join each letter with the marks after it when the font has the result.
    fn compose(&mut self, f: &mut Fuel) -> Result<()> {
        let count = self.run.glyphs.len();
        f.step(count)?;
        let mut starter: Option<usize> = None;
        let mut last = 0;
        let mut write = 0;
        for i in 0..count {
            let g = self.run.glyphs[i];
            if !mark(g.source) {
                starter = (!g.state.chosen).then_some(write);
                last = 0
            } else {
                let class = ccc(g.source);
                if let Some(j) = starter
                    && (last == 0 || last < class)
                    && let Some(c) = pair(self.run.glyphs[j].source, g.source)
                {
                    let whole = self.glyph(c, self.run.glyphs[j].start)?;
                    if whole.id != 0 {
                        self.run.glyphs[j] = whole;
                        continue;
                    }
                }
                last = class;
                if class == 0 {
                    starter = None
                }
            }
            self.run.glyphs[write] = g;
            write += 1
        }
        self.run.glyphs.truncate(write);
        Ok(())
    }

    /// Map a Korean syllable, and return the number of bytes that it takes.
    fn hangul(&mut self, rest: &str, start: usize, f: &mut Fuel) -> Result<usize> {
        let mut chars = rest.chars();
        let Some(first) = chars.next() else {
            return Ok(0);
        };
        if matches!(first, '\u{302e}' | '\u{302f}') {
            return self.tone(first, start, f);
        }
        let mut next = chars.clone().next();
        let mut used = first.len_utf8();
        let (l, v, mut t) = match first {
            '가'..='힣' => {
                let s = u32::from(first) - 0xac00;
                let t = (s % 28 != 0).then_some(0x11a7 + s % 28);
                (0x1100 + s / 588, 0x1161 + s % 588 / 28, t)
            }
            '\u{1100}'..='\u{115f}' | '\u{a960}'..='\u{a97c}' => {
                let Some(v) =
                    next.filter(|v| matches!(v, '\u{1160}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}'))
                else {
                    return Ok(0);
                };
                chars.next();
                next = chars.next();
                used += v.len_utf8();
                (u32::from(first), u32::from(v), None)
            }
            _ => return Ok(0),
        };
        if t.is_none()
            && let Some(c) =
                next.filter(|t| matches!(t, '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}'))
        {
            used += c.len_utf8();
            t = Some(u32::from(c))
        }
        let begin = self.run.glyphs.len();
        self.syllable = Some(begin);
        let modern =
            matches!((l, v), (0x1100..=0x1112, 0x1161..=0x1175)) && t.is_none_or(|t| t <= 0x11c2);
        if modern {
            let s = 0xac00 + (l - 0x1100) * 588 + (v - 0x1161) * 28 + t.map_or(0, |t| t - 0x11a7);
            if let Some(whole) = char::from_u32(s) {
                let g = self.glyph(whole, start)?;
                if g.id != 0 {
                    push(&mut self.run.glyphs, g, f)?;
                    return Ok(used);
                }
            }
        }
        let parts = [
            (Some(l), mask::LJMO),
            (Some(v), mask::VJMO),
            (t, mask::TJMO),
        ];
        for (c, form) in parts {
            let Some(c) = c.and_then(char::from_u32) else {
                continue;
            };
            let mut g = self.glyph(c, start)?;
            if g.id == 0 {
                self.run.glyphs.truncate(begin);
                return Ok(0);
            }
            g.state.mask = mask::ALL | form;
            push(&mut self.run.glyphs, g, f)?
        }
        Ok(used)
    }

    /// A tone mark with a width stands before its syllable. Without a syllable
    /// it gets a dotted circle.
    fn tone(&mut self, c: char, start: usize, f: &mut Fuel) -> Result<usize> {
        let mark = self.glyph(c, start)?;
        let wide = self.run.font.horizontal(mark.id)?.0 != 0;
        let syllable = self.syllable.take();
        let mut at = syllable.unwrap_or(self.run.glyphs.len());
        if syllable.is_none() {
            let circle = self.glyph('\u{25cc}', start)?;
            if circle.id != 0 {
                push(&mut self.run.glyphs, circle, f)?
            }
        }
        if !wide {
            at = self.run.glyphs.len()
        }
        grow(&mut self.run.glyphs, 1, f)?;
        f.step(self.run.glyphs.len() - at)?;
        self.run.glyphs.insert(at, mark);
        Ok(c.len_utf8())
    }
}

/// A part of a Korean syllable, which contextual alternates leave alone.
fn jamo(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{a960}'..='\u{a97c}' | '\u{d7b0}'..='\u{d7fb}')
}

/// Compose two characters. Bengali YYA composes here, although canonical
/// composition leaves it apart, because fonts draw it as one letter.
fn pair(a: char, b: char) -> Option<char> {
    if (a, b) == ('\u{9af}', '\u{9bc}') {
        return Some('\u{9df}');
    }
    compose(a, b)
}

/// The rank of a mark in the order that fonts expect. It follows the combining
/// class, except where that order separates marks that fonts draw together.
fn rank_of(c: char) -> u8 {
    match (ccc(c), c) {
        (24, _) => 10,
        (25, _) => 11,
        (21, _) => 12,
        (23, _) => 13,
        (19, _) => 14,
        (k @ 11..=13, _) => k + 4,
        (k @ 15..=18, _) => k + 3,
        (10, _) => 22,
        (14, _) => 23,
        (20, _) => 24,
        (22, _) => 25,
        (33, _) => 27,
        (k @ 27..=32, _) => k + 1,
        (103, _) => 3,
        (84, _) => 4,
        (91, _) => 5,
        (_, '\u{f39}') => 128,
        (132, _) => 130,
        (130, _) => 131,
        (_, '\u{1a60}') => 254,
        (k, _) => k,
    }
}
/// Sort each sequence of marks. Arabic marks that modify a letter come first.
/// After Hebrew Patah or Qamats, a mark below the letter goes before Sheva or
/// Hiriq, as in the spelling of Jerusalem.
fn reorder(v: &mut [Glyph], arabic: bool, f: &mut Fuel) -> Result<()> {
    let mut order = Vec::new();
    for sequence in v.split_mut(|g| ccc(g.source) == 0) {
        if sequence.len() < 2 {
            continue;
        }
        rank(sequence, |g| rank_of(g.source), &mut order, f)?;
        permute(sequence, &mut order);
        let hebrew = |w: &[Glyph]| {
            let class = |i: usize| ccc(w[i].source);
            matches!((class(0), class(1), class(2)), (17 | 18, 10 | 14, 22 | 220))
        };
        if let Some(i) = sequence.windows(3).position(hebrew) {
            sequence.swap(i + 1, i + 2)
        }
        if arabic {
            for class in [230, 220] {
                let Some(start) = sequence.iter().position(|g| ccc(g.source) == class) else {
                    continue;
                };
                let count = sequence[start..]
                    .iter()
                    .take_while(|g| ccc(g.source) == class && modifier(g.source))
                    .count();
                sequence[..start + count].rotate_right(count)
            }
        }
    }
    Ok(())
}
