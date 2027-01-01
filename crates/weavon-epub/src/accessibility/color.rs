//! Reads the colors of CSS and measures the contrast of WCAG 2.1.

#[derive(Clone, Copy)]
pub(super) struct Color {
    pub channels: [f64; 3],
    pub alpha: f64,
}

/// The value of a property that takes a color.
#[derive(Clone, Copy)]
pub(super) enum CssColor {
    Is(Color),
    /// The program of the reader sets the color, or the check does not read
    /// the form of the value.
    Unknown,
}

impl CssColor {
    /// Returns `None` when a program ignores the value.
    pub(super) fn parse(lowercase: &str) -> Option<Self> {
        let value = lowercase;
        if is_undecided(value) {
            return Some(Self::Unknown);
        }
        if let Some(digits) = value.strip_prefix('#') {
            return Color::from_hex(digits).map(Self::Is);
        }
        if let Some((name, arguments)) = value.split_once('(') {
            let arguments = arguments.strip_suffix(')').unwrap_or(arguments);
            return match name {
                "rgb" | "rgba" => Self::from_rgb(arguments),
                "hsl" | "hsla" => Self::from_hsl(arguments),
                _ => Some(Self::Unknown),
            };
        }
        let is_name = value.starts_with(|c: char| c.is_ascii_alphabetic())
            && value.bytes().all(|c| c.is_ascii_alphabetic() || c == b'-');
        if !is_name {
            return None;
        }
        if value == "transparent" {
            return Some(Self::Is(Color {
                channels: [0.0, 0.0, 0.0],
                alpha: 0.0,
            }));
        }
        match weavon_core::shared::color::lookup(value) {
            Some([r, g, b]) => Some(Self::Is(Color {
                channels: [
                    f64::from(r) / 255.0,
                    f64::from(g) / 255.0,
                    f64::from(b) / 255.0,
                ],
                alpha: 1.0,
            })),
            None => Some(Self::Unknown),
        }
    }

    fn from_rgb(arguments: &str) -> Option<Self> {
        if has_expression(arguments) {
            return Some(Self::Unknown);
        }
        let ([red, green, blue], alpha) = channels_and_alpha(arguments)?;
        let channel = |value: &str| match value.strip_suffix('%') {
            Some(percent) => Some(number(percent)? / 100.0),
            None => Some(number(value)? / 255.0),
        };
        let channels = [channel(red)?, channel(green)?, channel(blue)?];
        Some(Self::Is(Color {
            channels: channels.map(|channel| channel.clamp(0.0, 1.0)),
            alpha,
        }))
    }

    fn from_hsl(arguments: &str) -> Option<Self> {
        if has_expression(arguments) {
            return Some(Self::Unknown);
        }
        let ([hue, saturation, lightness], alpha) = channels_and_alpha(arguments)?;
        let Some(hue) = number(hue.strip_suffix("deg").unwrap_or(hue)) else {
            return Some(Self::Unknown);
        };
        let percent = |value: &str| {
            let value = number(value.strip_suffix('%').unwrap_or(value))?;
            Some(value.clamp(0.0, 100.0) / 100.0)
        };
        let (saturation, lightness) = (percent(saturation)?, percent(lightness)?);
        let range = saturation * lightness.min(1.0 - lightness);
        let channel = |offset: f64| {
            let k = (offset + hue / 30.0).rem_euclid(12.0);
            lightness - range * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0)
        };
        Some(Self::Is(Color {
            channels: [channel(0.0), channel(8.0), channel(4.0)],
            alpha,
        }))
    }
}

impl Color {
    fn from_hex(digits: &str) -> Option<Self> {
        if !digits.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let number = u32::from_str_radix(digits, 16).ok()?;
        let size = match digits.len() {
            3 | 4 => 1,
            6 | 8 => 2,
            _ => return None,
        };
        let count = digits.len() / size;
        let part = |index: usize| {
            let shift = 4 * size * (count - 1 - index);
            let part = number >> shift;
            if size == 1 {
                f64::from(part & 0xf) / 15.0
            } else {
                f64::from(part & 0xff) / 255.0
            }
        };
        Some(Self {
            channels: [part(0), part(1), part(2)],
            alpha: if count == 4 { part(3) } else { 1.0 },
        })
    }

    pub(super) fn over_opaque(self, below: Self) -> Self {
        let mut channels = self.channels;
        for (channel, below) in channels.iter_mut().zip(below.channels) {
            *channel = *channel * self.alpha + below * (1.0 - self.alpha);
        }
        Self {
            channels,
            alpha: 1.0,
        }
    }

    fn luminance(self) -> f64 {
        let [red, green, blue] = self.channels.map(|channel| {
            if channel <= 0.04045 {
                channel / 12.92
            } else {
                ((channel + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    }

    pub(super) fn contrast(self, other: Self) -> f64 {
        let (one, two) = (self.luminance(), other.luminance());
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
    }

    pub(super) fn hex(self) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::from("#");
        for channel in self.channels {
            let byte = (channel * 255.0).round() as u8;
            for digit in [byte >> 4, byte & 0xf] {
                out.extend(DIGITS.get(usize::from(digit)).map(|c| char::from(*c)));
            }
        }
        out
    }
}

/// Tells whether a value has an escape, or a function whose result the check
/// does not know. A program takes each value with such a function as correct.
pub(super) fn is_undecided(lowercase: &str) -> bool {
    ["\\", "var(", "env(", "attr("]
        .iter()
        .any(|part| lowercase.contains(part))
}

fn has_expression(arguments: &str) -> bool {
    ["(", "none", "from"]
        .iter()
        .any(|word| arguments.contains(word))
}

fn channels_and_alpha(arguments: &str) -> Option<([&str; 3], f64)> {
    let mut parts = arguments
        .split(|c: char| c.is_ascii_whitespace() || matches!(c, ',' | '/'))
        .filter(|part| !part.is_empty());
    let channels = [parts.next()?, parts.next()?, parts.next()?];
    let alpha = match parts.next() {
        None => 1.0,
        Some(alpha) => match alpha.strip_suffix('%') {
            Some(percent) => number(percent)? / 100.0,
            None => number(alpha)?,
        },
    };
    parts
        .next()
        .is_none()
        .then_some((channels, alpha.clamp(0.0, 1.0)))
}

pub(super) fn number(text: &str) -> Option<f64> {
    let is_number = |c: u8| c.is_ascii_digit() || b"+-.e".contains(&c);
    let value = weavon_data::parse_f64(text).filter(|value| value.is_finite());
    value.filter(|_| text.bytes().all(is_number))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_named_color_has_a_value() {
        for name in weavon_core::shared::color::iter()
            .map(|(name, _)| name)
            .chain(std::iter::once("transparent"))
        {
            assert!(
                matches!(CssColor::parse(name), Some(CssColor::Is(_))),
                "{name}"
            );
        }
    }
}
