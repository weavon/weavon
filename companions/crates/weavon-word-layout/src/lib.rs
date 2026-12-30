#![forbid(unsafe_code)]
#![no_std]
#![doc = include_str!("../README.md")]

extern crate alloc;
use alloc::{boxed::Box, string::String, vec::Vec};
use weavon_base::{
    BoundedBuf, BoundedVec, BudgetError, Fuel,
    hash::{Digest32, Sha256},
};
use weavon_flow::{
    SP_PER_PT, Sp, TextDirection, WordCompatVersion, WordReplayOutput, WordReplayProfile,
};
use weavon_office_layout_rules::CompatMode;
use weavon_office_metrics::{LayoutGrid, LineBox, TextStyle};
use weavon_opc_kernel::opc::Package;

mod anchors;
mod breaker;
mod compat;
mod emit_atoms;
mod emit_rfc13;
mod fields;
mod flow;
mod notes;
pub mod omml;
mod paint;
mod replay_driver;
mod sections;
mod shaping;
mod story;
mod style_cascade;
mod tables;
mod unicode;
mod xml;

pub use emit_atoms::{AtomKind, PageAtom};
pub use fields::{FieldResult, FieldState};
pub use shaping::SfntShaper;
pub use story::SkippedContent;

pub const fn default_fuel() -> Fuel {
    Fuel::new(1 << 30, 400_000_000, 96)
}
type Result<T> = core::result::Result<T, WordLayoutError>;

