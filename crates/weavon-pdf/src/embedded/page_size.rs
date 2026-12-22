//! Page sizes and lengths.

/// The size of each page.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum PageSize {
    /// US Letter, 612 x 792 points.
    #[default]
    Letter,
    /// ISO A4, 595.28 x 841.89 points.
    A4,
    /// A width and a height in points (1/72 inch).
    Custom {
        /// The page width in points.
        width_pt: f64,
        /// The page height in points.
        height_pt: f64,
    },
}

impl PageSize {
    /// Reads a page size name or two lengths.
    ///
    /// The names are `letter`, `a4`, `a3`, `a5` and `legal`, with an
    /// optional `paper` suffix, for example `a4paper`. Two lengths make a
    /// custom size, for example `210mm x 297mm` or `6in,9in`. The units are
    /// `pt`, `bp`, `mm`, `cm`, `in` and `px`. A length with no unit is in
    /// points. Returns `None` for other text.
    pub fn parse(text: &str) -> Option<Self> {
        let name = text.trim().to_ascii_lowercase();
        let name = name.strip_suffix("paper").unwrap_or(&name);
        weavon_ast::match_name! { name,
            "letter" | "us-letter" | "usletter" => return Some(PageSize::Letter),
            "a4" => return Some(PageSize::A4),
            "a3" => return Some(custom(841.89, 1190.55)),
            "a5" => return Some(custom(419.53, 595.28)),
            "legal" => return Some(custom(612.0, 1008.0)),
            _ => {}
        }
        let compact: String = name.chars().filter(|c| !c.is_whitespace()).collect();
        let (width, height) = compact
            .split_once(',')
            .or_else(|| compact.split_once('*'))
            .or_else(|| compact.split_once('x'))?;
        let width_pt = parse_length(width)?;
        let height_pt = parse_length(height)?;
        Some(PageSize::Custom {
            width_pt,
            height_pt,
        })
    }

    /// Returns the width and the height in points.
    pub fn dimensions(&self) -> (f64, f64) {
        match *self {
            PageSize::Letter => (612.0, 792.0),
            PageSize::A4 => (595.28, 841.89),
            PageSize::Custom {
                width_pt,
                height_pt,
            } => (width_pt, height_pt),
        }
    }

    /// Returns a landscape orientation of this page size (width >= height).
    pub fn landscape(self) -> Self {
        let (w, h) = self.dimensions();
        if w < h {
            PageSize::Custom {
                width_pt: h,
                height_pt: w,
            }
        } else {
            self
        }
    }
}

fn custom(width_pt: f64, height_pt: f64) -> PageSize {
    PageSize::Custom {
        width_pt,
        height_pt,
    }
}

/// Reads a length such as `1in`, `2.5cm` or `11pt` and returns points.
pub(super) fn parse_length(text: &str) -> Option<f64> {
    parse_points(text).filter(|points| *points > 0.0)
}

/// Reads a margin. A margin can be zero, for example `0` or `0pt`.
pub(super) fn parse_margin(text: &str) -> Option<f64> {
    parse_points(text).filter(|points| *points >= 0.0)
}

pub(super) fn parse_points(text: &str) -> Option<f64> {
    let text = text.trim();
    let split = text
        .find(|c: char| c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.trim().parse().ok()?;
    let factor = weavon_ast::match_name! { unit.trim(),
        "" | "pt" | "bp" => 1.0,
        "mm" => 72.0 / 25.4,
        "cm" => 72.0 / 2.54,
        "in" => 72.0,
        "px" => 0.75,
        _ => return None,
    };
    let points = number * factor;
    points.is_finite().then_some(points)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_page_sizes_and_lengths() {
        assert_eq!(PageSize::parse("A4paper"), Some(PageSize::A4));
        assert_eq!(PageSize::parse(" letter "), Some(PageSize::Letter));
        assert_eq!(PageSize::A4.dimensions(), (595.28, 841.89));
        assert_eq!(PageSize::Letter.landscape().dimensions(), (792.0, 612.0));
        assert_eq!(PageSize::A4.landscape().dimensions(), (841.89, 595.28));
        assert_eq!(PageSize::parse("6in x 9in"), Some(custom(432.0, 648.0)));
        assert_eq!(PageSize::parse("100,200"), Some(custom(100.0, 200.0)));
        assert_eq!(PageSize::parse("tabloid"), None);
        assert_eq!(parse_length("2.54cm"), Some(72.0));
        assert_eq!(parse_length("-1in"), None);
        assert_eq!(parse_length("1furlong"), None);
        assert_eq!(parse_length("0pt"), None);
        assert_eq!(parse_margin("0"), Some(0.0));
        assert_eq!(parse_margin("0pt"), Some(0.0));
        assert_eq!(parse_margin("-1pt"), None);
    }
}
