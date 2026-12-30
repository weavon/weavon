use super::*;
use weavon_office_metrics::{Run, RunFonts, RunFormat, SlotFormat, segments};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
        compat: &Compat,
        grid_600dpi: bool,
        fuel: &mut Fuel,
    ) -> Result<LineBox>;
    fn font_metrics_digest(&self) -> Digest32;
    fn glyph_ink(
        &mut self,
        _style: &TextStyle<'_>,
        _glyph: &ShapedGlyph,
        _fuel: &mut Fuel,
    ) -> Result<Option<BboxSp>> {
        Ok(None)
    }
}

use bidi::strong;
pub(crate) use grapheme::mark;
pub(crate) fn eligible(a: char, b: char) -> bool {
    !mark(b) && a != '\u{200d}' && !(strong(a) == Some(true) && strong(b) == Some(true))
}
pub(crate) fn label_gaps(text: &str) -> usize {
    let mut previous = None;
    let mut count = 0;
    for ch in text
        .chars()
        .filter(|c| !mark(*c) && !matches!(c, '\u{2066}'..='\u{2069}'))
    {
        if previous.is_some_and(|a| eligible(a, ch)) {
            count += 1;
        }
        previous = Some(ch);
    }
    count
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunPlacement {
    pub text: String,
    pub direction: TextDirection,
    pub family: String,
    pub x: Sp,
    pub width: Sp,
    pub glyphs: Vec<ShapedGlyph>,
    pub ink: Vec<Option<BboxSp>>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub runs: Vec<RunPlacement>,
    pub width: Sp,
    pub above: Sp,
    pub below: Sp,
    pub clusters: usize,
}
impl Shape {
    pub fn height(&self) -> Result<Sp> {
        add(self.above, self.below)
    }
}

fn to_sp(v: f64) -> Result<Sp> {
    let scaled = v * SP_PER_PT as f64;
    require((0.0..i64::MAX as f64).contains(&scaled), "line metrics")?;
    Ok(Sp((scaled + 0.5) as i64))
}
struct Style<'a> {
    family: &'a str,
    fallback: &'a str,
    em: Sp,
    bold: bool,
    italic: bool,
    compat: Compat,
    grid: bool,
    rtl: Option<bool>,
}
fn measure(
    shaper: &mut dyn Shaper,
    text: &str,
    lang: Language,
    style: Style<'_>,
    f: &mut Fuel,
) -> Result<Shape> {
    let mut result = Shape::default();
    let slot = SlotFormat {
        bold: style.bold,
        italic: style.italic,
        size: style.em.0 as f64 / SP_PER_PT as f64,
    };
    let direction = style
        .rtl
        .or_else(|| (lang.direction() == TextDirection::Ltr && text.is_ascii()).then_some(false));
    let runs = if let Some(rtl) = direction {
        vec![DirectionalRun {
            start: 0,
            end: text.len(),
            level: u8::from(rtl),
        }]
    } else {
        visual_runs(text, lang.direction(), f)?
    };
    for run in runs {
        let dir = run.direction();
        let format = RunFormat {
            fonts: RunFonts {
                ascii: style.family,
                high_ansi: style.family,
                east_asia: style.fallback,
                complex: style.fallback,
            },
            hint: Default::default(),
            text: slot,
            complex: slot,
            is_complex: dir == TextDirection::Rtl,
        };
        let mut parts = segments(&[Run {
            text: &text[run.start..run.end],
            format,
        }]);
        if dir == TextDirection::Rtl {
            parts.reverse();
        }
        for part in parts {
            let glyphs = shaper
                .shape_segment(part.text, &part.style, dir, Some(lang.tag()), f)?
                .into_vec();
            if glyphs.is_empty() {
                return Err(Error::MissingGlyph);
            }
            let line = shaper.line_box(&part.style, &style.compat, style.grid, f)?;
            result.above = result.above.max(to_sp(line.above)?);
            result.below = result.below.max(to_sp(line.below)?);
            let x = result.width;
            charge(f, 40, glyphs.len())?;
            let mut ink = Vec::with_capacity(glyphs.len());
            f.reserve(part.text.len())?;
            let mut clusters = vec![false; part.text.len()];
            for g in &glyphs {
                f.step(1)?;
                if g.glyph_id == 0 {
                    return Err(Error::MissingGlyph);
                }
                let at = g.cluster_byte as usize;
                require(
                    at < part.text.len() && part.text.is_char_boundary(at) && g.x_advance_sp.0 >= 0,
                    "glyph",
                )?;
                if !clusters[at] {
                    clusters[at] = true;
                    result.clusters += 1;
                }
                let bounds = shaper.glyph_ink(&part.style, g, f)?;
                if let Some(b) = bounds {
                    require(b.width.0 >= 0 && b.height.0 >= 0, "ink")?;
                }
                ink.push(bounds);
                result.width = add(result.width, g.x_advance_sp)?;
            }
            f.reserve(128 + part.text.len() + part.style.family.len())?;
            result.runs.push(RunPlacement {
                text: part.text.into(),
                direction: dir,
                family: part.style.family.into(),
                x,
                width: sub(result.width, x)?,
                glyphs,
                ink,
            });
        }
    }
    require(result.height()?.0 > 0, "empty line metrics")?;
    Ok(result)
}

