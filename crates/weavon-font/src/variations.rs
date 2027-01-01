use crate::error::FontError;
use crate::face::{Face, GlyphId, tag};
use crate::reader::{slice, tag_at, u16_at, u32_at};

const FIXED_ONE: i64 = 1 << 16;

/// One axis of a variable font, for example the weight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariationAxis {
    /// The tag of the axis: `wght`, `wdth`, `opsz`, `slnt`, `ital`, or a tag
    /// that only this font defines.
    pub tag: [u8; 4],
    /// The smallest value.
    pub min: f64,
    /// The value of the outlines that the font stores.
    pub default: f64,
    /// The largest value.
    pub max: f64,
    /// True when a program should not show the axis to a person.
    pub hidden: bool,
    /// The `name` ID of the axis, for [`Face::name_string`].
    pub name_id: u16,
}

/// A value for the axis with a tag, as in CSS `font-variation-settings`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariationSetting {
    /// The tag of the axis.
    pub tag: [u8; 4],
    /// The value in the units of the axis.
    pub value: f64,
}

/// The position on one axis from -1.0 to 1.0, as a 2.14 fixed-point number.
/// The default value of the axis is 0.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NormalizedCoordinate(pub i16);

impl NormalizedCoordinate {
    /// Returns the position as a floating-point number.
    pub fn to_f32(self) -> f32 {
        f32::from(self.0) / 16384.0
    }
}

/// A style that the designer of a variable font named, for example a bold
/// condensed style.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NamedInstance<'a> {
    /// The `name` ID of the style, for [`Face::name_string`].
    pub subfamily_name_id: u16,
    /// The `name` ID of the PostScript name.
    pub postscript_name_id: Option<u16>,
    coordinates: &'a [u8],
}

impl<'a> NamedInstance<'a> {
    /// Returns the value of each axis, in the order of
    /// [`Variations::axes`].
    pub fn coordinates(&self) -> impl ExactSizeIterator<Item = f64> + use<'a> {
        let (values, _) = self.coordinates.as_chunks::<4>();
        values.iter().map(|&v| fixed_to_f64(i32::from_be_bytes(v)))
    }
}

/// The variations of a variable font.
#[derive(Clone, Debug)]
pub struct Variations<'a> {
    axes: Vec<Axis<'a>>,
    instances: &'a [u8],
    instance_size: usize,
    gvar: Option<GlyphOffsets<'a>>,
}

#[derive(Clone, Copy, Debug)]
struct Axis<'a> {
    public: VariationAxis,
    min: i64,
    default: i64,
    max: i64,
    segments: SegmentMap<'a>,
}

fn fixed_to_f64(v: i32) -> f64 {
    f64::from(v) / 65536.0
}

fn fixed_at(data: &[u8], offset: usize) -> Option<i32> {
    u32_at(data, offset).map(u32::cast_signed)
}

fn div_round(num: i64, den: i64) -> i64 {
    let half = den / 2;
    if num < 0 {
        (num - half) / den
    } else {
        (num + half) / den
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct SegmentMap<'a>(&'a [[u8; 4]]);

impl SegmentMap<'_> {
    fn records(&self) -> impl Iterator<Item = (i64, i64)> {
        self.0.iter().map(|r| {
            let from = i16::from_be_bytes([r[0], r[1]]);
            let to = i16::from_be_bytes([r[2], r[3]]);
            (i64::from(from) * 4, i64::from(to) * 4)
        })
    }

    /// A map without the records for -1, 0 and 1 changes nothing.
    fn apply(&self, position: i64) -> i64 {
        let complete = [-FIXED_ONE, 0, FIXED_ONE]
            .into_iter()
            .all(|p| self.records().any(|record| record == (p, p)));
        if !complete {
            return position;
        }
        let mut before = (-FIXED_ONE, -FIXED_ONE);
        for (from, to) in self.records() {
            if from == position {
                return to;
            }
            if from > position {
                let share = (position - before.0) * (to - before.1);
                return before.1 + div_round(share, from - before.0);
            }
            before = (from, to);
        }
        position
    }
}

