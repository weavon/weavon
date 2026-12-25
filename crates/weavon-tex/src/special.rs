//! The specials that describe the paper, a link, a destination or a picture.
//!
//! - `papersize=WIDTH,HEIGHT` is a special of dvips.
//! - [`postscript`](crate::postscript) reads the programs in PostScript and the
//!   pictures of dvips.
//! - `pdf:bann`, `pdf:eann`, `pdf:ann` and `pdf:dest` are specials of dvipdfmx.
//! - `html:<a href="...">`, `html:<a name="...">` and `html:</a>` are specials
//!   of HyperTeX.
//!
//! A link of the PDF mode has the same entries, so this module reads them too.

use std::rc::Rc;

use crate::color::color_of;
use crate::drawing::Color;
use crate::pdf::Anchor;
use crate::postscript::{Picture, postscript_mark, read_picture};
use crate::scaled::Scaled;
use crate::scan::UNITS;
use crate::ship::rounded;
use crate::values::{Value, all_values, entry};

/// The size of the paper.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paper {
    /// The size to the right.
    pub width: Scaled,
    /// The size down.
    pub height: Scaled,
}

/// The place that a [`Link`](crate::Link) opens.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Target {
    /// An address, for example `https://example.org`.
    Uri(Rc<str>),
    /// A place in this document.
    Destination(Place),
    /// A different file.
    File {
        /// The name of the file.
        path: Rc<str>,
        /// The place in the file.
        place: Option<Place>,
        /// Tells if a viewer opens a new window. `None` lets the viewer select.
        new_window: Option<bool>,
    },
    /// The start of an article thread.
    Thread {
        /// The name of the file, or `None` for this document.
        file: Option<Rc<str>>,
        /// The identifier of the thread.
        thread: Anchor,
    },
    /// The entries of a PDF dictionary with an action that the engine does not
    /// know, as the program wrote them.
    Action(Rc<str>),
}

/// A place in a document.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    /// The identifier of a [`Destination`](crate::Destination).
    Anchor(Anchor),
    /// A page.
    Page {
        /// The number of the page. The first page is 1.
        number: i32,
        /// The view in the language of PDF, for example `/Fit`.
        view: Rc<str>,
    },
}

impl From<&str> for Place {
    fn from(name: &str) -> Self {
        Place::Anchor(name.into())
    }
}

/// The line around the area of a [`Link`](crate::Link).
#[derive(Debug, Clone, PartialEq)]
pub struct Border {
    /// The width of the line in points of PDF.
    pub width: f32,
    /// The color of the line.
    pub color: Color,
    /// The form of the line.
    pub line: BorderLine,
}

