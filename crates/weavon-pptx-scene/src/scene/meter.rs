//! The memory of a scene.
//!
//! A small file can make a large scene, because many shapes and runs can
//! inherit one long value. Each copy counts.

use std::cell::Cell;
use std::mem::{size_of, size_of_val};

use super::{Fill, Fonts, Paragraph, Run};
use crate::color::ColorSource;
use crate::source::{
    Bullet, BulletPart, CustomGeometry, CustomStep, Geometry, ParaSource, Preset, RunSource,
};

/// The weight of a colour transform and of a guide formula in bytes. They take
/// more time than a copy of their memory.
const WORK: usize = 128;

pub(super) struct Meter {
    used: Cell<u64>,
    max: u64,
}

impl Meter {
    pub(super) const fn new(max: u64) -> Self {
        Self {
            used: Cell::new(0),
            max,
        }
    }

    pub(super) fn add(&self, bytes: usize) {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.used.set(self.used.get().saturating_add(bytes));
    }

    pub(super) const fn is_over(&self) -> bool {
        self.used.get() > self.max
    }
}

fn text(text: Option<&String>) -> usize {
    text.map_or(0, String::len)
}

pub(super) fn color(source: &ColorSource) -> usize {
    source.transforms.len() * WORK
}

pub(super) fn fonts(fonts: &Fonts) -> usize {
    text(fonts.latin.as_ref()) + text(fonts.east_asian.as_ref()) + text(fonts.complex.as_ref())
}

pub(super) fn run(source: &RunSource) -> usize {
    let link = match &source.link {
        Some(super::Link::Url(url)) => url.len(),
        Some(super::Link::Slide(_)) | None => 0,
    };
    size_of::<Run>()
        + fonts(&source.fonts)
        + text(source.language.as_ref())
        + link
        + source.color.as_ref().map_or(0, color)
        + source.highlight.as_ref().map_or(0, color)
}

pub(super) fn paragraph(source: &ParaSource) -> usize {
    let bullet = match &source.bullet {
        Some(Bullet::Char(text)) => text.len(),
        Some(Bullet::None | Bullet::Number { .. }) | None => 0,
    };
    let bullet_color = match &source.bullet_color {
        Some(BulletPart::Own(own)) => color(own),
        Some(BulletPart::OfText) | None => 0,
    };
    let bullet_font = match &source.bullet_font {
        Some(BulletPart::Own(name)) => name.len(),
        Some(BulletPart::OfText) | None => 0,
    };
    let tabs = source.tabs.as_ref();
    size_of::<Paragraph>()
        + run(&source.run)
        + tabs.map_or(0, |tabs| size_of_val(tabs.as_slice()))
        + bullet
        + bullet_color
        + bullet_font
}

pub(super) fn fill(source: &Fill) -> usize {
    match source {
        Fill::Gradient { stops, .. } => size_of_val(stops.as_slice()),
        Fill::Image(image) => image.src.len(),
        Fill::Solid(_) | Fill::Pattern { .. } => 0,
    }
}

pub(super) fn geometry(source: &Geometry) -> usize {
    match source {
        Geometry::Preset(Preset { name, adjust }) => {
            let names: usize = adjust.iter().map(|(name, _)| name.len()).sum();
            name.len() + size_of_val(adjust.as_slice()) + names
        }
        Geometry::Custom(custom) => custom_geometry(custom),
    }
}

fn custom_geometry(source: &CustomGeometry) -> usize {
    let guides = source.guides.iter();
    let guides: usize = guides.map(|own| own.name.len() + own.formula.len()).sum();
    let steps = source.paths.iter().flat_map(|path| &path.steps);
    let steps: usize = steps.map(step).sum();
    source.guides.len() * WORK + guides + size_of_val(source.paths.as_slice()) + steps
}

fn step(source: &CustomStep) -> usize {
    let points = |points: &[[String; 2]]| points.iter().flatten().map(String::len).sum();
    let texts = match source {
        CustomStep::Move(to) | CustomStep::Line(to) => points(std::slice::from_ref(to)),
        CustomStep::Quad(own) => points(own),
        CustomStep::Cubic(own) => points(own),
        CustomStep::Arc {
            rx,
            ry,
            start,
            sweep,
        } => rx.len() + ry.len() + start.len() + sweep.len(),
        CustomStep::Close => 0,
    };
    size_of::<CustomStep>() + texts
}
