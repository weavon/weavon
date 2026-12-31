use super::{FONT_SIZE, LINE_HEIGHT};

/// The advance widths of printable ASCII at 14 px sans-serif in thousandths of
/// a pixel, measured in a browser. The index is the code point minus 32.
const ASCII_WIDTH_MILLS: [u16; 95] = [
    3141, 4531, 6656, 7781, 7781, 12906, 9531, 3906, 4734, 4734, 6547, 7781, 3906, 4859, 3906,
    5500, 7781, 7781, 7781, 7781, 7781, 7781, 7781, 7781, 7781, 7781, 3906, 3906, 7781, 7781, 7781,
    6641, 13250, 8516, 9203, 8938, 9641, 8250, 7734, 9656, 10203, 4109, 7500, 9047, 7609, 11375,
    10125, 10391, 8875, 10391, 8891, 8359, 8391, 10109, 8063, 12297, 8031, 7438, 8453, 4734, 5500,
    4734, 7781, 7828, 8484, 7891, 8656, 7141, 8688, 7766, 4563, 7906, 8500, 3859, 3859, 7734, 3984,
    12969, 8547, 8484, 8688, 8688, 5438, 6563, 5281, 8500, 7297, 11234, 6984, 7297, 6656, 4734,
    3781, 4734, 7781,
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
            ASCII_WIDTH_MILLS
                .get(index)
                .map_or(FONT_SIZE * 0.6, |&w| f64::from(w) * 0.001)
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
