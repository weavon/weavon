//! Fills and lines with the colours and the styles of the theme.

use super::meter::{self, Meter};
use super::{Fill, Line};
use crate::color::{ColorRef, ColorSource, Paint, Palette, Rgb};
use crate::geometry::Emu;
use crate::source::{
    Cap, Dash, FillSource, GradientSource, Join, LineEnd, LineSource, StyleRef, Theme,
};

/// The width of a line with no `w`: 0.75 pt.
const DEFAULT_LINE: Emu = Emu::saturating(9525);

/// The first index of a background fill in a reference to the theme.
const FIRST_BACKGROUND: u32 = 1001;

/// Resolves the fills and the lines of one slide, layout or master.
#[derive(Clone, Copy)]
pub(super) struct Painter<'a> {
    pub(super) palette: Palette,
    pub(super) theme: Option<&'a Theme>,
    pub(super) meter: &'a Meter,
}

impl Painter<'_> {
    pub(super) fn paint(&self, color: &ColorSource) -> Paint {
        self.resolve(color, None)
    }

    fn resolve(&self, color: &ColorSource, placeholder: Option<Paint>) -> Paint {
        self.meter.add(meter::color(color));
        self.palette.resolve(color, placeholder)
    }

    pub(super) fn fill(&self, source: &FillSource, of_group: Option<&Fill>) -> Option<Fill> {
        self.fill_with(source, None, of_group)
    }

    #[inline(never)]
    fn fill_with(
        &self,
        source: &FillSource,
        placeholder: Option<Paint>,
        of_group: Option<&Fill>,
    ) -> Option<Fill> {
        let fill = match source {
            FillSource::None => None,
            FillSource::Solid(color) => Some(Fill::Solid(self.resolve(color, placeholder))),
            FillSource::Gradient(gradient) => self.gradient(gradient, placeholder),
            FillSource::Image(image) => Some(Fill::Image(image.clone())),
            FillSource::Group => of_group.cloned(),
            FillSource::Pattern {
                pattern,
                foreground,
                background,
            } => {
                let paint = |color: &Option<ColorSource>, default| {
                    color.as_ref().map_or_else(
                        || ColorRef::Rgb(default).into(),
                        |color| self.resolve(color, placeholder),
                    )
                };
                Some(Fill::Pattern {
                    pattern: *pattern,
                    foreground: paint(foreground, Rgb::BLACK),
                    background: paint(background, Rgb::WHITE),
                })
            }
        };
        self.meter.add(fill.as_ref().map_or(0, meter::fill));
        fill
    }

    #[inline(never)]
    fn gradient(&self, source: &GradientSource, placeholder: Option<Paint>) -> Option<Fill> {
        let mut stops: Vec<_> = Vec::with_capacity(source.stops.len());
        for (at, color) in &source.stops {
            let paint = self.resolve(color, placeholder);
            let pos = stops.partition_point(|&(other, _)| other <= *at);
            stops.insert(pos, (*at, paint));
        }
        match stops.as_slice() {
            [] => None,
            [(_, paint)] => Some(Fill::Solid(*paint)),
            _ => Some(Fill::Gradient {
                stops,
                path: source.path,
                upright: source.upright,
            }),
        }
    }

    /// The fill of a reference to a style of the theme. A reference to a style
    /// that the theme does not have gives its own colour.
    #[inline(never)]
    pub(super) fn styled_fill(&self, reference: &StyleRef) -> Option<Fill> {
        let index = match reference.index {
            0 | 1000 => return None,
            index => index,
        };
        let style = self.theme.and_then(|theme| {
            if index >= FIRST_BACKGROUND {
                nth(&theme.background_fills, index - FIRST_BACKGROUND)
            } else {
                nth(&theme.fills, index - 1)
            }
        });
        let color = reference.color.as_ref().map(|color| self.paint(color));
        match style {
            Some(style) => self.fill_with(style, color, None),
            None => color.map(Fill::Solid),
        }
    }

    /// The line of a reference to a style of the theme.
    #[inline(never)]
    pub(super) fn styled_line(&self, reference: &StyleRef) -> LineParts {
        let mut parts = LineParts::default();
        if reference.index == 0 {
            return parts;
        }
        let color = reference.color.as_ref().map(|color| self.paint(color));
        parts.paint = color;
        let style = self
            .theme
            .and_then(|theme| nth(&theme.lines, reference.index - 1));
        if let Some(style) = style {
            parts.apply_own(self, style, color);
        }
        parts
    }
}

fn nth<T>(list: &[T], index: u32) -> Option<&T> {
    list.get(usize::try_from(index).ok()?)
}

/// The attributes of a line, from the farthest style to the nearest.
#[derive(Clone, Copy, Default)]
pub(super) struct LineParts {
    width: Option<Emu>,
    paint: Option<Paint>,
    dash: Option<Dash>,
    cap: Option<Cap>,
    join: Option<Join>,
    head: Option<LineEnd>,
    tail: Option<LineEnd>,
}

impl LineParts {
    /// Replaces each attribute that `over` has. A reference to the theme
    /// replaces all of them.
    #[inline(never)]
    pub(super) fn apply(&mut self, painter: &Painter<'_>, over: &LineSource) {
        if let Some(reference) = &over.style {
            *self = painter.styled_line(reference);
        }
        self.apply_own(painter, over, None);
    }

    #[inline(never)]
    fn apply_own(&mut self, painter: &Painter<'_>, over: &LineSource, placeholder: Option<Paint>) {
        self.width = over.width.or(self.width);
        self.dash = over.dash.or(self.dash);
        self.cap = over.cap.or(self.cap);
        self.join = over.join.or(self.join);
        self.head = over.head.or(self.head);
        self.tail = over.tail.or(self.tail);
        if let Some(fill) = &over.fill {
            self.paint = match painter.fill_with(fill, placeholder, None) {
                Some(Fill::Solid(paint)) => Some(paint),
                Some(Fill::Gradient { stops, .. }) => stops.first().map(|(_, paint)| *paint),
                Some(Fill::Pattern { foreground, .. }) => Some(foreground),
                Some(Fill::Image(_)) | None => None,
            };
        }
    }

    /// The line, or `None` when no part gives it a colour.
    #[inline(never)]
    pub(super) fn finish(self) -> Option<Line> {
        let arrow = |end: Option<LineEnd>| end.filter(LineEnd::is_shown);
        Some(Line {
            width: self.width.unwrap_or(DEFAULT_LINE).max(Emu::ZERO),
            paint: self.paint?,
            dash: self.dash.unwrap_or_default(),
            cap: self.cap.unwrap_or_default(),
            join: self.join.unwrap_or_default(),
            head: arrow(self.head),
            tail: arrow(self.tail),
        })
    }
}
