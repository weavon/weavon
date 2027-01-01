use super::line_run::WrittenRun;
use super::*;
use crate::cjk::tategaki::{Orientation, orientation};
use std::time::Instant;
use weavon_ast::slicing::EditExt as _;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::{CancelToken, Error};

/// The author's box around inline code: padding, border and corner radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CodeBox {
    /// The horizontal inset of the pill on each side, in points.
    pub(crate) pad_x: f64,
    /// The vertical inset added above and below the pill, in points.
    pub(crate) pad_y: f64,
    /// The border color and width, when the author set one.
    pub(crate) border: Option<(Rgb, f64)>,
    /// The corner radius of the border, in points.
    pub(crate) radius: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RunStyle {
    pub(crate) size: f64,
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) mono: bool,
    /// The `font-family` list of the run, or `None` for the bundled
    /// faces. See [`Fonts::resolve_family`].
    pub(crate) family: Option<FamilyId>,
    pub(crate) caps: bool,
    pub(crate) color: Rgb,
    pub(crate) underline: bool,
    pub(crate) strike: bool,
    /// A fill behind the text, for code and marked text.
    pub(crate) bg: Option<Rgb>,
    /// The author's padding and border around inline code.
    pub(crate) code_box: Option<CodeBox>,
    /// The size factor of superscript and subscript text.
    pub(crate) scale: f64,
    /// The baseline shift, as a fraction of `size`.
    pub(crate) rise: f64,
    pub(crate) link: Option<usize>,
    /// Optional CJK emphasis mark style (`text-emphasis`).
    pub(crate) emphasis: Option<EmphasisStyle>,
    /// The CJK chain that the run of CJK text of this style selected. See
    /// [`Fonts::cjk_run_font`].
    pub(crate) cjk: u16,
}

impl RunStyle {
    /// The font of this style, with its `font-family` list.
    pub(crate) fn font(&self) -> Font {
        Font::pick(self.bold, self.italic, self.mono)
            .with_cjk(self.cjk)
            .with_family(self.family)
    }

    /// Sets the `font-family` list. The first choice of the list decides
    /// the monospaced spacing; without a choice the names decide it.
    pub(crate) fn set_family(&mut self, fonts: &mut Fonts, family: &FontFamily) {
        self.family = fonts.resolve_family(&family.names);
        self.mono = self.family.map_or(family.mono, |id| fonts.family_mono(id));
    }

    #[inline(never)]
    pub(crate) fn font_size(&self) -> f64 {
        self.size * self.scale * if self.caps { 0.85 } else { 1.0 }
    }

