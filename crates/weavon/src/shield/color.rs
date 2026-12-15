#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shade {
    Known(Rgb),
    Unknown,
}

impl Shade {
    pub(crate) fn known(self) -> Option<Rgb> {
        match self {
            Shade::Known(color) => Some(color),
            Shade::Unknown => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Rgb {
    pub(crate) red: f32,
    pub(crate) green: f32,
    pub(crate) blue: f32,
    pub(crate) alpha: f32,
}

impl Rgb {
    pub(crate) const WHITE: Rgb = Rgb::new(1.0, 1.0, 1.0);

    /// Returns an opaque color. A component outside 0 to 1 is clamped, as a
    /// renderer does.
    pub(crate) const fn new(red: f32, green: f32, blue: f32) -> Self {
        Rgb {
            red: unit(red),
            green: unit(green),
            blue: unit(blue),
            alpha: 1.0,
        }
    }

    #[must_use]
    pub(crate) const fn with_alpha(self, alpha: f32) -> Self {
        Rgb {
            alpha: unit(alpha),
            ..self
        }
    }

    /// Returns the color that a person sees when this color is painted with
    /// its opacity over `background`.
    #[must_use]
    pub(crate) fn over(self, background: Rgb) -> Rgb {
        let mix = |front: f32, back: f32| front * self.alpha + back * (1.0 - self.alpha);
        Rgb::new(
            mix(self.red, background.red),
            mix(self.green, background.green),
            mix(self.blue, background.blue),
        )
    }

    fn from_bytes(red: u8, green: u8, blue: u8) -> Self {
        Rgb::new(
            f32::from(red) / 255.0,
            f32::from(green) / 255.0,
            f32::from(blue) / 255.0,
        )
    }

    /// Returns the relative luminance of WCAG 2.
    pub(crate) fn luminance(self) -> f32 {
        let channel = |value: f32| {
            if value <= 0.039_28 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(self.red) + 0.7152 * channel(self.green) + 0.0722 * channel(self.blue)
    }

    pub(crate) fn hides_on(self, background: Rgb) -> bool {
        if self.alpha < 0.1 {
            return true;
        }
        let (light, dark) = {
            let (a, b) = (self.over(background).luminance(), background.luminance());
            if a > b { (a, b) } else { (b, a) }
        };
        (light + 0.05) / (dark + 0.05) < 1.3
    }
}

const fn unit(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(0.0, 1.0)
    }
}

/// Reads six hexadecimal digits, as Office writes a color, or eight with
/// the opacity first, as SpreadsheetML writes it.
pub(crate) fn parse_hex(value: &str) -> Option<Rgb> {
    let value = value.trim().trim_start_matches('#');
    let (digits, alpha) = match value.len() {
        6 => (value, None),
        8 => (value.get(2..)?, Some(value.get(..2)?)),
        3 => {
            let expanded: String = value.chars().flat_map(|c| [c, c]).collect();
            return parse_hex(&expanded);
        }
        _ => return None,
    };
    let byte = |text: Option<&str>| u8::from_str_radix(text?, 16).ok();
    let rgb = Rgb::from_bytes(
        byte(digits.get(0..2))?,
        byte(digits.get(2..4))?,
        byte(digits.get(4..6))?,
    );
    Some(match alpha {
        Some(alpha) => rgb.with_alpha(f32::from(byte(Some(alpha))?) / 255.0),
        None => rgb,
    })
}

/// Removes a trailing `!important` from a lowercase CSS value.
pub(crate) fn without_important(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_suffix("important")
        .and_then(|rest| rest.trim_end().strip_suffix('!'))
        .map_or(value, str::trim_end)
}

pub(crate) fn parse_css(value: &str) -> Option<Rgb> {
    let lower = value.to_ascii_lowercase();
    let value = without_important(&lower);
    if let Some(hex) = value.strip_prefix('#') {
        return match hex.len() {
            4 | 8 => {
                let (color, alpha) = hex.split_at_checked(hex.len() * 3 / 4)?;
                let mut rgb = parse_hex(color)?;
                let alpha = if alpha.len() == 1 {
                    format!("{alpha}{alpha}")
                } else {
                    alpha.to_owned()
                };
                rgb = rgb.with_alpha(f32::from(u8::from_str_radix(&alpha, 16).ok()?) / 255.0);
                Some(rgb)
            }
            _ => parse_hex(hex),
        };
    }
    if let Some(arguments) = function_arguments(value, &["rgba(", "rgb("]) {
        let channel = |text: &str| -> Option<f32> {
            match text.strip_suffix('%') {
                Some(percent) => percent.trim().parse::<f32>().ok().map(|p| p / 100.0),
                None => text.trim().parse::<f32>().ok().map(|v| v / 255.0),
            }
        };
        let rgb = Rgb::new(
            channel(arguments.first()?)?,
            channel(arguments.get(1)?)?,
            channel(arguments.get(2)?)?,
        );
        let alpha = arguments.get(3).and_then(|alpha| alpha_value(alpha));
        return Some(rgb.with_alpha(alpha.unwrap_or(1.0)));
    }
    if let Some(arguments) = function_arguments(value, &["hsla(", "hsl("]) {
        let hue = arguments
            .first()?
            .trim_end_matches("deg")
            .trim()
            .parse::<f32>()
            .ok()?;
        let percent = |text: &str| text.trim().trim_end_matches('%').parse::<f32>().ok();
        let rgb = hsl(
            hue,
            unit(percent(arguments.get(1)?)? / 100.0),
            unit(percent(arguments.get(2)?)? / 100.0),
        );
        let alpha = arguments.get(3).and_then(|alpha| alpha_value(alpha));
        return Some(rgb.with_alpha(alpha.unwrap_or(1.0)));
    }
    named(value)
}

fn alpha_value(text: &str) -> Option<f32> {
    match text.trim().strip_suffix('%') {
        Some(percent) => percent.trim().parse::<f32>().ok().map(|p| p / 100.0),
        None => text.trim().parse::<f32>().ok(),
    }
}

fn function_arguments(value: &str, names: &[&str]) -> Option<Vec<String>> {
    let inner = names
        .iter()
        .find_map(|name| value.strip_prefix(name))?
        .strip_suffix(')')?;
    Some(
        inner
            .split([',', ' ', '/'])
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

fn hsl(hue: f32, saturation: f32, lightness: f32) -> Rgb {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let sector = (hue.rem_euclid(360.0)) / 60.0;
    let second = chroma * (1.0 - (sector % 2.0 - 1.0).abs());
    let (red, green, blue) = match sector as u32 {
        0 => (chroma, second, 0.0),
        1 => (second, chroma, 0.0),
        2 => (0.0, chroma, second),
        3 => (0.0, second, chroma),
        4 => (second, 0.0, chroma),
        _ => (chroma, 0.0, second),
    };
    let base = lightness - chroma / 2.0;
    Rgb::new(red + base, green + base, blue + base)
}

fn named(value: &str) -> Option<Rgb> {
    let hex = match value {
        "transparent" => return Some(Rgb::WHITE.with_alpha(0.0)),
        "white" => "ffffff",
        "snow" => "fffafa",
        "ivory" => "fffff0",
        "ghostwhite" => "f8f8ff",
        "whitesmoke" => "f5f5f5",
        "floralwhite" => "fffaf0",
        "seashell" => "fff5ee",
        "linen" => "faf0e6",
        "mintcream" => "f5fffa",
        "azure" => "f0ffff",
        "aliceblue" => "f0f8ff",
        "honeydew" => "f0fff0",
        "lavenderblush" => "fff0f5",
        "oldlace" => "fdf5e6",
        "cornsilk" => "fff8dc",
        "beige" => "f5f5dc",
        "lightyellow" => "ffffe0",
        "black" => "000000",
        "navy" => "000080",
        "darkblue" => "00008b",
        "midnightblue" => "191970",
        "darkslategray" | "darkslategrey" => "2f4f4f",
        "dimgray" | "dimgrey" => "696969",
        "gray" | "grey" => "808080",
        "darkgreen" => "006400",
        "maroon" => "800000",
        "darkred" => "8b0000",
        "purple" => "800080",
        "indigo" => "4b0082",
        "darkviolet" => "9400d3",
        "darkmagenta" => "8b008b",
        "teal" => "008080",
        "darkcyan" => "008b8b",
        "brown" => "a52a2a",
        "saddlebrown" => "8b4513",
        "red" => "ff0000",
        "green" => "008000",
        "blue" => "0000ff",
        "silver" => "c0c0c0",
        "lightgray" | "lightgrey" => "d3d3d3",
        "gainsboro" => "dcdcdc",
        "yellow" => "ffff00",
        "orange" => "ffa500",
        "darkorange" => "ff8c00",
        "crimson" => "dc143c",
        "royalblue" => "4169e1",
        "steelblue" => "4682b4",
        "slategray" | "slategrey" => "708090",
        "charcoal" => "36454f",
        _ => return None,
    };
    parse_hex(hex)
}
