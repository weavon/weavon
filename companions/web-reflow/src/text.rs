//! Choose a font for each character, measure it, and put each line in the
//! order in which its glyphs are painted.
use super::{Error, Result, layout::fuel};
use std::sync::OnceLock;
use weavon_script_shaper::{Font, Options};

pub const FONTS: [&[u8]; 3] = [
    include_bytes!("../../../crates/weavon-data/data/fonts/arimo-regular.ttf"),
    include_bytes!("../../../crates/weavon-data/data/fonts/arimo-bold.ttf"),
    include_bytes!("../fonts/DejaVuSans.ttf"),
];
/// The face with symbols, accents, Hebrew and Arabic.
pub const SYMBOLS: usize = 2;
/// The first of the three faces that a reader supplies: Chinese, Japanese, Korean.
pub const EAST: usize = 3;

type Faces = [Font<'static>; 3];
fn faces() -> Result<&'static Faces> {
    static FACES: OnceLock<Option<Faces>> = OnceLock::new();
    FACES
        .get_or_init(|| {
            let mut f = fuel();
            let [a, b, c] = FONTS.map(|data| Font::parse(data, &mut f).ok());
            Some([a?, b?, c?])
        })
        .as_ref()
        .ok_or(Error::Pdf)
}

/// A letter that runs from right to left.
fn leftward(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefe}'
        | '\u{10800}'..='\u{10fff}' | '\u{1e800}'..='\u{1efff}')
}
/// A character of a Chinese, Japanese or Korean font.
pub fn east(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{9fff}' | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}' | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}
fn hangul(c: char) -> bool {
    matches!(c, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}')
}
fn kana(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{31f0}'..='\u{31ff}' | '\u{ff66}'..='\u{ff9f}')
}
/// The width of a character of an east face, in thousandths of its size.
fn em(c: char) -> i32 {
    if matches!(c, '\u{ff61}'..='\u{ffdc}' | '\u{ffe8}'..='\u{ffee}') {
        500
    } else {
        1000
    }
}

/// How the letters of a text run.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Right,
    /// A line from left to right with words from right to left.
    Mixed,
    Left,
}
impl Flow {
    pub fn of(text: &str) -> Self {
        if !text.contains(leftward) {
            return Self::Right;
        }
        match text.chars().find(|c| c.is_alphabetic()) {
            Some(c) if leftward(c) => Self::Left,
            _ => Self::Mixed,
        }
    }
}

/// One painted glyph. The lengths are thousandths of the font size.
pub struct Mark {
    pub face: usize,
    /// The glyph of an embedded face, or the character of an east face.
    pub code: u32,
    pub text: std::ops::Range<usize>,
    pub advance: i32,
    pub x: i32,
    pub y: i32,
    /// No face has the character, and the glyph is a square in its place.
    pub lost: bool,
}

/// The face for east characters that a context does not decide.
fn region(text: &str) -> usize {
    if text.contains(kana) {
        EAST + 1
    } else if text.contains(hangul) {
        EAST + 2
    } else {
        EAST
    }
}

struct Setter {
    faces: &'static Faces,
    own: usize,
    east: usize,
}
impl Setter {
    fn milli(&self, face: usize, units: i32) -> i32 {
        let unit = i32::from(self.faces[face].metrics().units_per_em).max(1);
        (units * 1000 + unit / 2).div_euclid(unit)
    }
    fn embedded(&self, face: usize, gid: u16, text: std::ops::Range<usize>) -> Result<Mark> {
        let width = self.faces[face].horizontal(gid).map_err(|_| Error::Pdf)?.0;
        Ok(Mark {
            face,
            code: gid.into(),
            text,
            advance: self.milli(face, width),
            x: 0,
            y: 0,
            lost: false,
        })
    }
    fn glyph(&self, face: usize, c: char) -> Option<u16> {
        self.faces[face].glyph(c).ok().filter(|g| *g != 0)
    }
    /// `None` says that no face has the character.
    fn one(&self, c: char, at: usize) -> Result<Option<Mark>> {
        let text = at..at + c.len_utf8();
        if let Some(gid) = self.glyph(self.own, c) {
            return self.embedded(self.own, gid, text).map(Some);
        }
        if east(c) {
            return Ok(Some(Mark {
                face: if hangul(c) {
                    EAST + 2
                } else if kana(c) {
                    EAST + 1
                } else {
                    self.east
                },
                code: c.into(),
                text,
                advance: em(c),
                x: 0,
                y: 0,
                lost: false,
            }));
        }
        self.glyph(SYMBOLS, c)
            .map(|gid| self.embedded(SYMBOLS, gid, text))
            .transpose()
    }
    fn square(&self, text: std::ops::Range<usize>) -> Result<Mark> {
        let gid = self.glyph(SYMBOLS, '□').ok_or(Error::Pdf)?;
        Ok(Mark {
            lost: true,
            ..self.embedded(SYMBOLS, gid, text)?
        })
    }
}

