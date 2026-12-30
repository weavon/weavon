//! Colour spaces and the ink that a colour needs.

use weavon_cos::{Dict, Name, Object};

use super::file::{Pdf, obj_items, obj_name};

/// The type of a colour space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ColorModel {
    /// One bit, black or white.
    Monochrome,
    /// Shades of gray.
    Gray,
    /// Red, green and blue.
    Rgb,
    /// Cyan, magenta, yellow and black.
    Cmyk,
    /// CIE L*a*b*.
    Lab,
    /// Numbers of a color table.
    Indexed,
    /// Named inks, for example a spot ink.
    Separation,
}

/// A color space that the file uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ColorUse {
    /// The type. A color table counts as the space of its colors.
    pub model: ColorModel,
    /// Whether an ICC profile defines the color.
    pub is_icc: bool,
    /// Whether the color has an ink other than cyan, magenta, yellow and black.
    pub is_spot: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Space {
    Plain(ColorUse),
    /// The named inks, or `None` when a name is a spot ink.
    Inks(Option<Vec<ProcessInk>>),
    Pattern,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ProcessInk {
    One,
    All,
    None,
}

/// The highest ink sum of a colour, in percent, or `None` when it needs a conversion.
pub(super) type Ink = Option<f64>;

/// A colour that an operator selected.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Paint {
    pub(super) space: Space,
    pub(super) values: Vec<f64>,
}

impl Paint {
    pub(super) fn new(model: ColorModel, values: Vec<f64>) -> Self {
        let color = ColorUse {
            model,
            is_icc: false,
            is_spot: false,
        };
        Self {
            space: Space::Plain(color),
            values,
        }
    }

    /// The first colour of a space.
    pub(super) fn initial(space: Space) -> Self {
        let values = match &space {
            Space::Plain(color) => match color.model {
                ColorModel::Cmyk => vec![0.0, 0.0, 0.0, 1.0],
                ColorModel::Rgb | ColorModel::Lab => vec![0.0; 3],
                _ => vec![0.0],
            },
            Space::Inks(inks) => vec![1.0; inks.as_ref().map_or(1, Vec::len)],
            Space::Pattern | Space::Unknown => Vec::new(),
        };
        Self { space, values }
    }

    pub(super) fn color(&self) -> Option<ColorUse> {
        match &self.space {
            Space::Plain(color) => Some(*color),
            Space::Inks(inks) => Some(ColorUse {
                model: ColorModel::Separation,
                is_icc: false,
                is_spot: inks.is_none(),
            }),
            Space::Pattern | Space::Unknown => None,
        }
    }

    pub(super) fn ink(&self) -> Ink {
        let total = |values: &[f64]| {
            values
                .iter()
                .map(|value| value.clamp(0.0, 1.0))
                .sum::<f64>()
        };
        let share = match &self.space {
            Space::Plain(color) => match color.model {
                ColorModel::Cmyk => total(&self.values),
                ColorModel::Gray | ColorModel::Monochrome => 1.0 - total(self.values.get(..1)?),
                _ => return None,
            },
            Space::Inks(inks) => inks
                .as_ref()?
                .iter()
                .zip(&self.values)
                .map(|(ink, value)| match ink {
                    ProcessInk::One => value.clamp(0.0, 1.0),
                    ProcessInk::All => 4.0 * value.clamp(0.0, 1.0),
                    ProcessInk::None => 0.0,
                })
                .sum(),
            Space::Pattern | Space::Unknown => return None,
        };
        Some(share * 100.0)
    }

    fn rgb(&self) -> Option<[f64; 3]> {
        let Space::Plain(color) = &self.space else {
            return None;
        };
        match (color.model, self.values.as_slice()) {
            (ColorModel::Gray, [gray]) => Some([*gray; 3]),
            (ColorModel::Rgb, [red, green, blue]) => Some([*red, *green, *blue]),
            (ColorModel::Cmyk, [cyan, magenta, yellow, black]) => {
                Some([cyan, magenta, yellow].map(|ink| (1.0 - ink) * (1.0 - black)))
            }
            _ => None,
        }
    }