/// The form of the line of a [`Border`].
#[derive(Debug, Clone, PartialEq)]
pub enum BorderLine {
    /// A line around the area.
    Solid,
    /// The lengths of a dash and of a space in turn, in points of PDF.
    Dashed(Rc<[f32]>),
    /// A line only at the lower side.
    Underline,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkForm {
    pub(crate) target: Target,
    pub(crate) border: Option<Border>,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Mark {
    Paper(Paper),
    /// `H.S` puts the lower left corner of the next link and the left side of
    /// the next destination at the current point.
    Start,
    /// `H.R` puts the upper right corner of the link and the upper side of the
    /// destination at the current point.
    End,
    /// `H.L` and `H.A` put the upper right corner of the link at this height
    /// above the current point. `H.A` also puts the upper side of the
    /// destination there.
    EndAbove {
        height: f64,
        moves_destination: bool,
    },
    Link(LinkForm),
    Destination(Rc<str>),
    OpenLink(LinkForm),
    CloseLink,
    LinkBox {
        form: LinkForm,
        width: Scaled,
        height: Scaled,
        depth: Scaled,
    },
    DestinationHere(Rc<str>),
    /// An anchor of HyperTeX with a target.
    OpenTarget(Target),
    /// An anchor of HyperTeX with a name.
    OpenName(Rc<str>),
    CloseAnchor,
    /// The address and the border of the next part of a link of breakurl.
    UrlAddress(Rc<str>),
    UrlBorder(Option<Border>),
    UrlStart,
    UrlEnd,
    UrlClose,
    Outline {
        title: Rc<str>,
        target: Target,
        count: i32,
    },
    /// The entries of the information dictionary.
    Information(Rc<str>),
    /// The entries of the catalog.
    Catalog(Rc<str>),
    /// The parts of the window and the place that a viewer shows first.
    FirstView {
        mode: Option<Rc<str>>,
        place: Option<Place>,
    },
    /// The new directions of `x` and `y`, which go right and up, around the
    /// current point.
    Directions {
        directions: [f64; 4],
        starts_scope: bool,
    },
    EndScope,
    Picture(Picture),
}

/// It limits the memory for the values of one special.
const MAX_SPECIAL_BYTES: usize = 1 << 16;

pub(crate) fn read_mark(text: &str) -> Option<Mark> {
    if text.len() > MAX_SPECIAL_BYTES {
        return None;
    }
    if let Some(sizes) = text.strip_prefix("papersize=") {
        let (width, height) = sizes.split_once(',')?;
        let [width, height] = [read_size(width)?, read_size(height)?];
        let is_paper = width.min(height) > Scaled::ZERO;
        return is_paper.then_some(Mark::Paper(Paper { width, height }));
    }
    if let Some(operation) = text.strip_prefix("pdf:") {
        return pdf_mark(operation.trim_ascii());
    }
    if let Some(tag) = text.strip_prefix("html:") {
        return html_mark(tag.trim_ascii());
    }
    if let Some(program) = text.strip_prefix("ps:") {
        return postscript_mark(program);
    }
    read_picture(text).map(Mark::Picture)
}

fn html_mark(tag: &str) -> Option<Mark> {
    if tag == "</a>" {
        return Some(Mark::CloseAnchor);
    }
    let attribute = tag.strip_prefix("<a ")?.strip_suffix('>')?;
    let (key, value) = attribute.trim_ascii().split_once('=')?;
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    match key {
        "name" => Some(Mark::OpenName(value.into())),
        "href" => Some(Mark::OpenTarget(match value.strip_prefix('#') {
            Some(name) => Target::Destination(name.into()),
            None => Target::Uri(value.into()),
        })),
        _ => None,
    }
}

fn pdf_mark(operation: &str) -> Option<Mark> {
    let name_end = operation.find(|ch: char| !ch.is_ascii_alphabetic());
    let (name, mut rest) = operation.split_at(name_end.unwrap_or(operation.len()));
    match name {
        "bann" | "bannot" | "beginann" => {
            let values = all_values(rest)?;
            link_form(values.first()?.as_dictionary()?).map(Mark::OpenLink)
        }
        "eann" | "eannot" | "endann" => Some(Mark::CloseLink),
        "ann" | "annot" | "annotate" | "annotation" => {
            let mut sizes = [Scaled::ZERO; 3];
            while let Some((key, after)) = rest.trim_ascii_start().split_once(' ')
                && let Some(place) = ["width", "height", "depth"]
                    .iter()
                    .position(|name| *name == key)
            {
                let after = after.trim_ascii_start();
                let end = after.find([' ', '<']).unwrap_or(after.len());
                sizes[place] = read_size(&after[..end])?;
                rest = &after[end..];
            }
            let [width, height, depth] = sizes;
            let form = link_form(all_values(rest)?.first()?.as_dictionary()?)?;
            Some(Mark::LinkBox {
                form,
                width,
                height,
                depth,
            })
        }
        "dest" => {
            let values = all_values(rest)?;
            values.first()?.to_text().map(Mark::DestinationHere)
        }
        _ => None,
    }
}

fn read_size(text: &str) -> Option<Scaled> {
    let text = text.trim_ascii();
    let (number, unit) = text.split_at(text.find(|ch: char| ch.is_ascii_alphabetic())?);
    let unit = unit.strip_prefix("true").unwrap_or(unit).trim_ascii();
    let points = match unit {
        "pt" => 1.0,
        _ => {
            let (_, numerator, denominator) = UNITS.iter().find(|(name, ..)| *name == unit)?;
            *numerator as f64 / *denominator as f64
        }
    };
    let size = number.trim_ascii().parse::<f64>().ok()? * points * 65_536.0;
    let is_size = size.abs() <= f64::from(Scaled::MAX.0);
    is_size.then(|| rounded(size))
}

pub(crate) fn link_form(values: &[Value]) -> Option<LinkForm> {
    if entry(values, &["Subtype"]) != Some(&Value::Name("Link")) {
        return None;
    }
    Some(LinkForm {
        target: target_of(values)?,
        border: border_of(values),
    })
}

/// Reads the place that an annotation opens.
pub(crate) fn target_of(values: &[Value]) -> Option<Target> {
    match entry(values, &["Action", "A"]) {
        Some(Value::Dictionary(action)) => action_target(action),
        // The operation `pdfmark` can have the entries of the action in the
        // list of the annotation.
        Some(Value::Name(kind)) => target_of_kind(kind, values),
        _ => place_of_values(values).map(Target::Destination),
    }
}

pub(crate) fn action_target(action: &[Value]) -> Option<Target> {
    match entry(action, &["S", "Subtype"]) {
        Some(Value::Name(kind)) => target_of_kind(kind, action),
        _ => entry(action, &["URI"])?.to_text().map(Target::Uri),
    }
}

fn target_of_kind(kind: &str, values: &[Value]) -> Option<Target> {
    let file = || {
        let file = entry(values, &["F", "File"])?;
        let path = match file.as_dictionary() {
            Some(names) => entry(names, &["UF", "F"])?,
            None => file,
        };
        path.to_text()
    };
    Some(match kind {
        "URI" => Target::Uri(entry(values, &["URI"])?.to_text()?),
        "GoTo" => Target::Destination(place_of_values(values)?),
        "GoToR" | "Launch" => Target::File {
            path: file()?,
            place: place_of_values(values),
            new_window: match entry(values, &["NewWindow"]) {
                Some(Value::Boolean(new_window)) => Some(*new_window),
                _ => None,
            },
        },
        _ => return None,
    })
}

pub(crate) fn place_of_values(values: &[Value]) -> Option<Place> {
    /// PDF counts the pages of a different file from zero.
    fn page_after(number: f64) -> i32 {
        (number as i32).saturating_add(1)
    }
    if let Some(Value::Number(number)) = entry(values, &["Page"]) {
        let view = match entry(values, &["View"]) {
            Some(Value::List(view)) => text_of_view(view),
            _ => "/Fit".into(),
        };
        return Some(Place::Page {
            number: *number as i32,
            view,
        });
    }
    match entry(values, &["Dest", "D"])? {
        Value::List(place) => match &place[..] {
            [Value::Number(number), view @ ..] => Some(Place::Page {
                number: page_after(*number),
                view: text_of_view(view),
            }),
            _ => None,
        },
        name => name.to_text().map(|name| Place::Anchor(Anchor::Name(name))),
    }
}

fn text_of_view(view: &[Value]) -> Rc<str> {
    let words = view.iter().map(|value| match value {
        Value::Name(name) => format!("/{name}"),
        Value::Number(number) => number.to_string(),
        _ => "null".to_owned(),
    });
    words.collect::<Vec<_>>().join(" ").into()
}

/// Reads the line around a link. A link of PDF has a black border of one point
/// when the program gives none.
pub(crate) fn border_of(values: &[Value]) -> Option<Border> {
    let list = |value: &Value| match value {
        Value::List(values) => {
            let numbers = values.iter().map_while(|value| match value {
                Value::Number(number) => Some(*number),
                _ => None,
            });
            numbers.collect()
        }
        _ => Vec::new(),
    };
    let mut width = 1.0;
    let mut line = BorderLine::Solid;
    if let Some(Value::List(border)) = entry(values, &["Border"])
        && let [_, _, Value::Number(asked), rest @ ..] = &border[..]
    {
        width = *asked as f32;
        line = dashes(&rest.first().map(list).unwrap_or_default());
    }
    if let Some(Value::Dictionary(style)) = entry(values, &["BS"]) {
        if let Some(Value::Number(asked)) = entry(style, &["W"]) {
            width = *asked as f32;
        }
        line = match entry(style, &["S"]) {
            Some(Value::Name("D")) => {
                let lengths = entry(style, &["D"]).map(list);
                dashes(&lengths.unwrap_or_else(|| vec![DEFAULT_DASH]))
            }
            Some(Value::Name("U")) => BorderLine::Underline,
            _ => BorderLine::Solid,
        };
    }
    let color = entry(values, &["Color", "C"]).map(list);
    let color = color.and_then(|numbers| color_of(&numbers));
    (width > 0.0).then(|| Border {
        width,
        color: color.unwrap_or(Color::BLACK),
        line,
    })
}

/// The dash of a border that asks for dashes and gives no lengths.
const DEFAULT_DASH: f64 = 3.0;

fn dashes(lengths: &[f64]) -> BorderLine {
    if !lengths.iter().any(|length| *length > 0.0) {
        return BorderLine::Solid;
    }
    // The lengths of an odd list change from a dash to a space each time that
    // the list starts again.
    let lengths = lengths.repeat(1 + lengths.len() % 2);
    BorderLine::Dashed(
        lengths
            .iter()
            .map(|length| length.max(0.0) as f32)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_of(entries: &str) -> Option<Target> {
        match read_mark(&format!("pdf:bann <</Subtype/Link{entries}>>"))? {
            Mark::OpenLink(form) => Some(form.target),
            _ => None,
        }
    }

    #[test]
    fn a_string_has_the_escapes_of_pdf() {
        for (value, address) in [
            ("(a(b)c)", "a(b)c"),
            (r"(a\(b\\c\)d)", r"a(b\c)d"),
            (r"(\101\1012\60)", "AA20"),
            ("(a\\\nb)", "ab"),
            ("(caf\u{e9})", "caf\u{e9}"),
            (r"(caf\351)", "caf\u{e9}"),
            (r"(caf\303\251)", "caf\u{e9}"),
            ("<61 62 6>", "ab`"),
            ("<4A4b>", "JK"),
        ] {
            let target = target_of(&format!("/A<</S/URI/URI {value}>>"));
            assert_eq!(target, Some(Target::Uri(address.into())), "{value}");
        }
        for value in ["(a", r"(a\", r"(a\)", "<6g>", "<61", "", "12", "[(a)]"] {
            let target = target_of(&format!("/A<</S/URI/URI {value}>>"));
            assert_eq!(target, None, "{value}");
        }
    }

    #[test]
    fn a_link_has_the_border_of_pdf() {
        let bordered = |width, color, line| Some(Border { width, color, line });
        let border = |width, color| bordered(width, color, BorderLine::Solid);
        let dashed = |lengths: &[f32]| {
            let line = BorderLine::Dashed(lengths.into());
            bordered(1.0, Color::BLACK, line)
        };
        for (entries, expected) in [
            ("", border(1.0, Color::BLACK)),
            ("/Border[0 0 0]", None),
            ("/Border[0 0 2]/C[0.5]", border(2.0, Color::Gray(0.5))),
            (
                "/Border[0 0 1[0 0]]/C[1 0 0]",
                border(1.0, Color::Rgb([1.0, 0.0, 0.0])),
            ),
            ("/Border[0 0 -1]", None),
            ("/Border[0 0 1[3 2]]", dashed(&[3.0, 2.0])),
            ("/Border[0 0 1[3]]", dashed(&[3.0, 3.0])),
            ("/BS<</S/D/W 1>>", dashed(&[3.0, 3.0])),
            ("/BS<</S/D/D[4 1]>>", dashed(&[4.0, 1.0])),
            (
                "/BS<</S/U/W 2>>",
                bordered(2.0, Color::BLACK, BorderLine::Underline),
            ),
            ("/BS<</W 0>>", None),
            ("/C[1 0]", border(1.0, Color::BLACK)),
        ] {
            let text = format!("pdf:ann <</Subtype/Link/Dest(a){entries}>>");
            let mark = Mark::LinkBox {
                form: LinkForm {
                    target: Target::Destination("a".into()),
                    border: expected,
                },
                width: Scaled::ZERO,
                height: Scaled::ZERO,
                depth: Scaled::ZERO,
            };
            assert_eq!(read_mark(&text), Some(mark), "{entries}");
        }
    }

    #[test]
    fn a_target_can_be_an_action_or_a_destination() {
        let page = |number, view: &str| Place::Page {
            number,
            view: view.into(),
        };
        let file = |place, new_window| {
            Some(Target::File {
                path: "b.pdf".into(),
                place,
                new_window,
            })
        };
        for (entries, target) in [
            ("/Dest/a", Some(Target::Destination("a".into()))),
            ("/Dest(a)", Some(Target::Destination("a".into()))),
            ("/A<</S/GoTo/D(a)>>", Some(Target::Destination("a".into()))),
            ("/A<</S/GoToR/D(a)/F(b.pdf)>>", file(Some("a".into()), None)),
            (
                "/A<</S/GoToR/D[3/XYZ null 5 0]/F<</F(b.pdf)>>/NewWindow true>>",
                file(Some(page(4, "/XYZ null 5 0")), Some(true)),
            ),
            ("/A<</S/Launch/F(b.pdf)>>", file(None, None)),
            ("/Dest[3 /Fit]", Some(Target::Destination(page(4, "/Fit")))),
            (
                "/A/GoToR/File(b.pdf)/Page 2/View[/FitH 7]",
                file(Some(page(2, "/FitH 7")), None),
            ),
            ("/A<</S/GoToR/D(a)>>", None),
            ("/A<</S/Named/N/NextPage>>", None),
            ("", None),
        ] {
            assert_eq!(target_of(entries), target, "{entries}");
        }
        let other = "pdf:bann <</Subtype/Text/Dest(a)>>";
        assert_eq!(read_mark(other), None);
    }

    #[test]
    fn a_paper_has_each_unit_of_tex() {
        let paper = |text: &str| match read_mark(&format!("papersize={text}")) {
            Some(Mark::Paper(Paper { width, height })) => Some((width.0, height.0)),
            _ => None,
        };
        assert_eq!(paper("1pt,1pc"), Some((65_536, 12 * 65_536)));
        assert_eq!(paper("1in, 2.54cm"), Some((4_736_287, 4_736_287)));
        assert_eq!(paper("72truebp,25.4 mm"), Some((4_736_287, 4_736_287)));
        for text in [
            "1pt",
            "1pt,",
            "1,1",
            "0pt,1pt",
            "-1pt,1pt",
            "1ex,1pt",
            "nanpt,1pt",
        ] {
            assert_eq!(paper(text), None, "{text}");
        }
        assert_eq!(paper("1e9in,1pt"), None);
    }

    #[test]
    fn deep_and_long_values_have_no_meaning() {
        let nested = |depth: usize| {
            let (open, close) = ("[".repeat(depth), "]".repeat(depth));
            read_mark(&format!(
                "pdf:bann <</Subtype/Link/Dest(a)/X{open}{close}>>"
            ))
        };
        assert!(nested(5).is_some());
        assert!(nested(8).is_none());
        assert!(nested(10_000).is_none());
        let name = |size: usize| read_mark(&format!("pdf:dest ({})", "a".repeat(size)));
        assert!(name(1_000).is_some());
        assert!(name(MAX_SPECIAL_BYTES).is_none());
    }
}