fn setter(text: &str, bold: bool) -> Result<Setter> {
    Ok(Setter {
        faces: faces()?,
        own: usize::from(bold),
        east: region(text),
    })
}

/// The glyphs of one line from left to right. `whole` is the text of the block.
pub fn line(text: &str, whole: &str, bold: bool) -> Result<Vec<Mark>> {
    let set = setter(whole, bold)?;
    let flow = Flow::of(whole);
    if flow == Flow::Right {
        return text
            .char_indices()
            .map(|(at, c)| match set.one(c, at)? {
                Some(mark) => Ok(mark),
                None => set.square(at..at + c.len_utf8()),
            })
            .collect();
    }
    let options = Options {
        direction: Some(flow == Flow::Left),
        ..Default::default()
    };
    let shaped = set.faces[SYMBOLS]
        .shape(text, &options, &mut fuel())
        .map_err(|_| Error::Pdf)?;
    let mut out = Vec::with_capacity(shaped.glyphs.len());
    for cluster in shaped
        .glyphs
        .chunk_by(|a, b| (a.start, a.end) == (b.start, b.end))
    {
        let (start, end) = (cluster[0].start, cluster[0].end);
        let first = text[start..end].chars().next().map_or(0, char::len_utf8);
        let base = (0..cluster.len()).rev().max_by_key(|&i| cluster[i].advance);
        let mut rest = start + first..end;
        for (i, g) in cluster.iter().enumerate() {
            if g.id == 0
                && let Some(c) = text[start..end].chars().next()
            {
                out.push(match set.one(c, start)? {
                    Some(mark) => mark,
                    None => set.square(start..end)?,
                });
                continue;
            }
            let range = if cluster.len() == 1 {
                start..end
            } else if Some(i) == base {
                start..start + first
            } else {
                std::mem::replace(&mut rest, end..end)
            };
            out.push(Mark {
                face: SYMBOLS,
                code: g.id.into(),
                text: range,
                advance: set.milli(SYMBOLS, g.advance),
                x: set.milli(SYMBOLS, g.x),
                y: set.milli(SYMBOLS, g.y),
                lost: false,
            });
        }
    }
    Ok(out)
}

/// The width of each character, and the characters that no face has.
pub fn widths(text: &str, bold: bool) -> Result<(Vec<i32>, usize)> {
    let set = setter(text, bold)?;
    let mut lost = 0;
    if Flow::of(text) == Flow::Right {
        let mut out = Vec::with_capacity(text.len());
        for (at, c) in text.char_indices() {
            let mark = set.one(c, at)?;
            lost += usize::from(mark.is_none());
            out.push(match mark {
                Some(mark) => mark.advance,
                None => set.square(at..at)?.advance,
            });
        }
        return Ok((out, lost));
    }
    let mut at = std::collections::BTreeMap::new();
    for (i, (byte, _)) in text.char_indices().enumerate() {
        at.insert(byte, i);
    }
    let mut out = vec![0; at.len()];
    for mark in line(text, text, bold)? {
        if let Some(slot) = at.get(&mark.text.start).and_then(|i| out.get_mut(*i)) {
            *slot += mark.advance;
        }
        lost += usize::from(mark.lost);
    }
    Ok((out, lost))
}
/// The width in units of an embedded face, as its width table says it.
pub fn natural(mark: &Mark) -> Result<i32> {
    if mark.face >= EAST {
        return Ok(1000);
    }
    let set = setter("", false)?;
    let gid = u16::try_from(mark.code).map_err(|_| Error::Pdf)?;
    Ok(set.embedded(mark.face, gid, 0..0)?.advance)
}