    pub(super) fn key(&self) -> [u64; 22] {
        let flags = u64::from(self.bold)
            | u64::from(self.italic) << 1
            | u64::from(self.mono) << 2
            | u64::from(self.caps) << 3
            | u64::from(self.underline) << 4
            | u64::from(self.strike) << 5
            | u64::from(self.cjk) << 6;
        let bg = self.bg.map_or([u64::MAX; 3], |c| c.map(f64::to_bits));
        let em = EmphasisStyle::key_words(self.emphasis);
        let code = self.code_box.map_or([u64::MAX; 7], |b| {
            let (width, color) = match b.border {
                Some((color, width)) => (width.to_bits(), color.map(f64::to_bits)),
                None => (u64::MAX, [u64::MAX; 3]),
            };
            [
                b.pad_x.to_bits(),
                b.pad_y.to_bits(),
                b.radius.to_bits(),
                width,
                color[0],
                color[1],
                color[2],
            ]
        });
        [
            self.size.to_bits(),
            flags,
            self.color[0].to_bits(),
            self.color[1].to_bits(),
            self.color[2].to_bits(),
            bg[0],
            bg[1],
            bg[2],
            self.scale.to_bits(),
            self.rise.to_bits(),
            em[0],
            em[1],
            em[2],
            em[3],
            code[0],
            code[1],
            code[2],
            code[3],
            code[4],
            code[5],
            code[6],
            self.family.map_or(u64::MAX, FamilyId::key),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct StyleId {
    index: u16,
    link: Option<u32>,
}

impl StyleId {
    pub(crate) fn link(self) -> Option<usize> {
        self.link.map(|link| link as usize)
    }

    pub(super) fn index(self) -> usize {
        usize::from(self.index)
    }
}

const STEPS_BETWEEN_STOP_CHECKS: u32 = 256;

#[derive(Clone, Default)]
pub(crate) struct StopSignal {
    cancel: Option<CancelToken>,
    deadline: Option<Instant>,
    unchecked_steps: u32,
}

impl StopSignal {
    pub(crate) fn of(context: &Context) -> Self {
        Self {
            cancel: context.cancel_token().cloned(),
            deadline: context.deadline(),
            unchecked_steps: 0,
        }
    }

    pub(crate) fn check(&self) -> Result<()> {
        if self.cancel.as_ref().is_some_and(CancelToken::is_cancelled) {
            return Err(Error::Cancelled.into());
        }
        Ok(Context::check_deadline_at(self.deadline)?)
    }

    #[inline]
    pub(crate) fn step(&mut self) -> Result<()> {
        self.unchecked_steps += 1;
        if self.unchecked_steps < STEPS_BETWEEN_STOP_CHECKS {
            return Ok(());
        }
        self.unchecked_steps = 0;
        self.check()
    }
}

/// The fonts and the interned run styles of one layout.
pub(crate) struct Typeset {
    pub(super) fonts: Fonts,
    pub(super) styles: Vec<RunStyle>,
    pub(super) index: Vec<([u64; 22], u16)>,
    pub(super) word_breaks: hyphen::WordBreaks,
    pub(crate) scratch: knuth_plass::Scratch,
    pub(super) space: Option<(StyleId, f64)>,
    pub(crate) vertical: bool,
    pub(crate) stop: StopSignal,
}

impl Typeset {
    pub(crate) fn new(fonts: Fonts) -> Self {
        Self {
            fonts,
            styles: Vec::new(),
            index: Vec::new(),
            word_breaks: hyphen::WordBreaks::default(),
            scratch: knuth_plass::Scratch::default(),
            space: None,
            vertical: false,
            stop: StopSignal::default(),
        }
    }

    pub(crate) fn intern(&mut self, style: &RunStyle) -> Result<StyleId> {
        let link = match style.link {
            Some(link) => {
                Some(u32::try_from(link).map_err(|_| pdf_err("The document has too many links."))?)
            }
            None => None,
        };
        let key = style.key();
        let index = match self.index.binary_search_by_key(&key, |&(k, _)| k) {
            Ok(i) => self.index[i].1,
            Err(i) => {
                let index = u16::try_from(self.styles.len())
                    .map_err(|_| pdf_err(cold_tables::text(cold_tables::TEXT_STYLES_LIMIT)))?;
                self.fonts.prepare_stack(style.font())?;
                self.styles.push(RunStyle {
                    link: None,
                    ..*style
                });
                self.index.insert_at(i, (key, index));
                index
            }
        };
        Ok(StyleId { index, link })
    }

    pub(crate) fn style_with_link(&self, id: StyleId) -> RunStyle {
        RunStyle {
            link: id.link(),
            ..*self.style(id)
        }
    }

    #[inline(never)]
    pub(crate) fn style(&self, id: StyleId) -> &RunStyle {
        self.styles.at(id.index())
    }

    #[inline(never)]
    pub(crate) fn measure(&mut self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(id.index()) else {
            return 0.0;
        };
        self.fonts.measure(text, style.font()) * style.font_size()
    }

    pub(crate) fn space_width(&mut self, id: StyleId) -> f64 {
        if let Some((style, width)) = self.space
            && style == id
        {
            return width;
        }
        let width = self.measure(" ", id);
        self.space = Some((id, width));
        width
    }

    #[inline(never)]
    pub(crate) fn measure_prefer_cjk(&mut self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(id.index()) else {
            return 0.0;
        };
        self.fonts.measure_prefer_cjk(text, style.font()) * style.font_size()
    }

    #[inline(never)]
    pub(crate) fn measure_uncached(&self, text: &str, id: StyleId) -> f64 {
        let Some(style) = self.styles.get(id.index()) else {
            return 0.0;
        };
        let (font, size) = (style.font(), style.font_size());
        self.fonts.extent(text, font).width * size
    }

    pub(super) fn wrap(
        &mut self,
        pieces: &[Piece],
        config: BreakConfig,
        base_dir: Direction,
    ) -> Result<Vec<Line>> {
        let align = config.align.resolve(base_dir);
        let config = BreakConfig {
            align,
            hyphens: if align == Align::Center {
                Hyphens::None
            } else {
                config.hyphens
            },
            protrusion: config.protrusion && base_dir != Direction::Rtl,
            ..config
        };
        let mut lines = knuth_plass::break_paragraph(pieces, config, self)?;
        for line in &mut lines {
            line.base_dir = base_dir;
        }
        Ok(lines)
    }

    pub(super) fn forget_styles(&mut self, known: usize) -> Vec<RunStyle> {
        if self.styles.len() <= known {
            return Vec::new();
        }
        self.index.retain(|(_, index)| usize::from(*index) < known);
        self.space = None;
        self.styles.split_off(known)
    }

    pub(super) fn fork_for_measuring(&self) -> Self {
        Self {
            fonts: self.fonts.fork_for_measuring(),
            styles: self.styles.clone(),
            index: self.index.clone(),
            word_breaks: self.word_breaks.clone(),
            scratch: knuth_plass::Scratch::default(),
            space: None,
            vertical: self.vertical,
            stop: self.stop.clone(),
        }
    }

    pub(crate) fn word_breaks(&mut self, word: &str, lang: HyphenLang, breaks: &mut Vec<usize>) {
        self.word_breaks.find(word, lang, breaks);
    }

    pub(crate) fn fonts_mut(&mut self) -> &mut Fonts {
        &mut self.fonts
    }
}

/// One Unicode ballot box drawn natively as PDF vector graphics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Checkbox {
    /// U+2610 BALLOT BOX `☐`.
    Unchecked,
    /// U+2611 BALLOT BOX WITH CHECK `☑`.
    Checked,
    /// U+2612 BALLOT BOX WITH X `☒`.
    Crossed,
}

impl Checkbox {
    pub(super) fn from_char(c: char) -> Option<Self> {
        match c {
            '\u{2610}' => Some(Checkbox::Unchecked),
            '\u{2611}' => Some(Checkbox::Checked),
            '\u{2612}' => Some(Checkbox::Crossed),
            _ => None,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Checkbox::Unchecked => "\u{2610}",
            Checkbox::Checked => "\u{2611}",
            Checkbox::Crossed => "\u{2612}",
        }
    }

    /// The side length of the stroked square box for font size `size`.
    pub(super) fn box_size(size: f64) -> f64 {
        size * 0.72
    }

    /// The horizontal advance width of an inline checkbox for font size `size`.
    pub(crate) fn advance(size: f64) -> f64 {
        size * 0.86
    }
}

#[derive(Clone, Debug)]
pub(crate) struct RubyPiece {
    pub(crate) base: String,
    pub(crate) annotation: String,
    pub(crate) style: StyleId,
    pub(crate) base_width: f64,
    pub(crate) ruby_width: f64,
    pub(crate) width: f64,
    pub(crate) ruby_size: f64,
    /// The baseline of the annotation above the baseline of the base.
    pub(crate) rise: f64,
    /// The part of the annotation that is not in the box of a line, in points.
    pub(crate) room: f64,
    /// JLReq §3.3.3 overhang into preceding kana/punctuation (points, `<= 0.5 * ruby_size`).
    pub(crate) left_overhang: f64,
    /// JLReq §3.3.3 overhang into following kana/punctuation (points, `<= 0.5 * ruby_size`).
    pub(crate) right_overhang: f64,
    pub(crate) cell: bool,
}

pub(crate) enum Piece {
    Text(String, StyleId),
    Space(StyleId),
    /// A line break opportunity without a space.
    Soft,
    Break,
    Anchor(String),
    Image(Box<ImagePiece>),
    Math(MathPiece),
    Checkbox(Checkbox, StyleId),
    Ruby(Box<RubyPiece>),
    /// The page number at the end of a table of contents entry. A `leader()`
    /// fills the gap from the label to this piece, and the piece sits at the
    /// right edge of its line.
    TocPage(String, StyleId, LeaderKind),
}

/// The alternate text of an image.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ImageAlt {
    /// The text of the image. An empty text is missing alternate text.
    Text(String),
    /// The image is decoration, so the PDF draws it as artifact content.
    Decorative,
}

/// An image in a text flow, at the size that its attributes ask for.
pub(crate) struct ImagePiece {
    pub(crate) image: ImageView,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) alt: ImageAlt,
    pub(crate) style: StyleId,
    /// The font size of the text around the image.
    pub(crate) size: f64,
    pub(crate) align: Option<VerticalAlign>,
    /// The baseline that the image states for itself, in points above its
    /// bottom edge at `height`. An SVG image carries one when its root
    /// element sets `vertical-align`.
    pub(crate) baseline: Option<f64>,
}