#[derive(Clone, Copy, Debug)]
struct GlyphOffsets<'a> {
    offsets: &'a [u8],
    long: bool,
}

impl GlyphOffsets<'_> {
    fn get(&self, index: usize) -> Option<u32> {
        if self.long {
            u32_at(self.offsets, 4 * index)
        } else {
            u16_at(self.offsets, 2 * index).map(|v| 2 * u32::from(v))
        }
    }
}

fn bad(tag: [u8; 4], reason: &'static str) -> FontError {
    FontError::BadTable { tag, reason }
}

fn check_version(data: &[u8], tag: [u8; 4]) -> Result<(), FontError> {
    match u16_at(data, 0) {
        Some(1) => Ok(()),
        Some(_) => Err(bad(tag, cold!("the major version is not 1"))),
        None => Err(FontError::Truncated(tag)),
    }
}

fn segment_maps(avar: &[u8], count: usize) -> Result<Vec<SegmentMap<'_>>, FontError> {
    check_version(avar, tag::AVAR)?;
    if u16_at(avar, 6) != Some(u16::try_from(count).unwrap_or(u16::MAX)) {
        return Err(bad(
            tag::AVAR,
            cold!("the axis count is not the count of fvar"),
        ));
    }
    let mut pos = 8;
    let mut maps = Vec::with_capacity(count);
    for _ in 0..count {
        let map = u16_at(avar, pos)
            .and_then(|n| slice(avar, pos + 2, 4 * usize::from(n)))
            .ok_or(FontError::Truncated(tag::AVAR))?;
        pos += 2 + map.len();
        maps.push(SegmentMap(map.as_chunks().0));
    }
    Ok(maps)
}

fn glyph_offsets(gvar: &[u8]) -> Result<GlyphOffsets<'_>, FontError> {
    check_version(gvar, tag::GVAR)?;
    let read = || {
        let count = usize::from(u16_at(gvar, 12)?);
        let long = u16_at(gvar, 14)? & 1 != 0;
        let size = if long { 4 } else { 2 };
        Some(GlyphOffsets {
            offsets: slice(gvar, 20, size * (count + 1))?,
            long,
        })
    };
    read().ok_or(FontError::Truncated(tag::GVAR))
}

impl<'a> Face<'a> {
    /// Returns the variations of a variable font, or `None` for a font with
    /// one fixed style.
    ///
    /// # Errors
    ///
    /// Returns an error when `fvar`, `avar` or `gvar` is truncated, has a
    /// major version other than 1, or has record sizes or counts that do not
    /// agree.
    pub fn variations(&self) -> Result<Option<Variations<'a>>, FontError> {
        let Some(fvar) = self.find_table(tag::FVAR) else {
            return Ok(None);
        };
        check_version(fvar, tag::FVAR)?;
        let field = |at: usize| {
            u16_at(fvar, at)
                .map(usize::from)
                .ok_or(FontError::Truncated(tag::FVAR))
        };
        let (start, count, size) = (field(4)?, field(8)?, field(10)?);
        let (instance_count, instance_size) = (field(12)?, field(14)?);
        if count == 0 {
            return Ok(None);
        }
        if size < 20 {
            return Err(bad(
                tag::FVAR,
                cold!("the size of an axis record is too small"),
            ));
        }
        if instance_count > 0 && instance_size < 4 + 4 * count {
            return Err(bad(
                tag::FVAR,
                cold!("the size of an instance is too small"),
            ));
        }
        let truncated = || FontError::Truncated(tag::FVAR);
        let records = slice(fvar, start, size * count).ok_or_else(truncated)?;
        let instances = slice(fvar, start + size * count, instance_size * instance_count)
            .ok_or_else(truncated)?;
        let maps = match self.find_table(tag::AVAR) {
            Some(avar) => segment_maps(avar, count)?,
            None => vec![SegmentMap::default(); count],
        };
        let axes = records
            .chunks_exact(size)
            .zip(maps)
            .map(|(record, segments)| read_axis(record, segments))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(truncated)?;
        Ok(Some(Variations {
            axes,
            instances,
            instance_size,
            gvar: self.find_table(tag::GVAR).map(glyph_offsets).transpose()?,
        }))
    }
}