pub struct ShaperLabels<'a> {
    pub shaper: &'a mut dyn Shaper,
    pub language: Language,
    pub compat: Compat,
    pub grid_600dpi: bool,
}
impl LabelMeasurer for ShaperLabels<'_> {
    fn measure_text_emu(
        &mut self,
        text: &str,
        family: &str,
        size: i32,
        bold: bool,
        italic: bool,
        f: &mut Fuel,
    ) -> core::result::Result<(i64, i64), DrawingError> {
        if text.is_empty() {
            return Ok((0, 0));
        }
        let mut label = || -> Result<(i64, i64)> {
            let style = Style {
                family,
                fallback: family,
                em: Sp(ratio(i64::from(size), SP_PER_PT, 100)?),
                bold,
                italic,
                compat: self.compat,
                grid: self.grid_600dpi,
                rtl: None,
            };
            let s = measure(self.shaper, text, self.language, style, f)?;
            Ok((emu(s.width)?, emu(s.height()?)?))
        };
        label().map_err(|e| match e {
            Error::Budget(b) => DrawingError::Budget(b),
            _ => DrawingError::InvalidChart("label shaping"),
        })
    }
}
pub(crate) fn emu(x: Sp) -> Result<i64> {
    ratio(x.0, 12700, SP_PER_PT as u64)
}

pub(crate) struct Measure<'a> {
    pub p: &'a Policy,
    pub shaper: &'a mut dyn Shaper,
    pub labels: &'a mut dyn LabelMeasurer,
    pub stats: Stats,
    cache: BTreeMap<(Language, Sp, Option<bool>, String), Shape>,
}
impl<'a> Measure<'a> {
    pub fn new(
        p: &'a Policy,
        shaper: &'a mut dyn Shaper,
        labels: &'a mut dyn LabelMeasurer,
    ) -> Self {
        Self {
            p,
            shaper,
            labels,
            stats: Stats::default(),
            cache: BTreeMap::new(),
        }
    }
    pub fn shape(
        &mut self,
        text: &str,
        lang: Language,
        em: Sp,
        m: Micro<'_>,
        f: &mut Fuel,
    ) -> Result<Shape> {
        self.shape_run(text, lang, em, m, None, f)
    }

    pub(crate) fn shape_run(
        &mut self,
        text: &str,
        lang: Language,
        em: Sp,
        m: Micro<'_>,
        rtl: Option<bool>,
        f: &mut Fuel,
    ) -> Result<Shape> {
        f.step(1 + text.len())?;
        f.reserve(text.len())?;
        let key = (lang, em, rtl, String::from(text));
        let raw = if let Some(s) = self.cache.get(&key) {
            self.stats.cache_hits += 1;
            s
        } else {
            let style = Style {
                family: &self.p.family,
                fallback: &self.p.fallback,
                em,
                bold: false,
                italic: false,
                compat: self.p.compat,
                grid: self.p.grid_600dpi,
                rtl,
            };
            f.reserve(144)?;
            let s = measure(self.shaper, text, lang, style, f)?;
            self.stats.shaped_clusters += s.clusters;
            self.cache.entry(key).or_insert(s)
        };
        charge(f, 128, raw.runs.len())?;
        charge(f, 40, raw.runs.iter().map(|r| r.glyphs.len()).sum())?;
        charge(f, 40, raw.runs.iter().map(|r| r.ink.len()).sum())?;
        let mut shape = raw.clone();
        let track = m.track(em)?;
        let mut advance = Sp::ZERO;
        let mut previous = None;
        for r in &mut shape.runs {
            r.x = advance;
            let mut prev_cluster = None;
            let mut raw_width = Sp::ZERO;
            let mut scaled = Sp::ZERO;
            for i in 0..r.glyphs.len() {
                let id = r.glyphs[i].cluster_byte;
                if prev_cluster != Some(id) {
                    let ch = r.text[id as usize..]
                        .chars()
                        .next()
                        .ok_or(Error::Invalid("cluster"))?;
                    if track.0 != 0 && previous.is_some_and(|prev| eligible(prev, ch)) {
                        advance = add(advance, track)?;
                        if i == 0 {
                            r.x = advance;
                        } else {
                            let last = &mut r.glyphs[i - 1];
                            last.x_advance_sp = add(last.x_advance_sp, track)?;
                        }
                    }
                    previous = Some(ch);
                    prev_cluster = Some(id);
                }
                let g = &mut r.glyphs[i];
                raw_width = add(raw_width, g.x_advance_sp)?;
                let edge = m.scale(raw_width)?;
                g.x_advance_sp = sub(edge, scaled)?;
                g.x_offset_sp = m.scale(g.x_offset_sp)?;
                if let Some(b) = &mut r.ink[i] {
                    let x = m.scale(b.x)?;
                    b.width = sub(m.scale(b.right().ok_or(Error::Arithmetic)?)?, x)?;
                    b.x = add(sub(advance, r.x)?, add(x, g.x_offset_sp)?)?;
                    b.y = add(b.y, g.y_offset_sp)?;
                }
                scaled = edge;
                advance = add(advance, g.x_advance_sp)?;
            }
            r.width = sub(advance, r.x)?;
        }
        shape.width = advance;
        if advance.0 < 0 {
            return Err(Error::ClippedInk);
        }
        Ok(shape)
    }
}
