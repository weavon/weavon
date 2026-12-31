#![no_std]
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]
extern crate alloc;

use alloc::string::String;
use weavon_base::xml::XmlError;
pub use weavon_base::{BoundedVec, BudgetError, Fuel};

pub mod chart;
pub mod color;
mod colors;
pub mod custom;
pub mod effects;
pub mod guides;
pub mod presets;
pub mod scene;
pub mod smartart;
pub mod transform;
pub mod units;
pub mod wrap_poly;
mod xml;
pub use chart::evaluate_chart_xml;
pub use color::{Color, ThemePalette};
pub use effects::{EffectKind, PaintItem};
pub use scene::*;
pub use smartart::evaluate_smartart;
pub use transform::evaluate_shape_xml;
pub use units::{Angle60k, Emu, Fixed16, Matrix2D, RectEmu};
pub use wrap_poly::wrap_polygon_21600;

pub const MAX_GUIDES: usize = 2048;
pub const MAX_PATH_COMMANDS: usize = 16384;
pub const MAX_SERIES_POINTS: usize = 4096;
pub const MAX_GROUP_DEPTH: usize = 32;

pub const fn default_fuel() -> Fuel {
    Fuel::new(134217728, 150000000, 64)
}

#[derive(Debug, PartialEq, Eq)]
pub enum DrawingError {
    Budget(BudgetError),
    Xml(XmlError),
    UnknownPreset(String),
    UndefinedGuide(String),
    InvalidGeometry(&'static str),
    InvalidChart(&'static str),
    NestingLimit,
    MissingPart(String),
}
impl From<BudgetError> for DrawingError {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<XmlError> for DrawingError {
    fn from(e: XmlError) -> Self {
        match e {
            XmlError::Budget(b) => Self::Budget(b),
            _ => Self::Xml(e),
        }
    }
}
pub(crate) type Result<T> = core::result::Result<T, DrawingError>;
pub trait PartLookup {
    fn resolve_part(
        &mut self,
        base_part: &str,
        rel_id: &str,
        fuel: &mut Fuel,
    ) -> Result<Option<(String, BoundedVec<u8>)>>;
}
pub trait LabelMeasurer {
    fn measure_text_emu(
        &mut self,
        text: &str,
        font_family: &str,
        size_hundredths_pt: i32,
        bold: bool,
        italic: bool,
        fuel: &mut Fuel,
    ) -> Result<(i64, i64)>;
}
fn nested<T>(fuel: &mut Fuel, f: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    fuel.enter()?;
    let value = f(fuel);
    fuel.leave()?;
    value
}
fn string(s: &str, f: &mut Fuel) -> Result<String> {
    f.step(s.len())?;
    f.reserve(s.len())?;
    Ok(String::from(s))
}
