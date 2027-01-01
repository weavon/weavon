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
    pub(crate) const BLACK: Rgb = Rgb::new(0.0, 0.0, 0.0);
    pub(crate) const TRANSPARENT: Rgb = Rgb::WHITE.with_alpha(0.0);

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

    pub(crate) fn from_bytes(red: u8, green: u8, blue: u8) -> Self {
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

    pub(crate) fn nearly_transparent(self) -> bool {
        self.alpha < 0.1
    }

    pub(crate) fn hides_on(self, background: Rgb) -> bool {
        if self.nearly_transparent() {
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
    let (width, first) = match value.len() {
        3 => (1, 0),
        6 => (2, 0),
        8 => (2, 2),
        _ => return None,
    };
    let byte = |at: usize| {
        let digits = value.get(at..at + width)?;
        let scale = if width == 1 { 17 } else { 1 };
        Some(u8::from_str_radix(digits, 16).ok()? * scale)
    };
    let rgb = Rgb::from_bytes(byte(first)?, byte(first + width)?, byte(first + 2 * width)?);
    if first == 0 {
        return Some(rgb);
    }
    Some(rgb.with_alpha(f32::from(byte(0)?) / 255.0))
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
                let (color, digits) = hex.split_at_checked(hex.len() * 3 / 4)?;
                let rgb = parse_hex(color)?;
                let mut alpha = u8::from_str_radix(digits, 16).ok()?;
                if digits.len() == 1 {
                    alpha *= 17;
                }
                Some(rgb.with_alpha(f32::from(alpha) / 255.0))
            }
            _ => parse_hex(hex),
        };
    }
    let Some((function, inner)) = value
        .strip_suffix(')')
        .and_then(|rest| rest.split_once('('))
    else {
        return named(value);
    };
    let mut arguments = Vec::new();
    for part in inner.split(|c: char| c == ',' || c == '/' || c.is_whitespace()) {
        if !part.is_empty() {
            arguments.push(part);
        }
    }
    let argument = |index: usize| arguments.get(index).copied();
    let read = |index: usize, percent: f32, plain: f32| scaled(argument(index)?, percent, plain);
    let mut alpha_index = 3;
    let rgb = weavon_ast::match_name! { function,
        "rgb" | "rgba" => Rgb::new(
            read(0, 100.0, 255.0)?,
            read(1, 100.0, 255.0)?,
            read(2, 100.0, 255.0)?,
        ),
        "hsl" | "hsla" | "hwb" => {
            let hue = parse_angle(argument(0)?)?;
            let second = unit(read(1, 100.0, 100.0)?);
            let third = unit(read(2, 100.0, 100.0)?);
            if function == "hwb" {
                hwb(hue, second, third)
            } else {
                hsl(hue, second, third)
            }
        },
        "oklab" | "oklch" => {
            let l = read(0, 100.0, 1.0)?;
            let second = read(1, 250.0, 1.0)?;
            if function == "oklab" {
                oklab(l, second, read(2, 250.0, 1.0)?)
            } else {
                let hue = parse_angle(argument(2)?)?.to_radians();
                oklab(l, second * hue.cos(), second * hue.sin())
            }
        },
        "color" => {
            alpha_index = 4;
            let r = read(1, 100.0, 1.0)?;
            let g = read(2, 100.0, 1.0)?;
            let b = read(3, 100.0, 1.0)?;
            match argument(0)? {
                "srgb" => Rgb::new(r, g, b),
                "srgb-linear" => from_linear(r, g, b),
                "display-p3" => {
                    let (rl, gl, bl) = (srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
                    from_linear(
                        1.224_940_1 * rl - 0.224_940_4 * gl,
                        -0.042_056_9 * rl + 1.042_057_1 * gl,
                        -0.019_637_6 * rl - 0.078_636_1 * gl + 1.098_273_6 * bl,
                    )
                }
                _ => return None,
            }
        },
        _ => return None,
    };
    Some(rgb.with_alpha(read(alpha_index, 100.0, 1.0).unwrap_or(1.0)))
}

/// Reads a percentage divided by `percent`, or a number divided by `plain`.
#[inline(never)]
pub(crate) fn scaled(text: &str, percent: f32, plain: f32) -> Option<f32> {
    let text = text.trim();
    let (number, divisor) = match text.strip_suffix('%') {
        Some(number) => (number.trim(), percent),
        None => (text, plain),
    };
    number.parse::<f32>().ok().map(|number| number / divisor)
}