impl ImagePiece {
    pub(crate) fn at_height(&self, height: f64) -> SegImage {
        SegImage {
            image: self.image,
            height,
            alt: self.alt.clone(),
            align: self.align,
            baseline: self
                .baseline
                .map(|baseline| baseline * height / self.height.max(0.01)),
        }
    }

    pub(crate) fn inline_cap(&self) -> f64 {
        if self.align.is_some() || self.baseline.is_some() {
            f64::INFINITY
        } else {
            self.size * INLINE_IMAGE_CAP
        }
    }
}

pub(super) const INLINE_IMAGE_CAP: f64 = 1.15;

pub(super) const FONT_ASCENT: f64 = 0.78;

pub(super) const FONT_DESCENT: f64 = 0.22;

pub(super) const IMAGE_BASELINE_DROP: f64 = 0.2;

pub(super) const HALF_X_HEIGHT: f64 = 0.25;

impl SegImage {
    pub(super) fn edges(&self, base: f64, line_height: f64) -> (f64, f64) {
        let half_leading = (line_height - base) / 2.0;
        let height = self.height;
        let align = self.align.unwrap_or(VerticalAlign::Baseline);
        let bottom = match align {
            VerticalAlign::Baseline => match self.baseline {
                Some(baseline) => -baseline,
                None => -IMAGE_BASELINE_DROP * base,
            },
            VerticalAlign::Middle => HALF_X_HEIGHT * base - height / 2.0,
            VerticalAlign::Top => half_leading + FONT_ASCENT * base - height,
            VerticalAlign::TextTop => FONT_ASCENT * base - height,
            VerticalAlign::Bottom => -half_leading - FONT_DESCENT * base,
            VerticalAlign::TextBottom => -FONT_DESCENT * base,
            VerticalAlign::Length(_) | VerticalAlign::Em(_) | VerticalAlign::LineHeight(_) => {
                -IMAGE_BASELINE_DROP * base + align.shift(base, line_height)
            }
        };
        (bottom, bottom + height)
    }
}

