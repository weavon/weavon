//! The parts that the Mermaid charts share: the statements of a source,
//! numbers and quoted text, line breaks, axis ticks and the series colors.

use super::budget::Budget;
use super::graph::{Limits, check_label};
use super::source::{MermaidSource, strip_comment};
use super::svg::{Anchor, FONT_SIZE, LINE_HEIGHT, Paint, Svg, label_lines, push_num, text_width};
use super::theme::Theme;

const MAX_NUMBER: f64 = 1e12;
/// The size of the color box of a legend entry.
const SWATCH: f64 = 12.0;
pub(super) const LEGEND_ROW: f64 = 22.0;

/// The fill colors of the series, in the order of their use. The order keeps
/// two neighbours apart for a reader with a color vision deficiency.
const SERIES: [&str; 8] = [
    "#257de0", "#f47230", "#00b894", "#f2a600", "#ee7fac", "#008a17", "#6a4ce2", "#ec4647",
];
/// The same hues for a dark background.
const SERIES_DARK: [&str; 8] = [
    "#338ced", "#e76624", "#00a888", "#d28e05", "#e24d8b", "#0aac23", "#9887ef", "#eb6263",
];

/// One Mermaid source and the settings to draw it.
pub(super) struct Chart<'a> {
    pub(super) source: &'a MermaidSource<'a>,
    pub(super) limits: Limits,
    pub(super) ids: &'a str,
    pub(super) theme: Theme,
    pub(super) budget: &'a Budget,
}

/// The statements of a chart, without the comments, the title and the
/// accessibility statements.
pub(super) struct Statements<'a> {
    /// The text after the chart type in the first line.
    pub(super) head: &'a str,
    pub(super) lines: Vec<(usize, &'a str)>,
    pub(super) title: Option<String>,
    /// The accessible name of the drawing.
    name: Option<String>,
}

impl<'a> Chart<'a> {
    pub(super) fn svg(&self) -> Svg {
        Svg::new(self.ids, self.theme)
    }

    pub(super) fn statements(&self) -> crate::StrResult<Statements<'a>> {
        let head = strip_comment(self.source.header).trim();
        let mut out = Statements {
            head: head
                .split_once(char::is_whitespace)
                .map_or("", |(_, rest)| rest.trim()),
            lines: Vec::with_capacity(self.source.body.len()),
            title: None,
            name: None,
        };
        let mut in_description = false;
        for &(number, line) in &self.source.body {
            self.budget.step()?;
            let line = strip_comment(line).trim();
            if in_description {
                in_description = !line.ends_with('}');
                continue;
            }
            if line.is_empty() {
                continue;
            }
            if let Some(title) = after_word(line, "title") {
                out.title = Some(plain_text(title, number)?);
            } else if let Some(rest) = after_word(line, "accTitle") {
                out.name = Some(plain_text(rest.trim_start_matches(':'), number)?);
            } else if let Some(rest) = after_word(line, "accDescr") {
                in_description = rest.starts_with('{') && !rest.ends_with('}');
            } else {
                out.lines.push((number, line));
            }
        }
        Ok(out)
    }
}

impl Statements<'_> {
    /// Ends the drawing. `kind` is its accessible name when the source has
    /// no title.
    pub(super) fn finish(&self, mut svg: Svg, kind: &str) -> crate::StrResult<String> {
        let title = self.title.as_deref().filter(|title| !title.is_empty());
        if let Some(title) = title {
            svg.title(title);
        }
        svg.finish(self.name.as_deref().or(title).unwrap_or(kind))
    }
}

/// The rest of `line` when its first word is `word`. The word can have a
/// colon after it.
pub(super) fn after_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(word)?;
    (rest.is_empty() || rest.starts_with([' ', '\t', ':', '{'])).then(|| rest.trim())
}

/// Returns a text without its quotes and checks its size.
pub(super) fn plain_text(text: &str, line: usize) -> crate::StrResult<String> {
    let text = text.trim();
    let text = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .unwrap_or(text);
    check_label(text).map_err(|error| error.at_line(line))?;
    Ok(text.trim().to_owned())
}