fn read_axis<'a>(record: &[u8], segments: SegmentMap<'a>) -> Option<Axis<'a>> {
    let default = fixed_at(record, 8)?;
    let min = fixed_at(record, 4)?.min(default);
    let max = fixed_at(record, 12)?.max(default);
    Some(Axis {
        public: VariationAxis {
            tag: tag_at(record, 0)?,
            min: fixed_to_f64(min),
            default: fixed_to_f64(default),
            max: fixed_to_f64(max),
            hidden: u16_at(record, 16)? & 1 != 0,
            name_id: u16_at(record, 18)?,
        },
        min: i64::from(min),
        default: i64::from(default),
        max: i64::from(max),
        segments,
    })
}

impl Axis<'_> {
    /// Maps `value` to the position from -1 to 1, with the arithmetic that
    /// the OpenType specification sets.
    fn normalize(&self, value: f64) -> NormalizedCoordinate {
        let value = ((value * 65536.0 + 0.5).floor() as i64).clamp(self.min, self.max);
        let distance = (value - self.default) * FIXED_ONE;
        let position = if distance < 0 {
            div_round(distance, self.default - self.min)
        } else if distance > 0 {
            div_round(distance, self.max - self.default)
        } else {
            0
        };
        let position = self.segments.apply(position).clamp(-FIXED_ONE, FIXED_ONE);
        NormalizedCoordinate(i16::try_from((position + 2) >> 2).unwrap_or(0))
    }
}

impl<'a> Variations<'a> {
    /// Returns the axes in the order of the font.
    pub fn axes(&self) -> impl ExactSizeIterator<Item = &VariationAxis> {
        self.axes.iter().map(|axis| &axis.public)
    }

    /// Returns the styles that the font names.
    pub fn instances(&self) -> impl Iterator<Item = NamedInstance<'a>> + use<'a> {
        let coordinates = 4 * self.axes.len();
        self.instances
            .chunks_exact(self.instance_size.max(1))
            .filter_map(move |record| {
                Some(NamedInstance {
                    subfamily_name_id: u16_at(record, 0)?,
                    postscript_name_id: u16_at(record, 4 + coordinates)
                        .filter(|&id| id != u16::MAX),
                    coordinates: slice(record, 4, coordinates)?,
                })
            })
    }

    /// Returns the position on each axis for `settings`, in the order of
    /// [`Variations::axes`].
    ///
    /// The last setting of an axis applies. An axis without a setting keeps
    /// its default value, and a value outside the range of the axis moves to
    /// the nearest limit. A setting for an axis that the font does not have,
    /// or with a value that is not finite, changes nothing.
    pub fn normalize(&self, settings: &[VariationSetting]) -> Vec<NormalizedCoordinate> {
        self.axes
            .iter()
            .map(|axis| {
                settings
                    .iter()
                    .rfind(|s| s.tag == axis.public.tag && s.value.is_finite())
                    .map_or(NormalizedCoordinate(0), |s| axis.normalize(s.value))
            })
            .collect()
    }

    /// Returns true when the `gvar` table changes the outline of `glyph`
    /// between two positions. A font with `CFF2` outlines has no `gvar`
    /// table.
    pub fn has_glyph_variations(&self, glyph: GlyphId) -> bool {
        self.gvar.is_some_and(|gvar| {
            let index = usize::from(glyph.0);
            matches!((gvar.get(index), gvar.get(index + 1)), (Some(a), Some(b)) if a < b)
        })
    }
}
