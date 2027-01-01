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

const COLOR_NAMES: weavon_ast::keyword::Column = weavon_ast::word_column!(NAMES, 0);
const COLOR_HEX: weavon_ast::keyword::Column = weavon_ast::word_column!(NAMES, 1);

/// The named colors of CSS Color Module Level 4. A system color is not here,
/// because the program of the reader sets it.
const NAMES: &[(&str, &str)] = &[
    ("aliceblue", "f0f8ff"),
    ("antiquewhite", "faebd7"),
    ("aqua", "00ffff"),
    ("aquamarine", "7fffd4"),
    ("azure", "f0ffff"),
    ("beige", "f5f5dc"),
    ("bisque", "ffe4c4"),
    ("black", "000000"),
    ("blanchedalmond", "ffebcd"),
    ("blue", "0000ff"),
    ("blueviolet", "8a2be2"),
    ("brown", "a52a2a"),
    ("burlywood", "deb887"),
    ("cadetblue", "5f9ea0"),
    ("chartreuse", "7fff00"),
    ("chocolate", "d2691e"),
    ("coral", "ff7f50"),
    ("cornflowerblue", "6495ed"),
    ("cornsilk", "fff8dc"),
    ("crimson", "dc143c"),
    ("cyan", "00ffff"),
    ("darkblue", "00008b"),
    ("darkcyan", "008b8b"),
    ("darkgoldenrod", "b8860b"),
    ("darkgray", "a9a9a9"),
    ("darkgreen", "006400"),
    ("darkgrey", "a9a9a9"),
    ("darkkhaki", "bdb76b"),
    ("darkmagenta", "8b008b"),
    ("darkolivegreen", "556b2f"),
    ("darkorange", "ff8c00"),
    ("darkorchid", "9932cc"),
    ("darkred", "8b0000"),
    ("darksalmon", "e9967a"),
    ("darkseagreen", "8fbc8f"),
    ("darkslateblue", "483d8b"),
    ("darkslategray", "2f4f4f"),
    ("darkslategrey", "2f4f4f"),
    ("darkturquoise", "00ced1"),
    ("darkviolet", "9400d3"),
    ("deeppink", "ff1493"),
    ("deepskyblue", "00bfff"),
    ("dimgray", "696969"),
    ("dimgrey", "696969"),
    ("dodgerblue", "1e90ff"),
    ("firebrick", "b22222"),
    ("floralwhite", "fffaf0"),
    ("forestgreen", "228b22"),
    ("fuchsia", "ff00ff"),
    ("gainsboro", "dcdcdc"),
    ("ghostwhite", "f8f8ff"),
    ("gold", "ffd700"),
    ("goldenrod", "daa520"),
    ("gray", "808080"),
    ("green", "008000"),
    ("greenyellow", "adff2f"),
    ("grey", "808080"),
    ("honeydew", "f0fff0"),
    ("hotpink", "ff69b4"),
    ("indianred", "cd5c5c"),
    ("indigo", "4b0082"),
    ("ivory", "fffff0"),
    ("khaki", "f0e68c"),
    ("lavender", "e6e6fa"),
    ("lavenderblush", "fff0f5"),
    ("lawngreen", "7cfc00"),
    ("lemonchiffon", "fffacd"),
    ("lightblue", "add8e6"),
    ("lightcoral", "f08080"),
    ("lightcyan", "e0ffff"),
    ("lightgoldenrodyellow", "fafad2"),
    ("lightgray", "d3d3d3"),
    ("lightgreen", "90ee90"),
    ("lightgrey", "d3d3d3"),
    ("lightpink", "ffb6c1"),
    ("lightsalmon", "ffa07a"),
    ("lightseagreen", "20b2aa"),
    ("lightskyblue", "87cefa"),
    ("lightslategray", "778899"),
    ("lightslategrey", "778899"),
    ("lightsteelblue", "b0c4de"),
    ("lightyellow", "ffffe0"),
    ("lime", "00ff00"),
    ("limegreen", "32cd32"),
    ("linen", "faf0e6"),
    ("magenta", "ff00ff"),
    ("maroon", "800000"),
    ("mediumaquamarine", "66cdaa"),
    ("mediumblue", "0000cd"),
    ("mediumorchid", "ba55d3"),
    ("mediumpurple", "9370db"),
    ("mediumseagreen", "3cb371"),
    ("mediumslateblue", "7b68ee"),
    ("mediumspringgreen", "00fa9a"),
    ("mediumturquoise", "48d1cc"),
    ("mediumvioletred", "c71585"),
    ("midnightblue", "191970"),
    ("mintcream", "f5fffa"),
    ("mistyrose", "ffe4e1"),
    ("moccasin", "ffe4b5"),
    ("navajowhite", "ffdead"),
    ("navy", "000080"),
    ("oldlace", "fdf5e6"),
    ("olive", "808000"),
    ("olivedrab", "6b8e23"),
    ("orange", "ffa500"),
    ("orangered", "ff4500"),
    ("orchid", "da70d6"),
    ("palegoldenrod", "eee8aa"),
    ("palegreen", "98fb98"),
    ("paleturquoise", "afeeee"),
    ("palevioletred", "db7093"),
    ("papayawhip", "ffefd5"),
    ("peachpuff", "ffdab9"),
    ("peru", "cd853f"),
    ("pink", "ffc0cb"),
    ("plum", "dda0dd"),
    ("powderblue", "b0e0e6"),
    ("purple", "800080"),
    ("rebeccapurple", "663399"),
    ("red", "ff0000"),
    ("rosybrown", "bc8f8f"),
    ("royalblue", "4169e1"),
    ("saddlebrown", "8b4513"),
    ("salmon", "fa8072"),
    ("sandybrown", "f4a460"),
    ("seagreen", "2e8b57"),
    ("seashell", "fff5ee"),
    ("sienna", "a0522d"),
    ("silver", "c0c0c0"),
    ("skyblue", "87ceeb"),
    ("slateblue", "6a5acd"),
    ("slategray", "708090"),
    ("slategrey", "708090"),
    ("snow", "fffafa"),
    ("springgreen", "00ff7f"),
    ("steelblue", "4682b4"),
    ("tan", "d2b48c"),
    ("teal", "008080"),
    ("thistle", "d8bfd8"),
    ("tomato", "ff6347"),
    ("transparent", "00000000"),
    ("turquoise", "40e0d0"),
    ("violet", "ee82ee"),
    ("wheat", "f5deb3"),
    ("white", "ffffff"),
    ("whitesmoke", "f5f5f5"),
    ("yellow", "ffff00"),
    ("yellowgreen", "9acd32"),
];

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
        let digits = COLOR_NAMES.find(value).map(|index| COLOR_HEX.get(index));
        digits.map_or(Some(Self::Unknown), |digits| {
            Color::from_hex(digits).map(Self::Is)
        })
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
        for (name, _) in NAMES {
            assert!(
                matches!(CssColor::parse(name), Some(CssColor::Is(_))),
                "{name}"
            );
        }
    }
}