/// Reads a finite number of a permitted size.
pub(super) fn number(text: &str) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    (value.is_finite() && value.abs() <= MAX_NUMBER).then_some(value)
}

/// Splits `text` at each `separator` outside double quotes.
pub(super) fn split_list(text: &str, separator: char) -> Vec<&str> {
    let mut quoted = false;
    text.split(|c: char| {
        quoted ^= c == '"';
        c == separator && !quoted
    })
    .map(str::trim)
    .collect()
}

/// Writes a number with at most four decimal places.
pub(super) fn value_text(value: f64) -> String {
    let rounded = (value * 1e4).round() / 1e4;
    // The addition changes -0 to 0.
    (rounded + 0.0).to_string()
}

pub(super) fn series_color(theme: &Theme, index: usize) -> &'static str {
    let colors = if luminance(theme.background) < 0.4 {
        &SERIES_DARK
    } else {
        &SERIES
    };
    colors[index % colors.len()]
}

/// The relative brightness of a `#rrggbb` color, from 0 to 1.
fn luminance(color: &str) -> f64 {
    let channel = |at: usize| {
        color
            .get(at..at + 2)
            .and_then(|digits| u8::from_str_radix(digits, 16).ok())
            .map_or(1.0, |value| (f64::from(value) / 255.0).powf(2.2))
    };
    0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
}

/// The text color for a text on `fill`.
pub(super) fn ink_on(fill: &str) -> &'static str {
    if luminance(fill) > 0.3 {
        "#1f1f1f"
    } else {
        "#ffffff"
    }
}

/// Breaks a label into lines that are at most `width` wide at `font`
/// pixels. A word that is wider breaks between two characters.
pub(super) fn wrap(label: &str, width: f64, font: f64) -> Vec<String> {
    let limit = width * FONT_SIZE / font;
    let mut out = Vec::new();
    for line in label_lines(label) {
        let mut current = String::new();
        let mut used = 0.0;
        for word in line.split_whitespace() {
            let size = text_width(word);
            let space = if current.is_empty() {
                0.0
            } else {
                text_width(" ")
            };
            if used + space + size <= limit {
                if !current.is_empty() {
                    current.push(' ');
                }
                current.push_str(word);
                used += space + size;
                continue;
            }
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            used = 0.0;
            for c in word.chars() {
                let size = text_width(c.encode_utf8(&mut [0; 4]));
                if used + size > limit && !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                    used = 0.0;
                }
                current.push(c);
                used += size;
            }
        }
        if !current.is_empty() || line.is_empty() {
            out.push(current);
        }
    }
    out
}

/// The size of `lines` at `font` pixels.
pub(super) fn text_size(lines: &[String], font: f64) -> (f64, f64) {
    let (width, height) = super::svg::label_size(lines);
    let scale = font / FONT_SIZE;
    (width * scale, height * scale)
}

/// The smallest distance between two axis ticks. A smaller one has too few
/// digits, because the smallest positive `f64` is 5e-324.
const SMALLEST_STEP: f64 = 1e-319;

/// The distance between two axis ticks, for about `count` ticks between
/// `low` and `high`. It is 1, 2 or 5 times a power of ten. The lower limit
/// keeps the number of steps from zero small enough for an exact count.
pub(super) fn tick_step(low: f64, high: f64, count: f64) -> f64 {
    let raw = ((high - low).abs() / count)
        .max(low.abs().max(high.abs()) * 1e-12)
        .max(SMALLEST_STEP);
    let power = 10f64.powf(raw.log10().floor());
    let part = raw / power;
    let factor = if part <= 1.0 {
        1.0
    } else if part <= 2.0 {
        2.0
    } else if part <= 5.0 {
        5.0
    } else {
        10.0
    };
    factor * power
}