/// Reads an angle in degrees.
fn parse_angle(text: &str) -> Option<f32> {
    let text = text.trim();
    for (unit, degrees) in [
        ("deg", 1.0),
        ("grad", 0.9),
        ("rad", 1f32.to_degrees()),
        ("turn", 360.0),
    ] {
        if let Some(number) = text.strip_suffix(unit) {
            return Some(scaled(number, 1.0, 1.0)? * degrees);
        }
    }
    scaled(text, 1.0, 1.0)
}

fn hwb(hue: f32, white: f32, black: f32) -> Rgb {
    if white + black >= 1.0 {
        let gray = white / (white + black);
        return Rgb::new(gray, gray, gray);
    }
    let base = hsl(hue, 1.0, 0.5);
    let scale = 1.0 - white - black;
    Rgb::new(
        base.red * scale + white,
        base.green * scale + white,
        base.blue * scale + white,
    )
}

fn oklab(l: f32, a: f32, b: f32) -> Rgb {
    let l_ = l + 0.396_337_78 * a + 0.215_803_76 * b;
    let m_ = l - 0.105_561_35 * a - 0.063_854_17 * b;
    let s_ = l - 0.089_484_18 * a - 1.291_485_5 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    let r = 4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_94 * s3;
    let g = -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_38 * s3;
    let bl = -0.004_196_1 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3;
    from_linear(r, g, bl)
}

#[inline(never)]
fn from_linear(red: f32, green: f32, blue: f32) -> Rgb {
    Rgb::new(
        linear_to_srgb(red),
        linear_to_srgb(green),
        linear_to_srgb(blue),
    )
}

fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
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
    if value == "transparent" {
        return Some(Rgb::TRANSPARENT);
    }
    if value == "charcoal" {
        return Some(Rgb::from_bytes(0x36, 0x45, 0x4f));
    }
    let [r, g, b] = weavon_core::shared::color::lookup(value)?;
    Some(Rgb::from_bytes(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::{Rgb, parse_css, parse_hex};

    #[test]
    fn named_colors_read_their_css_values() {
        for (name, hex) in [
            ("White", "ffffff"),
            ("aliceblue", "f0f8ff"),
            ("darkslategrey", "2f4f4f"),
            ("darkslategray", "2f4f4f"),
            ("charcoal", "36454f"),
            ("lightyellow !important", "ffffe0"),
        ] {
            assert_eq!(parse_css(name), parse_hex(hex), "{name}");
        }
        assert_eq!(parse_css("transparent"), Some(Rgb::WHITE.with_alpha(0.0)));
        assert_eq!(parse_css("notacolor"), None);
        assert_eq!(parse_css("whites"), None);
    }

    #[test]
    fn each_hex_and_function_form_reads_one_color() {
        let bytes = |red, green, blue| Rgb::from_bytes(red, green, blue);
        let teal = bytes(0x11, 0x22, 0x33);
        for (hex, color) in [
            ("123", Some(teal)),
            ("#112233", Some(teal)),
            ("80112233", Some(teal.with_alpha(128.0 / 255.0))),
            ("12", None),
            ("12g", None),
        ] {
            assert_eq!(parse_hex(hex), color, "{hex}");
        }
        let red = Rgb::new(1.0, 0.0, 0.0);
        for (value, color) in [
            ("#123", Some(teal)),
            ("#1238", Some(teal.with_alpha(136.0 / 255.0))),
            ("#11223380", Some(teal.with_alpha(128.0 / 255.0))),
            ("rgb(255, 0, 0)", Some(red)),
            ("rgba(100%,0%,0%,0.25)", Some(red.with_alpha(0.25))),
            ("rgb(255 0 0 / 50%)", Some(red.with_alpha(0.5))),
            ("hsl(0deg, 100%, 50%)", Some(red)),
            ("hsla(0 100% 50% / 0.5)", Some(red.with_alpha(0.5))),
            ("rgb(255, 0)", None),
            ("rgb(var(--x))", None),
            ("rgb (255, 0, 0)", None),
            ("lab(50% 40 59)", None),
            ("#12345", None),
        ] {
            assert_eq!(parse_css(value), color, "{value}");
        }
    }
}
