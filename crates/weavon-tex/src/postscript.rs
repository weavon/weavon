//! The specials with a program in PostScript, and the pictures of dvips.
//!
//! - `ps:SDict begin ... end` is a special of hyperref. It has an operation
//!   `pdfmark`, a procedure of hyperref, which is `H.S`, `H.L`, `H.A` or `H.R`,
//!   or a procedure of breakurl, which has a name that starts with `BU`.
//! - `ps: ... scale ...` and `ps: gsave ... rotate ...` are specials of the
//!   package graphics. They change the directions around the current point.
//! - `PSfile="FILE" llx=0 lly=0 urx=20 ury=10 rwi=200` puts a picture at the
//!   current point.

use std::rc::Rc;

use crate::color::number;
use crate::special::{Mark, border_of, link_form, place_of_values, target_of};
use crate::values::{Value, all_values, entry, first_value};

/// A picture of the special `psfile`.
#[derive(Debug, PartialEq)]
pub(crate) struct Picture {
    pub(crate) path: Rc<str>,
    /// The left, lower, right and upper side of the part of the picture that
    /// the page shows. The unit is 1/72 inch.
    pub(crate) bounds: [f64; 4],
    /// The width and the height on the page, in the same unit.
    pub(crate) size: [f64; 2],
}

/// Reads the text after `ps:`.
pub(crate) fn postscript_mark(program: &str) -> Option<Mark> {
    match program.strip_prefix("SDict begin ") {
        Some(program) => hyperref_mark(program.strip_suffix(" end")?.trim_ascii()),
        None => graphics_mark(program.trim_ascii()),
    }
}

/// hyperref puts the corner lower than the height of the line by this size.
const HEIGHT_MARGIN: f64 = 2.0;

fn hyperref_mark(program: &str) -> Option<Mark> {
    if let Some(operation) = program.strip_prefix('[') {
        return pdfmark(operation.strip_suffix("pdfmark")?.trim_ascii());
    }
    let above = |size: &str, moves_destination| {
        let height = size.trim_ascii().parse::<f64>().ok()? - HEIGHT_MARGIN;
        height.is_finite().then_some(Mark::EndAbove {
            height,
            moves_destination,
        })
    };
    match program {
        "H.S" => Some(Mark::Start),
        "H.R" => Some(Mark::End),
        "BU.SS" => Some(Mark::UrlStart),
        "BU.SE" => Some(Mark::UrlEnd),
        "BU.E" => Some(Mark::UrlClose),
        _ if program.starts_with("/BU.L ") => {
            let address = program.strip_prefix("/BU.L ")?.strip_suffix(" def")?;
            first_value(address)?.to_text().map(Mark::UrlAddress)
        }
        _ if program.starts_with("/burl@") => {
            let colors = program.strip_prefix("/burl@bordercolor {")?;
            let (color, border) = colors.split_once("} def /burl@border {")?;
            let border = border.strip_suffix("} def")?;
            let entries = format!("/C[{color}]/Border[{border}]");
            all_values(&entries).map(|values| Mark::UrlBorder(border_of(&values)))
        }
        _ => match program.strip_suffix("H.L") {
            Some(size) => above(size, false),
            None => above(program.strip_suffix("H.A")?, true),
        },
    }
}

fn pdfmark(operation: &str) -> Option<Mark> {
    let (entries, kind) = operation.rsplit_once('/')?;
    let entries = entries.trim_ascii();
    if let Some(catalog) = entries.strip_prefix("{Catalog}") {
        let catalog = catalog.trim_ascii_start().strip_prefix("<<")?;
        let catalog = catalog.strip_suffix(">>").filter(|_| kind == "PUT")?;
        return all_values(catalog).map(|_| Mark::Catalog(catalog.into()));
    }
    let values = all_values(entries)?;
    match kind {
        "ANN" => link_form(&values).map(Mark::Link),
        "DEST" => entry(&values, &["Dest"])?.to_text().map(Mark::Destination),
        "DOCINFO" => Some(Mark::Information(entries.into())),
        "DOCVIEW" => Some(Mark::FirstView {
            mode: match entry(&values, &["PageMode"]) {
                Some(Value::Name(mode)) => Some((*mode).into()),
                _ => None,
            },
            place: place_of_values(&values),
        }),
        "OUT" => Some(Mark::Outline {
            title: entry(&values, &["Title"])?.to_text()?,
            target: target_of(&values)?,
            count: match entry(&values, &["Count"]) {
                Some(Value::Number(count)) => *count as i32,
                _ => 0,
            },
        }),
        _ => None,
    }
}

/// Reads a program of the package graphics. The words before the operator are
/// its numbers in reverse Polish notation.
fn graphics_mark(program: &str) -> Option<Mark> {
    if program == "currentpoint grestore moveto" {
        return Some(Mark::EndScope);
    }
    let saved = program.strip_prefix("gsave ");
    let change = saved
        .unwrap_or(program)
        .strip_prefix("currentpoint currentpoint translate ")?
        .strip_suffix(" neg exch neg exch translate")?;
    let (words, operator) = change.rsplit_once(' ')?;
    let mut numbers: Vec<f64> = Vec::new();
    for word in words.split_ascii_whitespace() {
        let number = match word {
            "neg" => -numbers.pop()?,
            "div" => {
                let divisor = numbers.pop()?;
                numbers.pop()? / divisor
            }
            _ => number(word)?,
        };
        numbers.push(number);
    }
    let directions = match (operator, &numbers[..]) {
        ("scale", &[x, y]) => [x, 0.0, 0.0, y],
        // The angles of dvips are clockwise.
        ("rotate", &[angle]) => {
            let (sine, cosine) = (-angle).to_radians().sin_cos();
            [cosine, sine, -sine, cosine]
        }
        _ => return None,
    };
    Some(Mark::Directions {
        directions,
        starts_scope: saved.is_some(),
    })
}

pub(crate) fn read_picture(text: &str) -> Option<Picture> {
    const KEY: &str = "psfile=";
    /// The sizes `rwi` and `rhi` have the unit 1/720 inch.
    const TENTHS: f64 = 10.0;
    let (key, text) = text.trim_ascii().split_at_checked(KEY.len())?;
    if !key.eq_ignore_ascii_case(KEY) {
        return None;
    }
    let (path, options) = match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?,
        None => text.split_once(' ')?,
    };
    let (mut corners, mut sizes) = ([None; 4], [None; 2]);
    for option in options.split_ascii_whitespace() {
        if option == "clip" {
            continue;
        }
        let (key, value) = option.split_once('=')?;
        let place = match key {
            "llx" => &mut corners[0],
            "lly" => &mut corners[1],
            "urx" => &mut corners[2],
            "ury" => &mut corners[3],
            "rwi" => &mut sizes[0],
            "rhi" => &mut sizes[1],
            _ => return None,
        };
        *place = Some(number(value)?);
    }
    let [Some(left), Some(lower), Some(right), Some(upper)] = corners else {
        return None;
    };
    let natural = [right - left, upper - lower];
    let ratio = |axis: usize| Some(sizes[axis]? / TENTHS / natural[axis]);
    let (x, y) = (ratio(0), ratio(1));
    let size = [
        natural[0] * x.or(y).unwrap_or(1.0),
        natural[1] * y.or(x).unwrap_or(1.0),
    ];
    let is_visible = natural.iter().chain(&size).all(|side| *side > 0.0);
    is_visible.then(|| Picture {
        path: path.into(),
        bounds: [left, lower, right, upper],
        size,
    })
}
