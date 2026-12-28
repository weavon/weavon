//! The colors in the form of dvips.

use crate::drawing::Color;

/// The names of dvips in alphabetical order, with the percentages of cyan,
/// magenta, yellow and black.
const NAMES: [(&str, [u8; 4]); 68] = [
    ("Apricot", [0, 32, 52, 0]),
    ("Aquamarine", [82, 0, 30, 0]),
    ("Bittersweet", [0, 75, 100, 24]),
    ("Black", [0, 0, 0, 100]),
    ("Blue", [100, 100, 0, 0]),
    ("BlueGreen", [85, 0, 33, 0]),
    ("BlueViolet", [86, 91, 0, 4]),
    ("BrickRed", [0, 89, 94, 28]),
    ("Brown", [0, 81, 100, 60]),
    ("BurntOrange", [0, 51, 100, 0]),
    ("CadetBlue", [62, 57, 23, 0]),
    ("CarnationPink", [0, 63, 0, 0]),
    ("Cerulean", [94, 11, 0, 0]),
    ("CornflowerBlue", [65, 13, 0, 0]),
    ("Cyan", [100, 0, 0, 0]),
    ("Dandelion", [0, 29, 84, 0]),
    ("DarkOrchid", [40, 80, 20, 0]),
    ("Emerald", [100, 0, 50, 0]),
    ("ForestGreen", [91, 0, 88, 12]),
    ("Fuchsia", [47, 91, 0, 8]),
    ("Goldenrod", [0, 10, 84, 0]),
    ("Gray", [0, 0, 0, 50]),
    ("Green", [100, 0, 100, 0]),
    ("GreenYellow", [15, 0, 69, 0]),
    ("JungleGreen", [99, 0, 52, 0]),
    ("Lavender", [0, 48, 0, 0]),
    ("LimeGreen", [50, 0, 100, 0]),
    ("Magenta", [0, 100, 0, 0]),
    ("Mahogany", [0, 85, 87, 35]),
    ("Maroon", [0, 87, 68, 32]),
    ("Melon", [0, 46, 50, 0]),
    ("MidnightBlue", [98, 13, 0, 43]),
    ("Mulberry", [34, 90, 0, 2]),
    ("NavyBlue", [94, 54, 0, 0]),
    ("OliveGreen", [64, 0, 95, 40]),
    ("Orange", [0, 61, 87, 0]),
    ("OrangeRed", [0, 100, 50, 0]),
    ("Orchid", [32, 64, 0, 0]),
    ("Peach", [0, 50, 70, 0]),
    ("Periwinkle", [57, 55, 0, 0]),
    ("PineGreen", [92, 0, 59, 25]),
    ("Plum", [50, 100, 0, 0]),
    ("ProcessBlue", [96, 0, 0, 0]),
    ("Purple", [45, 86, 0, 0]),
    ("RawSienna", [0, 72, 100, 45]),
    ("Red", [0, 100, 100, 0]),
    ("RedOrange", [0, 77, 87, 0]),
    ("RedViolet", [7, 90, 0, 34]),
    ("Rhodamine", [0, 82, 0, 0]),
    ("RoyalBlue", [100, 50, 0, 0]),
    ("RoyalPurple", [75, 90, 0, 0]),
    ("RubineRed", [0, 100, 13, 0]),
    ("Salmon", [0, 53, 38, 0]),
    ("SeaGreen", [69, 0, 50, 0]),
    ("Sepia", [0, 83, 100, 70]),
    ("SkyBlue", [62, 0, 12, 0]),
    ("SpringGreen", [26, 0, 76, 0]),
    ("Tan", [14, 42, 56, 0]),
    ("TealBlue", [86, 0, 34, 2]),
    ("Thistle", [12, 59, 0, 0]),
    ("Turquoise", [85, 0, 20, 0]),
    ("Violet", [79, 88, 0, 0]),
    ("VioletRed", [0, 81, 0, 0]),
    ("White", [0, 0, 0, 0]),
    ("WildStrawberry", [0, 96, 39, 0]),
    ("Yellow", [0, 0, 100, 0]),
    ("YellowGreen", [44, 0, 74, 0]),
    ("YellowOrange", [0, 42, 100, 0]),
];

pub(crate) fn number(text: &str) -> Option<f64> {
    text.parse().ok().filter(|value: &f64| value.is_finite())
}

pub(crate) fn part(value: f64) -> f32 {
    value.clamp(0.0, 1.0) as f32
}

pub(crate) fn color_of(numbers: &[f64]) -> Option<Color> {
    match *numbers {
        [gray] => Some(Color::Gray(part(gray))),
        [r, g, b] => Some(Color::Rgb([r, g, b].map(part))),
        [c, m, y, k] => Some(Color::Cmyk([c, m, y, k].map(part))),
        _ => None,
    }
}

fn from_hsb(numbers: &[f64]) -> Option<Color> {
    let [hue, saturation, brightness] = *<&[f64; 3]>::try_from(numbers).ok()?;
    let channel = |offset: f64| {
        let place = (offset + 6.0 * hue.clamp(0.0, 1.0)) % 6.0;
        let dark = saturation.clamp(0.0, 1.0) * place.min(4.0 - place).clamp(0.0, 1.0);
        part(brightness.clamp(0.0, 1.0) * (1.0 - dark))
    };
    Some(Color::Rgb([5.0, 3.0, 1.0].map(channel)))
}

/// The package xcolor writes a line such as `/NAME{0.25 0.5 1}XCrgb` for each
/// name of a color, and the last line of a name is the correct one.
pub(crate) fn color_defined(lines: &str, name: &str) -> Option<Color> {
    let name = name.trim_ascii();
    lines.lines().rev().find_map(|line| {
        let definition = line.strip_prefix('/')?.strip_prefix(name)?;
        let (numbers, model) = definition.strip_prefix('{')?.split_once("}XC")?;
        color_named(&format!("{model} {numbers}"))
    })
}

pub(crate) fn color_named(text: &str) -> Option<Color> {
    let text = text.trim_ascii();
    let Some((model, rest)) = text.split_once(' ') else {
        let place = NAMES.binary_search_by_key(&text, |(name, _)| name).ok()?;
        return Some(Color::Cmyk(
            NAMES[place].1.map(|value| f32::from(value) / 100.0),
        ));
    };
    let numbers: Vec<f64> = rest
        .split_ascii_whitespace()
        .take(5)
        .map(number)
        .collect::<Option<_>>()?;
    match (model, numbers.len()) {
        ("hsb", _) => from_hsb(&numbers),
        ("gray", 1) | ("rgb", 3) | ("cmyk", 4) => color_of(&numbers),
        _ => None,
    }
}