#[derive(Debug)]
pub enum WordLayoutError {
    Budget(BudgetError),
    Opc(weavon_opc_kernel::Error),
    Flow(weavon_flow::FlowError),
    Wire(weavon_flow::WireError),
    InvalidCompatMode(u32),
    MissingRequiredFont(String),
    TooManyPages { limit: u32 },
    UnsupportedFeature(&'static str),
    Invalid(&'static str),
}
impl From<BudgetError> for WordLayoutError {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<weavon_opc_kernel::Error> for WordLayoutError {
    fn from(e: weavon_opc_kernel::Error) -> Self {
        match e {
            weavon_opc_kernel::Error::Budget(b) => Self::Budget(b),
            _ => Self::Opc(e),
        }
    }
}
impl From<weavon_flow::FlowError> for WordLayoutError {
    fn from(e: weavon_flow::FlowError) -> Self {
        Self::Flow(e)
    }
}
impl From<weavon_flow::WireError> for WordLayoutError {
    fn from(e: weavon_flow::WireError) -> Self {
        Self::Wire(e)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ShapedGlyph {
    pub glyph_id: u16,
    pub cluster_byte: u32,
    pub x_advance_sp: Sp,
    pub x_offset_sp: Sp,
    pub y_offset_sp: Sp,
    pub is_breakable_space: bool,
    pub is_cjk_ideograph: bool,
}
pub trait Shaper {
    fn shape_segment(
        &mut self,
        text: &str,
        style: &TextStyle<'_>,
        dir: TextDirection,
        lang: Option<&str>,
        fuel: &mut Fuel,
    ) -> Result<BoundedVec<ShapedGlyph>>;
    fn line_box(
        &mut self,
        style: &TextStyle<'_>,
        compat: &weavon_office_metrics::Compat,
        grid_600dpi: bool,
        fuel: &mut Fuel,
    ) -> Result<LineBox>;
    fn font_metrics_digest(&self) -> Digest32;
    fn math_constants(&self, size: Sp) -> omml::MathConstants {
        omml::MathConstants::scaled(size)
    }
}
pub struct DrawingMeasure {
    pub width_sp: Sp,
    pub height_sp: Sp,
    pub wrap_polygon_21600: BoundedVec<(i64, i64)>,
    pub paint_digest: Digest32,
}
pub trait DrawingMlPort {
    fn measure_drawing(
        &mut self,
        part_path: &str,
        drawing_xml: &str,
        extent_emu: (i64, i64),
        fuel: &mut Fuel,
    ) -> Result<DrawingMeasure>;
}
#[derive(Clone, Copy, Debug)]
pub struct WordLayoutConfig {
    pub max_pages: u32,
    pub grid_600dpi: bool,
    pub strict_missing_fonts: bool,
    pub recompute_stale_fields: bool,
}
impl Default for WordLayoutConfig {
    fn default() -> Self {
        Self {
            max_pages: 25000,
            grid_600dpi: true,
            strict_missing_fonts: true,
            recompute_stale_fields: true,
        }
    }
}
impl WordLayoutConfig {
    fn grid(self) -> LayoutGrid {
        if self.grid_600dpi {
            LayoutGrid::Word600Dpi
        } else {
            LayoutGrid::Unquantized
        }
    }
}
#[derive(Debug)]
pub struct WordLayoutResult {
    pub profile: WordReplayProfile,
    pub replay: WordReplayOutput,
    pub rfc13_json: BoundedBuf,
    pub page_atoms_digest: Digest32,
    pub compat_version: WordCompatVersion,
    pub compat_mode: CompatMode,
    pub atoms: Vec<PageAtom>,
    pub fields: Vec<FieldResult>,
    /// The content that the layout leaves out. The freshness of the RFC 13 record is `exact`
    /// only when this list is empty.
    pub gaps: Vec<SkippedContent>,
}
fn reserve(f: &mut Fuel, n: usize, width: usize) -> Result<()> {
    f.reserve(n.checked_mul(width).ok_or(BudgetError::Overflow)?)?;
    Ok(())
}
fn nested<T>(fuel: &mut Fuel, op: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    fuel.enter()?;
    let value = op(fuel);
    fuel.leave()?;
    value
}
const PT: i64 = SP_PER_PT;
const MAX_LENGTH: i64 = 1 << 43;
fn tw(v: i64) -> i64 {
    weavon_office_layout_rules::units::Twips(v)
        .scale(PT, 20)
        .0
        .clamp(-MAX_LENGTH, MAX_LENGTH)
}
/// The points of a length in twips. Unlike `tw` this keeps the part of a scaled point.
fn exact_pts(v: weavon_office_layout_rules::units::Twips) -> f64 {
    (v.0 as f64 / 20.).clamp(-pts(MAX_LENGTH), pts(MAX_LENGTH))
}
fn as_tw(v: i64) -> weavon_office_layout_rules::units::Twips {
    weavon_office_layout_rules::units::Twips(v).scale(20, PT)
}
fn sp(p: f64) -> i64 {
    weavon_office_metrics::Sp::from_points(p)
        .0
        .clamp(-MAX_LENGTH, MAX_LENGTH)
}
fn pts(v: i64) -> f64 {
    weavon_office_metrics::Sp(v).points()
}
pub fn layout_docx(
    docx_bytes: &[u8],
    config: &WordLayoutConfig,
    shaper: &mut dyn Shaper,
    drawings: &mut dyn DrawingMlPort,
    fuel: &mut Fuel,
) -> Result<WordLayoutResult> {
    let start = fuel.steps_left();
    nested(fuel, |f| {
        f.step(docx_bytes.len())?;
        let package = Package::open(docx_bytes, &mut weavon_office_io::session(f))?;
        let stories = xml::Stories::new(&package, f)?;
        let parts = xml::Parts::parse(&stories, f)?;
        let compat = compat::Compatibility::read(parts.shared("settings"), f)?;
        let profile = compat.profile(shaper.font_metrics_digest(), f)?;
        let host = shaping::Host {
            shaper,
            compat,
            strict: config.strict_missing_fonts,
        };
        let body = parts.get(parts.main).child("body");
        let sections = sections::sections(body, f)?;
        let walker = story::Walker::new(&parts, host, drawings, sections, f)?;
        let rules = breaker::Rules {
            compat,
            default_tab: walker.styles.default_tab,
        };
        let (mut book, host) = walker.read(f)?;
        let headers = core::mem::take(&mut book.headers);
        let mut engine =
            replay_driver::Engine::new(&parts, (&book, headers), host, rules, *config, f)?;
        engine.run(f)?;
        let (mut replay, atoms, fields) = engine.finish(f)?;
        let page_atoms_digest = emit_atoms::digest(
            &replay,
            &atoms,
            profile.chooser().policy.font_metrics_digest_sha256,
            f,
        )?;
        let rfc13_json = emit_rfc13::encode(
            &replay,
            &profile,
            (Sha256::digest(docx_bytes), page_atoms_digest),
            book.gaps.is_empty(),
            f,
        )?;
        replay.steps_executed = start - f.steps_left();
        Ok(WordLayoutResult {
            compat_version: profile.chooser().policy.compat_version,
            compat_mode: compat.mode,
            profile,
            replay,
            rfc13_json,
            page_atoms_digest,
            atoms,
            fields,
            gaps: book.gaps,
        })
    })
}