/// The ticks from `low` to `high` that are multiples of `step`.
pub(super) fn ticks(low: f64, high: f64, step: f64) -> Vec<f64> {
    let first = (low / step - 1e-6).ceil();
    let last = (high / step + 1e-6).floor();
    (0..=64)
        .map(|index| first + f64::from(index))
        .take_while(|&tick| tick <= last)
        .map(|tick| tick * step)
        .collect()
}

/// Writes a tick with the digits that its step needs: `0.3`, `20`, `1.2e-14`.
pub(super) fn tick_text(tick: f64, step: f64) -> String {
    let place = |value: f64| value.abs().log10().floor();
    if tick == 0.0 {
        return "0".to_owned();
    }
    let digits = (place(tick) - place(step)).max(0.0) as usize;
    let rounded = format!("{tick:.digits$e}").parse().unwrap_or(tick);
    let text = format!("{rounded:?}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

pub(super) const NO_BORDER: Paint<'static> = Paint {
    stroke: Some("none"),
    stroke_width: None,
    dasharray: None,
    opacity: None,
};

/// Draws the entries of a legend below each other. `(x, y)` is the center
/// left point of the first entry.
pub(super) fn draw_legend<'a>(
    svg: &mut Svg,
    (x, y): (f64, f64),
    entries: impl Iterator<Item = (&'a str, &'static str)>,
) {
    let ink = svg.theme().ink;
    for (row, (label, color)) in entries.enumerate() {
        let y = y + row as f64 * LEGEND_ROW;
        svg.rect_painted(
            x,
            y - SWATCH / 2.0,
            SWATCH,
            SWATCH,
            2.0,
            color,
            NO_BORDER,
            false,
        );
        let x = x + SWATCH + 8.0;
        svg.text_styled(x, y, label, Anchor::Start, 13.0, ink, false, false);
    }
}

/// Adds the arc of a circle to path data. `clockwise` is the direction on
/// the screen.
pub(super) fn push_arc(
    out: &mut String,
    radius: f64,
    (large, clockwise): (bool, bool),
    end: (f64, f64),
) {
    out.push_str(" A");
    push_num(out, radius);
    out.push(' ');
    push_num(out, radius);
    out.push_str(if large { " 0 1" } else { " 0 0" });
    out.push_str(if clockwise { " 1 " } else { " 0 " });
    push_num(out, end.0);
    out.push(' ');
    push_num(out, end.1);
}

/// The height of `count` lines of text at `font` pixels.
pub(super) fn lines_height(count: usize, font: f64) -> f64 {
    count as f64 * LINE_HEIGHT * font / FONT_SIZE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_breaks_at_words_and_in_a_wide_word() {
        assert_eq!(wrap("one two three", 60.0, 14.0), ["one two", "three"]);
        let lines = wrap("abcdefghijklmnopqrstuvwxyz", 60.0, 14.0);
        assert!(lines.len() > 1);
        assert!(lines.iter().all(|line| text_width(line) <= 60.0));
        assert_eq!(wrap("a<br>b", 60.0, 14.0), ["a", "b"]);
    }

    #[test]
    fn ticks_are_round_numbers_in_the_range() {
        let step = tick_step(0.0, 97.0, 5.0);
        assert_eq!(step, 20.0);
        assert_eq!(ticks(0.0, 97.0, step), [0.0, 20.0, 40.0, 60.0, 80.0]);
        assert_eq!(value_text(ticks(0.0, 0.5, 0.1)[3]), "0.3");
    }

    #[test]
    fn a_number_is_finite_and_small() {
        assert_eq!(number(" 4.5 "), Some(4.5));
        for text in ["", "x", "inf", "NaN", "1e300"] {
            assert_eq!(number(text), None, "{text}");
        }
    }

    #[test]
    fn a_list_keeps_a_separator_in_quotes() {
        assert_eq!(split_list("a, \"b, c\" ,d", ','), ["a", "\"b, c\"", "d"]);
    }

    #[test]
    fn the_text_on_a_dark_fill_is_white() {
        assert_eq!(ink_on("#08427b"), "#ffffff");
        assert_eq!(ink_on("#f2a600"), "#1f1f1f");
    }
}