/// A laid-out formula in a text flow, in points.
#[derive(Clone, Copy)]
pub(crate) struct MathPiece {
    pub(crate) index: usize,
    pub(crate) width: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    pub(crate) display: bool,
    pub(crate) style: StyleId,
}

/// A formula of the document.
pub(super) struct Formula {
    pub(super) list: math::MathList,
    pub(super) tex: String,
    pub(super) display: bool,
}

#[derive(Clone)]
pub(crate) struct SegImage {
    pub(crate) image: ImageView,
    pub(crate) height: f64,
    pub(crate) alt: ImageAlt,
    pub(crate) align: Option<VerticalAlign>,
    /// The baseline that the image states for itself, in points above its
    /// bottom edge.
    pub(crate) baseline: Option<f64>,
}

/// A box in a line instead of text.
#[derive(Clone)]
pub(crate) enum SegBox {
    Image(Box<SegImage>),
    Math(MathPiece),
    Checkbox(Checkbox),
    Ruby(Box<RubyPiece>),
}

#[derive(Clone)]
pub(crate) struct Seg {
    pub(crate) text: Text,
    pub(crate) style: StyleId,
    pub(crate) width: f64,
    /// Natural font advance width in points (equals `width` unless leading or
    /// trailing blank side-bearing of a fullwidth CJK punctuation glyph was trimmed).
    pub(crate) raw_width: f64,
    /// Visual x-origin offset in points (negative when leading punctuation
    /// side-bearing is trimmed).
    pub(crate) lead_shift: f64,
    /// Extra horizontal advance added after this segment (e.g. justified glue).
    pub(crate) extra_advance: f64,
    /// Whether bounded horizontal glyph scaling (`Tz`) applies to this segment.
    pub(crate) expandable: bool,
    pub(crate) boxed: Option<SegBox>,
    /// `true` when this segment is a discretionary line-break hyphen that draws
    /// `-` visually while mapping to `U+00AD` via `/ActualText` (ISO 32000-1
    /// §14.8.2.2.3).
    pub(crate) discretionary_hyphen: bool,
    /// `true` for CJK atoms in a CJK paragraph so shared marks (`——`, `……`,
    /// `“”`, `‘’`, `·`) resolve from the CJK fallback face before Latin faces.
    pub(crate) prefer_cjk_font: bool,
}

