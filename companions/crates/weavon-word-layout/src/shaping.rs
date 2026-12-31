use super::*;
use crate::{
    compat::Compatibility,
    style_cascade::{Face, Para},
    unicode::{
        Bidi, bidi, bidi_class,
        lines::{self, Joint},
    },
};
use alloc::string::ToString;
use weavon_flow::{KinsokuMode, can_break_between};
use weavon_office_layout_rules::tabs_lists::{LabelAlignment, TabKind};
use weavon_office_metrics::{Faces, FontMetrics, LineMetrics};

#[derive(Default)]
pub struct SfntShaper<'a> {
    faces: Faces<'a>,
    hash: Sha256,
}
impl<'a> SfntShaper<'a> {
    pub fn add_face(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        data: &'a [u8],
        index: u32,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(data.len())?;
        reserve(f, family.len() + 1, 4)?;
        f.reserve(8192)?;
        let face = FontMetrics::parse(data, index).map_err(|_| WordLayoutError::Invalid("font"))?;
        self.faces.insert(family, bold, italic, face);
        self.hash.update(family.as_bytes());
        self.hash.update(&[0, u8::from(bold), u8::from(italic)]);
        self.hash.update(&index.to_be_bytes());
        self.hash.update(Sha256::digest(data).as_bytes());
        Ok(())
    }
    fn face(&self, s: &TextStyle<'_>, f: &mut Fuel) -> Result<&FontMetrics<'a>> {
        reserve(f, s.family.len(), 2)?;
        self.faces
            .get(s.family, s.bold, s.italic)
            .ok_or_else(|| WordLayoutError::MissingRequiredFont(s.family.to_string()))
    }
}
impl Shaper for SfntShaper<'_> {
    fn shape_segment(
        &mut self,
        text: &str,
        s: &TextStyle<'_>,
        _: TextDirection,
        _: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>> {
        let face = self.face(s, f)?;
        let mut out = BoundedVec::new();
        for (at, ch) in text.char_indices() {
            f.step(1)?;
            let id = face.glyph_index(ch).unwrap_or(0);
            let advance = face.advance_width(id).unwrap_or(0);
            out.push(
                ShapedGlyph {
                    glyph_id: id,
                    cluster_byte: u32::try_from(at).map_err(|_| BudgetError::Overflow)?,
                    x_advance_sp: Sp(sp(
                        s.size * f64::from(advance) / f64::from(face.units_per_em.get())
                    )),
                    is_breakable_space: ch == ' ',
                    is_cjk_ideograph: east_asian(ch),
                    ..Default::default()
                },
                f,
            )?;
        }
        Ok(out)
    }
    fn line_box(
        &mut self,
        s: &TextStyle<'_>,
        compat: &weavon_office_metrics::Compat,
        grid: bool,
        f: &mut Fuel,
    ) -> Result<LineBox> {
        let m = LineMetrics::of(self.face(s, f)?);
        Ok(m.line_box_on_grid(
            weavon_office_metrics::Sp::from_points(s.size),
            compat,
            if grid {
                LayoutGrid::Word600Dpi
            } else {
                LayoutGrid::Unquantized
            },
        ))
    }
    fn font_metrics_digest(&self) -> Digest32 {
        self.hash.clone().finalize()
    }
    fn math_constants(&self, size: Sp) -> omml::MathConstants {
        self.faces
            .get("Cambria Math", false, false)
            .and_then(|face| omml::MathConstants::from_face(face, size))
            .unwrap_or_else(|| omml::MathConstants::scaled(size))
    }
}
/// Ideographs, kana, Hangul and the full width forms.
pub(crate) fn east_asian(c: char) -> bool {
    matches!(c as u32,0x2e80..=0x9fff|0xac00..=0xd7af|0xf900..=0xfaff|0xff01..=0xff60|0x20000..=0x323af)
}

/// The shaper of the caller, with checked line boxes and the fallback for missing fonts.
pub(crate) struct Host<'s> {
    pub shaper: &'s mut dyn Shaper,
    pub compat: Compatibility,
    pub strict: bool,
}
impl Host<'_> {
    pub fn bounds(&mut self, style: &TextStyle<'_>, f: &mut Fuel) -> Result<LineBox> {
        let metrics = self.compat.metrics;
        self.line_box(style, &metrics, metrics.printer_dpi.is_some(), f)
    }
}
impl Shaper for Host<'_> {
    fn shape_segment(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        dir: TextDirection,
        lang: Option<&str>,
        f: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>> {
        match self.shaper.shape_segment(text, style, dir, lang, f) {
            Err(WordLayoutError::MissingRequiredFont(_)) if !self.strict => {}
            other => return other,
        }
        let mut glyphs = BoundedVec::new();
        for (at, c) in text.char_indices() {
            f.step(1)?;
            glyphs.push(
                ShapedGlyph {
                    cluster_byte: at as u32,
                    x_advance_sp: Sp(sp(style.size) / if east_asian(c) { 1 } else { 2 }),
                    ..Default::default()
                },
                f,
            )?;
        }
        Ok(glyphs)
    }
    fn line_box(
        &mut self,
        style: &TextStyle<'_>,
        compat: &weavon_office_metrics::Compat,
        grid: bool,
        f: &mut Fuel,
    ) -> Result<LineBox> {
        let bounds = match self.shaper.line_box(style, compat, grid, f) {
            Err(WordLayoutError::MissingRequiredFont(_)) if !self.strict => LineBox {
                above: style.size * 0.8,
                below: style.size * 0.2,
            },
            other => other?,
        };
        let range = 0. ..=pts(MAX_LENGTH);
        if range.contains(&bounds.above) && range.contains(&bounds.below) {
            Ok(bounds)
        } else {
            Err(WordLayoutError::Invalid("font bounds"))
        }
    }
    fn font_metrics_digest(&self) -> Digest32 {
        self.shaper.font_metrics_digest()
    }
    fn math_constants(&self, size: Sp) -> omml::MathConstants {
        self.shaper.math_constants(size)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Break {
    Line,
    Page,
    Column,
}
/// What a token shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Show {
    Text,
    /// A character without a glyph, such as a direction control.
    Nothing,
    /// A soft hyphen with its width at the end of a line.
    Hyphen(i64),
    /// The index of an object of the paragraph.
    Object(usize),
    Break(Break),
    /// A tab to a place of the text column, or of the indents when `true` (`w:ptab`).
    Place(TabKind, bool),
    /// The paragraph mark on a line of its own.
    Mark,
}
#[derive(Debug, Clone, Copy)]
pub(crate) struct Token {
    pub start: usize,
    pub end: usize,
    pub c: char,
    pub width: i64,
    /// The space before the token when it does not start a line.
    pub lead: i64,
    pub metrics: usize,
    pub paint: Digest32,
    pub show: Show,
    pub joint: Joint,
    pub class: Bidi,
    pub level: u8,
}
impl Token {
    pub fn is_tab(&self) -> bool {
        matches!(self.show, Show::Place(..)) || self.show == Show::Text && self.c == '\t'
    }
    pub fn is_blank(&self) -> bool {
        match self.show {
            Show::Text => matches!(self.c, ' ' | '\t'),
            Show::Object(_) => false,
            _ => true,
        }
    }
}
/// A result that is known only after its line has a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Live {
    /// The index of a field in its paragraph.
    Field(usize),
    /// The index of a note reference in the document.
    Note(usize),
}
#[derive(Debug, Clone)]
pub(crate) struct Object {
    pub kind: AtomKind,
    pub text: String,
    pub width: i64,
    pub bounds: LineBox,
    pub paint: Digest32,
    pub live: Option<Live>,
}
/// The inline content of a paragraph.
#[derive(Default)]
pub(crate) struct Content {
    pub text: String,
    pub tokens: Vec<Token>,
    pub objects: BoundedVec<Object>,
    /// The line box and the font size of the runs.
    pub metrics: BoundedVec<(LineBox, i64)>,
    /// The paint of the underlined spaces when they end a line.
    pub plain_spaces: BoundedVec<(usize, Digest32)>,
    /// The tokens of the list label and its place at the start of the first line.
    pub label: (usize, LabelAlignment),
}
#[derive(Clone, Copy)]
struct Piece {
    start: usize,
    end: usize,
    face: usize,
    show: Show,
}
/// Collects the runs of a paragraph in reading order.
#[derive(Default)]
pub(crate) struct Builder<'a> {
    text: String,
    pieces: BoundedVec<Piece>,
    faces: BoundedVec<Face<'a>>,
    objects: BoundedVec<Object>,
    label: (usize, LabelAlignment),
}
impl<'a> Builder<'a> {
    pub fn position(&self) -> usize {
        self.text.len()
    }
    pub fn ends_with_break(&self) -> Option<Break> {
        match self.pieces.last()?.show {
            Show::Break(kind) => Some(kind),
            _ => None,
        }
    }
    pub fn mark_label(&mut self, align: LabelAlignment) {
        self.label = (self.text.len(), align);
    }
    fn add(&mut self, text: &str, show: Show, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        let start = self.text.len();
        reserve(f, text.len(), 2)?;
        f.step(text.len())?;
        if text.contains(is_control) {
            let clean = |c| if is_control(c) { ' ' } else { c };
            self.text.extend(text.chars().map(clean));
        } else {
            self.text.push_str(text);
        }
        self.faces.push(face, f)?;
        let piece = Piece {
            start,
            end: self.text.len(),
            face: self.faces.len() - 1,
            show,
        };
        self.pieces.push(piece, f)?;
        Ok(())
    }
    pub fn text(&mut self, text: &str, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        if face.hidden || text.is_empty() {
            return Ok(());
        }
        self.add(text, Show::Text, face, f)
    }
    pub fn hard(&mut self, kind: Break, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        self.add("", Show::Break(kind), face, f)?;
        self.close('\u{2028}');
        Ok(())
    }
    pub fn place(
        &mut self,
        kind: TabKind,
        indented: bool,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        self.add("", Show::Place(kind, indented), face, f)?;
        self.close('\t');
        Ok(())
    }
    pub fn mark(&mut self, face: Face<'a>, f: &mut Fuel) -> Result<()> {
        self.add("", Show::Mark, face, f)?;
        self.close('\u{2029}');
        Ok(())
    }
    /// Adds an object. `like` is the character whose direction and line breaks it follows.
    pub fn object(
        &mut self,
        object: Object,
        like: char,
        face: Face<'a>,
        f: &mut Fuel,
    ) -> Result<()> {
        self.objects.push(object, f)?;
        self.add("", Show::Object(self.objects.len() - 1), face, f)?;
        self.close(like);
        Ok(())
    }
    /// Gives the last piece its one character.
    fn close(&mut self, c: char) {
        self.text.push(c);
        if let Some(piece) = self.pieces.last_mut() {
            piece.end = self.text.len();
        }
    }
    /// Removes what comes after `start` when it is plain text, and returns it with its face.
    pub fn cut(&mut self, start: usize) -> Option<(String, Option<Face<'a>>)> {
        let first = self.pieces.partition_point(|p| p.start < start);
        if self.pieces[first..].iter().any(|p| p.show != Show::Text) {
            return None;
        }
        let face = self.pieces.get(first).map(|p| self.faces[p.face]);
        while self.pieces.len() > first {
            self.pieces.pop();
        }
        Some((self.text.split_off(start), face))
    }
    /// The text without control characters and objects.
    pub fn plain_text(&self, start: usize, f: &mut Fuel) -> Result<String> {
        let mut out = String::new();
        for piece in self.pieces.iter().filter(|p| p.start >= start) {
            f.step(piece.end - piece.start)?;
            f.reserve(piece.end - piece.start)?;
            match piece.show {
                Show::Text => out.push_str(&self.text[piece.start..piece.end]),
                Show::Object(at) => out.push_str(&self.objects[at].text),
                Show::Break(_) | Show::Place(..) => out.push(' '),
                _ => {}
            }
        }
        Ok(out)
    }
    /// Resolves directions and line breaks over the whole paragraph, and shapes its runs.
    pub fn finish(self, para: &Para<'_>, host: &mut Host<'_>, f: &mut Fuel) -> Result<Content> {
        let mut chars = BoundedVec::new();
        let mut classes = BoundedVec::new();
        for piece in self.pieces.iter() {
            let rtl = self.faces[piece.face].rtl;
            for c in self.text[piece.start..piece.end].chars() {
                f.step(1)?;
                let class = match bidi_class(c) {
                    Bidi::On | Bidi::Ws | Bidi::Es | Bidi::Et | Bidi::Cs
                        if rtl && piece.show == Show::Text =>
                    {
                        Bidi::R
                    }
                    class => class,
                };
                chars.push(c, f)?;
                classes.push(class, f)?;
            }
        }
        let (_, levels) = bidi::resolve(&chars, &classes, Some(para.rtl), f)?;
        let strict = para.kinsoku == KinsokuMode::Strict;
        let mut joints = lines::joints(&chars, strict, f)?;
        for i in 1..chars.len() {
            let (a, b) = (chars[i - 1], chars[i]);
            if joints[i] == Joint::Open
                && (east_asian(a) || east_asian(b))
                && !can_break_between(a, b, para.kinsoku)
            {
                joints[i] = Joint::Tight;
            }
        }
        let mut run = Run {
            host,
            chars: &chars,
            classes: &classes,
            levels: &levels,
            joints: &joints,
            at: 0,
            tokens: BoundedVec::new(),
            metrics: BoundedVec::new(),
            plain_spaces: BoundedVec::new(),
        };
        run.tokens.try_reserve_exact(chars.len(), f)?;
        for piece in self.pieces.iter() {
            let face = &self.faces[piece.face];
            if piece.show == Show::Text {
                run.text(&self.text, *piece, face, f)?;
            } else {
                run.other(*piece, face, &self.objects, f)?;
            }
        }
        let (mut tokens, metrics) = (run.tokens.into_vec(), run.metrics);
        let plain_spaces = run.plain_spaces;
        f.step(tokens.len())?;
        for i in 1..tokens.len() {
            let (a, b) = (tokens[i - 1], tokens[i]);
            if a.show != Show::Text || b.show != Show::Text {
                continue;
            }
            let em = metrics[b.metrics].1;
            let ideograph = |c: char| east_asian(c) && c.is_alphanumeric();
            if ideograph(a.c) != ideograph(b.c) {
                let latin = if ideograph(a.c) { b.c } else { a.c };
                let letter = latin.is_alphabetic() && !east_asian(latin);
                if para.de && letter || para.dn && latin.is_ascii_digit() {
                    tokens[i].lead = em / 4;
                }
            }
            if host.compat.balance && east_asian(a.c) != east_asian(b.c) {
                let half = if east_asian(a.c) { i } else { i - 1 };
                let half = &mut tokens[half];
                let em = metrics[half.metrics].1;
                if half.c == ' ' {
                    half.width = em / 2;
                } else if half.c.is_ascii_alphanumeric() {
                    half.width = half.width.min(em / 2);
                }
            }
        }
        let label = tokens.partition_point(|t| t.start < self.label.0);
        Ok(Content {
            text: self.text,
            tokens,
            objects: self.objects,
            metrics,
            plain_spaces,
            label: (label, self.label.1),
        })
    }
}
/// Characters that XML text can hold and that Word shows as a space.
fn is_control(c: char) -> bool {
    matches!(c, '\n'..='\r' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// Turns the pieces of a paragraph into tokens.
struct Run<'h, 's, 'c> {
    host: &'h mut Host<'s>,
    chars: &'c [char],
    classes: &'c [Bidi],
    levels: &'c [u8],
    joints: &'c [Joint],
    at: usize,
    tokens: BoundedVec<Token>,
    metrics: BoundedVec<(LineBox, i64)>,
    plain_spaces: BoundedVec<(usize, Digest32)>,
}
impl Run<'_, '_, '_> {
    fn measure(&mut self, style: &TextStyle<'_>, f: &mut Fuel) -> Result<usize> {
        let item = (self.host.bounds(style, f)?, sp(style.size));
        if self.metrics.last() != Some(&item) {
            self.metrics.push(item, f)?;
        }
        Ok(self.metrics.len() - 1)
    }
    fn token(&self, (start, end): (usize, usize), show: Show, metrics: usize) -> Token {
        let at = self.at;
        Token {
            start,
            end,
            c: self.chars[at],
            width: 0,
            lead: 0,
            metrics,
            paint: Digest32::from_bytes([0; 32]),
            show,
            joint: self.joints[at],
            class: self.classes[at],
            level: self.levels[at],
        }
    }
    fn other(
        &mut self,
        piece: Piece,
        face: &Face<'_>,
        objects: &[Object],
        f: &mut Fuel,
    ) -> Result<()> {
        let metrics = self.measure(&face.style(' ', false), f)?;
        let mut token = self.token((piece.start, piece.end), piece.show, metrics);
        if let Show::Object(index) = piece.show {
            let object = &objects[index];
            token.width = object.width;
            token.paint = object.paint;
            self.metrics
                .push((object.bounds, sp(object.bounds.height())), f)?;
            token.metrics = self.metrics.len() - 1;
        }
        self.at += 1;
        self.tokens.push(token, f)?;
        Ok(())
    }
    fn text(&mut self, text: &str, piece: Piece, face: &Face<'_>, f: &mut Fuel) -> Result<()> {
        let mut from = piece.start;
        let mut complex = false;
        while from < piece.end {
            let is_complex = |class, before| match class {
                Bidi::R | Bidi::Al | Bidi::An => true,
                Bidi::Nsm | Bidi::Bn => before,
                _ => false,
            };
            let first = self.chars[self.at];
            complex = is_complex(self.classes[self.at], complex);
            let style = face.style(first, complex);
            let (level, wide) = (self.levels[self.at], east_asian(first));
            let mut to = from;
            for (i, c) in text[from..piece.end].chars().enumerate() {
                f.step(1)?;
                let at = self.at + i;
                let class = self.classes[at];
                let same = i == 0
                    || matches!(class, Bidi::Nsm | Bidi::Bn)
                    || self.levels[at] == level
                        && is_complex(class, complex) == complex
                        && east_asian(c) == wide
                        && face.style(c, complex).family == style.family;
                if !same {
                    break;
                }
                to += c.len_utf8();
            }
            self.segment(&text[from..to], from, &style, (face, complex, wide), f)?;
            from = to;
        }
        Ok(())
    }
    fn segment(
        &mut self,
        part: &str,
        offset: usize,
        style: &TextStyle<'_>,
        (face, complex, wide): (&Face<'_>, bool, bool),
        f: &mut Fuel,
    ) -> Result<()> {
        let metrics = self.measure(style, f)?;
        let dir = if self.levels[self.at] % 2 == 1 {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        };
        let lang = face.language(wide, complex);
        let mut glyphs = self.host.shape_segment(part, style, dir, lang, f)?;
        let count = glyphs.len().max(1);
        let sorting = count.checked_mul(count.ilog2() as usize + 1);
        f.step(sorting.ok_or(BudgetError::Overflow)?)?;
        reserve(f, count, core::mem::size_of::<ShapedGlyph>())?;
        glyphs.sort_by_key(|g| g.cluster_byte);
        let digest = |underline: bool, f: &mut Fuel| -> Result<Digest32> {
            let mut hash = Sha256::new();
            f.step(style.family.len() + 1)?;
            hash.update(style.family.as_bytes());
            hash.update(&[255, u8::from(style.bold), u8::from(style.italic)]);
            for v in [sp(style.size), face.spacing, face.scale] {
                hash.update(&v.to_be_bytes());
            }
            face.paint(&mut hash, underline, f)?;
            Ok(hash.finalize())
        };
        let (paint, plain) = (digest(true, f)?, digest(false, f)?);
        let mut left = &glyphs[..];
        let mut start = 0;
        while start < part.len() {
            let first = left.first().map_or(0, |g| g.cluster_byte);
            let count = left.iter().take_while(|g| g.cluster_byte == first).count();
            let (cluster, tail) = left.split_at(count);
            left = tail;
            let end = tail.first().map_or(part.len(), |g| g.cluster_byte as usize);
            let text = part
                .get(start..end)
                .filter(|text| !text.is_empty())
                .ok_or(WordLayoutError::Invalid("glyph cluster"))?;
            f.step(count + 1)?;
            let mut width = 0i64;
            for glyph in cluster {
                let sum = width.checked_add(glyph.x_advance_sp.0);
                width = sum.ok_or(BudgetError::Overflow)?;
            }
            if !(0..=MAX_LENGTH).contains(&width) {
                return Err(WordLayoutError::Invalid("glyph advance"));
            }
            width = (width * face.scale / 100 + face.spacing).clamp(0, MAX_LENGTH);
            let painted = |paint: Digest32| {
                let mut hash = Sha256::new();
                hash.update(&paint.as_bytes()[..24]);
                for glyph in cluster {
                    hash.update(&glyph.glyph_id.to_be_bytes());
                    for v in [glyph.x_advance_sp, glyph.x_offset_sp, glyph.y_offset_sp] {
                        hash.update(&v.0.to_be_bytes());
                    }
                }
                hash.finalize()
            };
            let span = (offset + start, offset + end);
            let mut token = self.token(span, Show::Text, metrics);
            token.width = width;
            token.paint = painted(paint);
            if token.c == '\u{ad}' {
                token.show = Show::Hyphen(width);
                token.width = 0;
            } else if bidi::removed(token.class) || is_direction(token.c) {
                token.show = Show::Nothing;
                token.width = 0;
            } else if token.c == ' ' && plain != paint && !self.host.compat.underline_spaces {
                self.plain_spaces
                    .push((self.tokens.len(), painted(plain)), f)?;
            } else if token.c == '\u{3000}' && self.host.compat.balance {
                token.width = sp(style.size);
            }
            self.at += text.chars().count();
            self.tokens.push(token, f)?;
            start = end;
        }
        Ok(())
    }
}
/// The isolates and marks that set a direction and have no glyph.
fn is_direction(c: char) -> bool {
    matches!(
        c,
        '\u{200e}' | '\u{200f}' | '\u{61c}' | '\u{2066}'..='\u{2069}'
    )
}
