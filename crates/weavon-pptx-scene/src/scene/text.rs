//! Paragraphs and runs with their inherited formats.

use super::paint::Painter;
use super::{Fonts, Label, Paragraph, Run, RunFormat, RunKind, TextFrame, meter};
use crate::color::ThemeColor;
use crate::geometry::Emu;
use crate::inherit::TextCascade;
use crate::numbering::NumberStyle;
use crate::source::{
    self, Bullet, BulletPart, BulletSize, FieldKind, FrameSource, ParaSource, RunSource, Sides,
    Spacing, Underline,
};
use crate::units::Percent;

/// The inner margins of a text with no margins of its own: 0.1 in at the left
/// and the right side, and 0.05 in at the top and the bottom.
const DEFAULT_INSETS: Sides<Emu> = Sides {
    left: Emu::saturating(91_440),
    top: Emu::saturating(45_720),
    right: Emu::saturating(91_440),
    bottom: Emu::saturating(45_720),
};

pub(super) fn insets(own: Sides<Option<Emu>>) -> Sides<Emu> {
    let side = |own: Option<Emu>, default: Emu| own.unwrap_or(default).max(Emu::ZERO);
    Sides {
        left: side(own.left, DEFAULT_INSETS.left),
        top: side(own.top, DEFAULT_INSETS.top),
        right: side(own.right, DEFAULT_INSETS.right),
        bottom: side(own.bottom, DEFAULT_INSETS.bottom),
    }
}

pub(super) fn frame(source: &FrameSource) -> TextFrame {
    TextFrame {
        insets: insets(source.insets),
        anchor: source.anchor.unwrap_or_default(),
        centered: source.centered.unwrap_or_default(),
        wrap: source.wrap.unwrap_or(true),
        direction: source.direction.unwrap_or_default(),
        columns: source.columns.unwrap_or(1).clamp(1, 16),
        column_gap: source.column_gap.unwrap_or_default().max(Emu::ZERO),
        autofit: source.autofit.unwrap_or_default().normalized(),
    }
}

/// Resolves the texts of one slide, layout or master.
#[derive(Clone, Copy)]
pub(super) struct Writer<'a> {
    pub(super) painter: Painter<'a>,
    /// The number of the slide. A layout and a master have none.
    pub(super) slide_number: Option<u32>,
}

fn spacing(value: Spacing) -> Spacing {
    match value {
        Spacing::Percent(part) => {
            Spacing::Percent(part.clamp(Percent::ZERO, Percent::new(13_200_000)))
        }
        Spacing::Points(points) => Spacing::Points(points.min(158_400)),
    }
}