impl Seg {
    pub(crate) fn text(text: Text, style: StyleId, ts: &mut Typeset) -> Self {
        let expandable = !ts.style(style).mono;
        let width = ts.measure(&text, style);
        Seg {
            width,
            raw_width: width,
            lead_shift: 0.0,
            text,
            style,
            extra_advance: 0.0,
            expandable,
            boxed: None,
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        }
    }

    pub(crate) fn discretionary_hyphen(style: StyleId, ts: &mut Typeset) -> Self {
        let expandable = !ts.style(style).mono;
        let width = ts.measure("-", style);
        Seg {
            width,
            raw_width: width,
            lead_shift: 0.0,
            text: "-".into(),
            style,
            extra_advance: 0.0,
            expandable,
            boxed: None,
            discretionary_hyphen: true,
            prefer_cjk_font: false,
        }
    }

    /// Builds the fill of a table of contents leader. Dots repeat while their
    /// natural width stays within `target`.
    pub(super) fn leader(kind: LeaderKind, style: StyleId, target: f64, ts: &mut Typeset) -> Self {
        let text = match kind {
            LeaderKind::Dots => {
                let dot = ts.measure(".", style);
                let count = if dot > 0.0 {
                    ((target / dot).floor() as usize).max(1)
                } else {
                    1
                };
                ".".repeat(count).into()
            }
            LeaderKind::Space => " ".into(),
        };
        let mut seg = Seg::text(text, style, ts);
        seg.expandable = false;
        seg
    }

    pub(crate) fn checkbox(kind: Checkbox, style: StyleId, ts: &Typeset) -> Self {
        let size = ts.style(style).font_size();
        Self::boxed(SegBox::Checkbox(kind), style, Checkbox::advance(size))
    }

    pub(crate) fn ruby(ruby: &RubyPiece, width: f64) -> Self {
        Seg {
            text: ruby.base.as_str().into(),
            ..Self::boxed(SegBox::Ruby(Box::new(ruby.clone())), ruby.style, width)
        }
    }

