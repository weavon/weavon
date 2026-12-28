use super::{FONT_SIZE, LINE_HEIGHT};

/// The advance widths of printable ASCII at 14 px sans-serif, measured in a
/// browser. The index is the code point minus 32.
#[allow(
    clippy::approx_constant,
    reason = "the values are measured text widths, not mathematical constants"
)]
const ASCII_WIDTH: [f64; 95] = [
    3.141, 4.531, 6.656, 7.781, 7.781, 12.906, 9.531, 3.906, 4.734, 4.734, 6.547, 7.781, 3.906,
    4.859, 3.906, 5.5, 7.781, 7.781, 7.781, 7.781, 7.781, 7.781, 7.781, 7.781, 7.781, 7.781, 3.906,
    3.906, 7.781, 7.781, 7.781, 6.641, 13.25, 8.516, 9.203, 8.938, 9.641, 8.25, 7.734, 9.656,
    10.203, 4.109, 7.5, 9.047, 7.609, 11.375, 10.125, 10.391, 8.875, 10.391, 8.891, 8.359, 8.391,
    10.109, 8.063, 12.297, 8.031, 7.438, 8.453, 4.734, 5.5, 4.734, 7.781, 7.828, 8.484, 7.891,
    8.656, 7.141, 8.688, 7.766, 4.563, 7.906, 8.5, 3.859, 3.859, 7.734, 3.984, 12.969, 8.547,
    8.484, 8.688, 8.688, 5.438, 6.563, 5.281, 8.5, 7.297, 11.234, 6.984, 7.297, 6.656, 4.734,
    3.781, 4.734, 7.781,
];

/// The extra width that bold sans-serif text takes over regular text.
pub(crate) const BOLD_WIDTH_SCALE: f64 = 1.06;

/// Returns the estimated width of one line of text in pixels.
pub(crate) fn text_width(text: &str) -> f64 {
    text.chars().map(char_width).sum()
}

/// Returns the estimated width of one line of bold text in pixels.
pub(crate) fn bold_text_width(text: &str) -> f64 {
    text_width(text) * BOLD_WIDTH_SCALE
}

/// Returns the estimated width of one line of monospace text in pixels.
pub(crate) fn mono_text_width(text: &str) -> f64 {
    const CHARACTER: f64 = 8.45;
    text.chars().map(weavon_layout::char_width).sum::<usize>() as f64 * CHARACTER
}

/// The estimated width of one character at the default font size.
fn char_width(c: char) -> f64 {
    match weavon_layout::char_width(c) {
        0 => 0.0,
        2 => FONT_SIZE,
        _ if c.is_ascii() => {
            let index = (c as usize).saturating_sub(32);
            ASCII_WIDTH.get(index).copied().unwrap_or(FONT_SIZE * 0.6)
        }
        _ => FONT_SIZE * 0.6,
    }
}

/// Returns the width and the height of a label with one or more lines.
pub(crate) fn label_size(lines: &[String]) -> (f64, f64) {
    let width = lines
        .iter()
        .map(|line| text_width(line))
        .fold(0.0, f64::max);
    let count = lines.len().max(1) as f64;
    (width, count * LINE_HEIGHT)
}

/// Splits a label into lines at `<br>`, `<br/>`, `<br />` and new lines.
pub(crate) fn label_lines(label: &str) -> Vec<String> {
    let mut text = label.to_owned();
    for tag in ["<br />", "<br/>", "<br>", "<BR />", "<BR/>", "<BR>"] {
        text = text.replace(tag, "\n");
    }
    text.split('\n')
        .map(|line| line.trim().to_owned())
        .collect()
}

#[cfg(test)]
mod width_tests {
    use super::*;

    #[test]
    fn text_width_uses_the_measured_table() {
        assert_eq!(text_width(""), 0.0);
        assert!(text_width("中") > text_width("a"));
        assert_eq!(text_width("a\u{0301}"), text_width("a"));
    }
}
