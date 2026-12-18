use std::rc::Rc;

use crate::shield::color::Rgb;

use super::font::Font;
use super::geometry::{Area, IDENTITY, Matrix};
use super::space::{Base, Space};

#[derive(Debug, Clone)]
pub(super) struct Graphics {
    pub(super) ctm: Matrix,
    pub(super) fill: Option<Rgb>,
    pub(super) stroke: Option<Rgb>,
    pub(super) fill_space: Space,
    pub(super) stroke_space: Space,
    pub(super) fill_alpha: f64,
    pub(super) stroke_alpha: f64,
    pub(super) clip: Option<Area>,
    pub(super) font: Option<Rc<Font>>,
    pub(super) size: f64,
    pub(super) render: u8,
    pub(super) char_space: f64,
    pub(super) word_space: f64,
    pub(super) scale: f64,
    pub(super) leading: f64,
    pub(super) rise: f64,
}

impl Default for Graphics {
    fn default() -> Self {
        Graphics {
            ctm: IDENTITY,
            fill: Some(Rgb::new(0.0, 0.0, 0.0)),
            stroke: Some(Rgb::new(0.0, 0.0, 0.0)),
            fill_space: Space::Device(Base::Gray),
            stroke_space: Space::Device(Base::Gray),
            fill_alpha: 1.0,
            stroke_alpha: 1.0,
            clip: None,
            font: None,
            size: 0.0,
            render: 0,
            char_space: 0.0,
            word_space: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Paint {
    Color(Rgb),
    Unknown,
    Image { scan: bool },
}

impl Paint {
    pub(super) fn covers(self) -> bool {
        matches!(self, Paint::Color(_) | Paint::Image { .. })
    }
}