    pub(crate) fn boxed(boxed: SegBox, style: StyleId, width: f64) -> Self {
        Seg {
            text: Text::default(),
            style,
            width,
            raw_width: width,
            lead_shift: 0.0,
            extra_advance: 0.0,
            expandable: false,
            boxed: Some(boxed),
            discretionary_hyphen: false,
            prefer_cjk_font: false,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Line {
    pub(crate) segs: Vec<Seg>,
    pub(crate) width: f64,
    pub(crate) anchors: Vec<String>,
    /// Left optical margin protrusion shift (in points, >= 0).
    pub(crate) left_protrusion: f64,
    /// First-line indentation in points (`text-indent`, >= 0).
    pub(crate) indent: f64,
    /// PDF horizontal text scaling percentage (`Tz`), 100.0 when unscaled.
    pub(crate) tz: f64,
    /// `true` when spaces or CJK glues were justified across the full line width.
    pub(crate) justified: bool,
    /// `true` when CJK autospace, punctuation trimming, or CJK justification
    /// adjustments are present on this line.
    pub(crate) has_cjk_spacing: bool,
    /// `true` when this line ended at an explicit `Piece::Break`.
    pub(crate) hard_break_after: bool,
    /// `true` when this line wrapped at a non-space break (discretionary hyphen,
    /// explicit hyphen, soft break, or character break).
    pub(crate) join_without_space: bool,
    /// Paragraph-level base direction (UAX #9 P2/P3 or explicit `dir`).
    pub(crate) base_dir: Direction,
    pub(super) known_ltr: bool,
    pub(super) written: Vec<WrittenRun>,
}

impl Default for Line {
    #[inline(never)]
    fn default() -> Self {
        Self {
            segs: Vec::new(),
            width: 0.0,
            anchors: Vec::new(),
            left_protrusion: 0.0,
            indent: 0.0,
            tz: 100.0,
            justified: false,
            has_cjk_spacing: false,
            hard_break_after: false,
            join_without_space: false,
            base_dir: Direction::Ltr,
            known_ltr: false,
            written: Vec::new(),
        }
    }
}

impl Line {
    pub(crate) fn push(&mut self, seg: Seg) {
        self.width += seg.width + seg.extra_advance;
        if let Some(last) = self.segs.last_mut()
            && last.style == seg.style
            && last.boxed.is_none()
            && seg.boxed.is_none()
            && !last.discretionary_hyphen
            && !seg.discretionary_hyphen
            && last.extra_advance == 0.0
            && seg.extra_advance == 0.0
            && last.lead_shift == 0.0
            && seg.lead_shift == 0.0
            && (last.raw_width - last.width).abs() < 1e-6
            && (seg.raw_width - seg.width).abs() < 1e-6
            && last.expandable == seg.expandable
            && last.prefer_cjk_font == seg.prefer_cjk_font
        {
            last.text.push_str(&seg.text);
            last.width += seg.width;
            last.raw_width += seg.raw_width;
            return;
        }
        self.segs.push(seg);
    }

    pub(super) fn needs_bidi(&self) -> bool {
        self.base_dir == Direction::Rtl
            || !self.known_ltr && self.segs.iter().any(|seg| has_rtl(&seg.text))
    }

    pub(super) fn has_upright_text(&self) -> bool {
        (self.segs.iter())
            .flat_map(|seg| seg.text.chars())
            .any(|c| orientation(c) != Orientation::Sideways)
    }

    /// Returns the display formula of a line that holds only one.
    pub(super) fn display(&self) -> bool {
        matches!(&self.segs[..], [Seg { boxed: Some(SegBox::Math(piece)), .. }] if piece.display)
    }

    /// Returns the extra vertical height above and below the normal line box
    /// needed for inline/display math, ruby annotations, and emphasis marks.
    ///
    /// Per JLReq §3.3.1 & §3.3.9, ruby and emphasis marks occupy the existing
    /// inter-line gap without altering baseline-to-baseline line pitch whenever
    /// `lh` leaves enough clearance; extra room is added only when `lh` is too
    /// tight to hold the annotation without touching an adjacent line.
    pub(super) fn line_vertical_extra(&self, base: f64, lh: f64, ts: &Typeset) -> (f64, f64) {
        self.line_vertical_extra_after(None, base, lh, ts)
    }

    #[inline(never)]
    pub(super) fn vertical_extra_at(
        lines: &[Line],
        idx: usize,
        vertical: bool,
        base: f64,
        lh: f64,
        ts: &Typeset,
    ) -> (f64, f64) {
        let Some(cur) = lines.get(idx) else {
            return (0.0, 0.0);
        };
        let prev = (!vertical)
            .then(|| idx.checked_sub(1).and_then(|i| lines.get(i)))
            .flatten();
        cur.line_vertical_extra_after(prev, base, lh, ts)
    }

    #[inline(never)]
    pub(super) fn line_vertical_extra_after(
        &self,
        prev: Option<&Line>,
        base: f64,
        lh: f64,
        ts: &Typeset,
    ) -> (f64, f64) {
        let mut extra = self.inline_box_extra(base, lh);
        let interline_gap = (lh - base * 0.98).max(0.0);
        let mut prev_desc = None;
        for seg in &self.segs {
            if let Some(SegBox::Ruby(ruby)) = &seg.boxed {
                let desc = *prev_desc
                    .get_or_insert_with(|| prev.map_or(0.0, |line| line.ink_descent(base, ts)));
                let avail = (lh - desc).max(0.0);
                extra.0 = extra.0.max((ruby.room - avail).max(0.0));
            }
            if let Some(em) = ts.style(seg.style).emphasis {
                let room = em.room() * ts.style(seg.style).font_size() - interline_gap;
                match em.position {
                    EmphasisPosition::Over => extra.0 = extra.0.max(room),
                    EmphasisPosition::Under => extra.1 = extra.1.max(room),
                }
            }
        }
        extra
    }

    #[inline(never)]
    pub(super) fn ink_descent(&self, base: f64, ts: &Typeset) -> f64 {
        let mut desc = 0.0f64;
        for seg in &self.segs {
            let style = ts.style(seg.style);
            let size = style.font_size();
            let text = match &seg.boxed {
                Some(SegBox::Math(piece)) => {
                    desc = desc.max(piece.descent);
                    continue;
                }
                Some(SegBox::Ruby(ruby)) => ruby.base.as_str(),
                None => seg.text.as_str(),
                Some(SegBox::Image(_)) | Some(SegBox::Checkbox(_)) => continue,
            };
            if text.trim().is_empty() {
                continue;
            }
            let d = ts
                .fonts
                .ink_bounds(text, style.font(), seg.prefer_cjk_font)
                .map_or_else(|| fallback_ink_descent(text), |(_, d)| d.max(0.0));
            desc = desc.max(d * size - style.rise * style.size);
        }
        desc.max(0.0).min(base * 2.0)
    }
}

#[inline(never)]
pub(super) fn fallback_ink_descent(text: &str) -> f64 {
    let mut desc = 0.04f64;
    for &b in text.as_bytes() {
        if matches!(
            b,
            b'g' | b'j' | b'p' | b'q' | b'y' | b'Q' | b',' | b';' | b'_'
        ) {
            return 0.24;
        }
        if b >= 0x80 {
            desc = 0.10;
        }
    }
    desc
}

impl Line {
    pub(super) fn inline_box_extra(&self, base: f64, line_height: f64) -> (f64, f64) {
        let mut extra = (0.0f64, 0.0f64);
        let mut is_display = false;
        for seg in &self.segs {
            match &seg.boxed {
                Some(SegBox::Math(piece)) => {
                    extra.0 = extra.0.max(piece.ascent - 0.9 * base);
                    extra.1 = extra.1.max(piece.descent - 0.3 * base);
                    if piece.display {
                        is_display = true;
                    }
                }
                Some(SegBox::Image(piece)) => {
                    let half_leading = (line_height - base) / 2.0;
                    let (bottom, top) = piece.edges(base, line_height);
                    extra.0 = extra.0.max(top - half_leading - FONT_ASCENT * base);
                    extra.1 = extra.1.max(-bottom - half_leading - FONT_DESCENT * base);
                }
                _ => {}
            }
        }
        if is_display {
            extra.0 = extra.0.max(0.0) + 0.45 * base;
            extra.1 = extra.1.max(0.0) + 0.65 * base;
        }
        extra
    }
}

/// The alignment of the lines of a block.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    /// The start edge of the base direction.
    Start,
    /// The end edge of the base direction.
    End,
    /// The left edge.
    Left,
    /// The center.
    Center,
    /// The right edge.
    Right,
    /// Both edges. The last line has the alignment `Start`.
    Justify,
}

impl Align {
    pub(crate) fn parse(value: &str) -> Option<Self> {
        weavon_ast::match_name! { value.trim().to_ascii_lowercase().as_str(),
            "start" => Some(Align::Start),
            "end" => Some(Align::End),
            "left" => Some(Align::Left),
            "center" | "centre" => Some(Align::Center),
            "right" => Some(Align::Right),
            "justify" | "justified" => Some(Align::Justify),
            _ => None,
        }
    }

    pub(crate) fn resolve(self, dir: Direction) -> Self {
        match (self, dir) {
            (Align::Start, Direction::Ltr) | (Align::End, Direction::Rtl) => Align::Left,
            (Align::Start, Direction::Rtl) | (Align::End, Direction::Ltr) => Align::Right,
            (other, _) => other,
        }
    }

    pub(super) fn from_alignment(alignment: &Alignment) -> Self {
        match alignment {
            Alignment::AlignRight => Align::Right,
            Alignment::AlignCenter => Align::Center,
            Alignment::AlignLeft => Align::Left,
            Alignment::AlignDefault => Align::Start,
        }
    }
}