impl Writer<'_> {
    #[inline(never)]
    pub(super) fn paragraphs(
        &self,
        source: &[source::Paragraph],
        cascade: &TextCascade<'_>,
    ) -> Vec<Paragraph> {
        let meter = self.painter.meter;
        meter.add(meter::run(cascade.middle()));
        let mut numbers = Numbers::default();
        source
            .iter()
            .take_while(|_| !meter.is_over())
            .map(|paragraph| self.paragraph(paragraph, cascade, &mut numbers))
            .collect()
    }

    #[inline(never)]
    fn paragraph(
        &self,
        source: &source::Paragraph,
        cascade: &TextCascade<'_>,
        numbers: &mut Numbers,
    ) -> Paragraph {
        let level = source.level.min(8);
        let format = cascade.complete(&source.format, level);
        let meter = self.painter.meter;
        meter.add(meter::paragraph(&format));
        let runs: Vec<Run> = source
            .runs
            .iter()
            .take_while(|_| !meter.is_over())
            .map(|run| Run {
                kind: self.kind(&run.kind),
                format: self.run(&format.run, &run.format),
            })
            .collect();
        let mark = self.run(&format.run, &source.end);
        let has_text = runs.iter().any(|run| match &run.kind {
            RunKind::Text(text) | RunKind::Field { text, .. } => !text.is_empty(),
            RunKind::LineBreak => false,
        });
        let label = has_text
            .then(|| {
                let first = runs.first().map_or(&mark, |run| &run.format);
                self.label(&format, first, numbers.next(level, format.bullet.as_ref())?)
            })
            .flatten();
        let mut tabs = Vec::new();
        for tab in format.tabs.unwrap_or_default() {
            let pos = tabs.partition_point(|other: &crate::source::Tab| other.at <= tab.at);
            tabs.insert(pos, tab);
        }
        Paragraph {
            level,
            margin_left: format.margin_left.unwrap_or_default(),
            margin_right: format.margin_right.unwrap_or_default(),
            indent: format.indent.unwrap_or_default(),
            align: format.align.unwrap_or_default(),
            rtl: format.rtl.unwrap_or_default(),
            line: format
                .line
                .map(spacing)
                .unwrap_or(Spacing::Percent(Percent::FULL)),
            before: format.before.map(spacing).unwrap_or(Spacing::Points(0)),
            after: format.after.map(spacing).unwrap_or(Spacing::Points(0)),
            tabs,
            label,
            runs,
            mark,
        }
    }

    fn kind(&self, source: &RunKind) -> RunKind {
        if let RunKind::Text(text) | RunKind::Field { text, .. } = source {
            self.painter.meter.add(text.len());
        }
        match (source, self.slide_number) {
            (
                RunKind::Field {
                    kind: FieldKind::SlideNumber,
                    ..
                },
                Some(number),
            ) => RunKind::Field {
                kind: FieldKind::SlideNumber,
                text: number.to_string(),
            },
            _ => source.clone(),
        }
    }

    #[inline(never)]
    fn run(&self, inherited: &RunSource, own: &RunSource) -> RunFormat {
        let mut source = own.clone();
        source.inherit(inherited);
        self.painter.meter.add(meter::run(&source));
        let palette = &self.painter.palette;
        let paint = if source.link.is_some() {
            palette.mapped(ThemeColor::Hyperlink).into()
        } else {
            source.color.as_ref().map_or_else(
                || palette.mapped(ThemeColor::Dark1).into(),
                |color| self.painter.paint(color),
            )
        };
        let underline = match source.underline.unwrap_or_default() {
            Underline::None if source.link.is_some() => Underline::Single,
            own => own,
        };
        let highlight = source.highlight.as_ref();
        RunFormat {
            size: source.size.unwrap_or_default(),
            bold: source.bold.unwrap_or_default(),
            italic: source.italic.unwrap_or_default(),
            underline,
            strike: source.strike.unwrap_or_default(),
            caps: source.caps.unwrap_or_default(),
            baseline: source.baseline.unwrap_or_default(),
            spacing: Emu::saturating(
                i64::from(source.spacing.unwrap_or_default()) * Emu::PER_POINT / 100,
            ),
            paint,
            highlight: highlight.map(|color| self.painter.paint(color)),
            fonts: Fonts {
                latin: self.font(source.fonts.latin),
                east_asian: self.font(source.fonts.east_asian),
                complex: self.font(source.fonts.complex),
            },
            link: source.link,
            language: source.language,
        }
    }

    /// The name of a font. A theme can have an empty name for a script class
    /// that it does not use.
    #[inline(never)]
    fn font(&self, name: Option<String>) -> Option<String> {
        let name = name?;
        let Some(reference) = name.strip_prefix('+') else {
            return Some(name).filter(|name| !name.is_empty());
        };
        let theme = self.painter.theme?;
        let (fonts, class) = match reference.split_once('-')? {
            ("mj", class) => (&theme.major, class),
            ("mn", class) => (&theme.minor, class),
            _ => return None,
        };
        let font = match class {
            "lt" => &fonts.latin,
            "ea" => &fonts.east_asian,
            "cs" => &fonts.complex,
            _ => &None,
        };
        let font = font.as_ref().filter(|name| !name.is_empty())?;
        self.painter.meter.add(font.len());
        (!self.painter.meter.is_over()).then(|| font.clone())
    }

    #[inline(never)]
    fn label(&self, format: &ParaSource, first: &RunFormat, item: Item) -> Option<Label> {
        let (text, number) = match item {
            Item::Char(text) => (text, None),
            Item::Number(style, value) => (style.label(value), Some((style, value))),
        };
        let paint = match &format.bullet_color {
            Some(BulletPart::Own(color)) => self.painter.paint(color),
            _ => first.paint,
        };
        let size = match &format.bullet_size {
            Some(BulletPart::Own(BulletSize::Percent(part))) => {
                first.size.scaled((*part).clamp(MIN_BULLET, MAX_BULLET))
            }
            Some(BulletPart::Own(BulletSize::Points(size))) => *size,
            _ => first.size,
        };
        let font = match &format.bullet_font {
            Some(BulletPart::Own(name)) => self.font(Some(name.clone())),
            _ => {
                self.painter
                    .meter
                    .add(first.fonts.latin.as_ref().map_or(0, String::len));
                first.fonts.latin.clone()
            }
        };
        if number.is_some() {
            self.painter.meter.add(text.len());
        }
        (!text.is_empty()).then_some(Label {
            text,
            number,
            paint,
            size,
            font,
        })
    }
}

/// The range of `a:buSzPct/@val`.
const MIN_BULLET: Percent = Percent::new(25_000);
const MAX_BULLET: Percent = Percent::new(400_000);

enum Item {
    Char(String),
    Number(NumberStyle, u32),
}

/// The last number of each level.
#[derive(Default)]
struct Numbers([Option<Count>; 9]);

#[derive(Clone, Copy)]
struct Count {
    style: NumberStyle,
    start: u32,
    value: u32,
}

impl Numbers {
    /// The label of the next paragraph with text. A deeper level starts again
    /// after a paragraph of this level, and a level starts again after a
    /// paragraph with a different kind of number.
    #[inline(never)]
    fn next(&mut self, level: u8, bullet: Option<&Bullet>) -> Option<Item> {
        let mut levels = self.0.iter_mut().skip(usize::from(level));
        let count = levels.next()?;
        levels.for_each(|deeper| *deeper = None);
        let last = count.take();
        match bullet? {
            Bullet::None => None,
            Bullet::Char(text) => Some(Item::Char(text.clone())),
            Bullet::Number { style, start } => {
                let start = (*start).clamp(1, NumberStyle::MAX);
                let value = match last {
                    Some(last) if last.style == *style && last.start == start => {
                        last.value.saturating_add(1)
                    }
                    _ => start,
                };
                *count = Some(Count {
                    style: *style,
                    start,
                    value,
                });
                Some(Item::Number(*style, value))
            }
        }
    }
}