    /// Whether the paint has the colour of the paper.
    pub(super) fn is_white(&self) -> bool {
        self.rgb()
            .is_some_and(|rgb| rgb.iter().all(|value| *value >= 0.999))
    }

    /// `black`, `white`, or six hexadecimal digits.
    pub(super) fn text_color(&self) -> Option<String> {
        let bytes = self
            .rgb()?
            .map(|value| (value.clamp(0.0, 1.0) * 255.0).round() as u8);
        Some(color_name(bytes))
    }
}

/// The name of a colour in the facts.
pub(crate) fn color_name([red, green, blue]: [u8; 3]) -> String {
    match [red, green, blue] {
        [0, 0, 0] => "black".to_owned(),
        [255, 255, 255] => "white".to_owned(),
        _ => {
            const HEX: &[u8; 16] = b"0123456789abcdef";
            let mut out = String::with_capacity(6);
            for b in [red, green, blue] {
                out.push(HEX[usize::from(b >> 4)] as char);
                out.push(HEX[usize::from(b & 0x0f)] as char);
            }
            out
        }
    }
}

/// Reads a colour space, by its name or its array.
pub(super) fn space(pdf: &Pdf<'_>, value: &Object, resources: Option<&Dict>) -> Space {
    space_at(pdf, value, resources, 0)
}

fn space_at(pdf: &Pdf<'_>, value: &Object, resources: Option<&Dict>, depth: usize) -> Space {
    let plain = |model, is_icc| {
        Space::Plain(ColorUse {
            model,
            is_icc,
            is_spot: false,
        })
    };
    let value = pdf.resolve(value);
    if depth > 4 {
        return Space::Unknown;
    }
    if let Some(name) = obj_name(value) {
        return match name {
            "DeviceGray" | "G" | "CalGray" => plain(ColorModel::Gray, false),
            "DeviceRGB" | "RGB" | "CalRGB" => plain(ColorModel::Rgb, false),
            "DeviceCMYK" | "CMYK" => plain(ColorModel::Cmyk, false),
            "Pattern" => Space::Pattern,
            _ => resources
                .and_then(|resources| pdf.dict(resources, "ColorSpace"))
                .and_then(|spaces| spaces.get(name.as_bytes()))
                .map_or(Space::Unknown, |found| {
                    space_at(pdf, found, None, depth + 1)
                }),
        };
    }
    let items = obj_items(value);
    let item = |at: usize| items.get(at).map(|item| pdf.resolve(item));
    match item(0).and_then(obj_name) {
        Some("CalGray") => plain(ColorModel::Gray, false),
        Some("CalRGB") => plain(ColorModel::Rgb, false),
        Some("Lab") => plain(ColorModel::Lab, false),
        Some("ICCBased") => {
            let profile = item(1).and_then(Object::as_dict);
            match profile.and_then(|profile| pdf.number(profile, "N")) {
                Some(1.0) => plain(ColorModel::Gray, true),
                Some(3.0) => plain(ColorModel::Rgb, true),
                Some(4.0) => plain(ColorModel::Cmyk, true),
                _ => Space::Unknown,
            }
        }
        Some("Indexed" | "I") => items.get(1).map_or(Space::Unknown, |base| {
            space_at(pdf, base, resources, depth + 1)
        }),
        Some("Separation") => Space::Inks(inks(item(1).into_iter())),
        Some("DeviceN") => Space::Inks(inks(
            item(1)
                .map(obj_items)
                .unwrap_or_default()
                .iter()
                .map(|name| pdf.resolve(name)),
        )),
        Some("Pattern") => Space::Pattern,
        Some(name) if items.len() == 1 => {
            space_at(pdf, &Object::Name(Name::from(name)), resources, depth + 1)
        }
        _ => Space::Unknown,
    }
}

fn inks<'v>(names: impl Iterator<Item = &'v Object>) -> Option<Vec<ProcessInk>> {
    names
        .map(|name| match obj_name(name)? {
            "Cyan" | "Magenta" | "Yellow" | "Black" => Some(ProcessInk::One),
            "All" => Some(ProcessInk::All),
            "None" => Some(ProcessInk::None),
            _ => None,
        })
        .collect()
}
