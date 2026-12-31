//! The print setup, the print areas, and the headers of a sheet.

use std::num::NonZeroU16;

use weavon_scene::{
    Baseline, BreakKind, FieldKind, FontFace, Orientation, PageMargins, PageOrder, PageSetup,
    PageSize, Paragraph, PositiveLength, Run, RunFormat, RunKind, Scale, SheetHeaders, SheetPage,
    SheetScaling, StoryId, Strike, Underline, UnderlineStyle,
};

use super::styles::{all_scripts, font_size};
use super::*;

/// A paper size in millimetres, as units of 0.025 mm.
const fn mm(width: u16, height: u16) -> (u16, u16) {
    (width * 40, height * 40)
}

/// A paper size in eighths of an inch.
const fn inch(width: u16, height: u16) -> (u16, u16) {
    (width * 127, height * 127)
}

/// The sizes of the paper codes from 1 (`pageSetup/@paperSize`). The codes 12
/// and 13 have the JIS sizes of the paper codes of Windows.
const PAPER: [(u16, u16); 43] = [
    inch(68, 88),
    inch(68, 88),
    inch(88, 136),
    inch(136, 88),
    inch(68, 112),
    inch(44, 68),
    inch(58, 84),
    mm(297, 420),
    mm(210, 297),
    mm(210, 297),
    mm(148, 210),
    mm(257, 364),
    mm(182, 257),
    inch(68, 104),
    (8600, 11_000),
    inch(80, 112),
    inch(88, 136),
    inch(68, 88),
    inch(31, 71),
    inch(33, 76),
    inch(36, 83),
    inch(38, 88),
    inch(40, 92),
    inch(136, 176),
    inch(176, 272),
    inch(272, 352),
    mm(110, 220),
    mm(162, 229),
    mm(324, 458),
    mm(229, 324),
    mm(114, 162),
    mm(114, 229),
    mm(250, 353),
    mm(176, 250),
    mm(176, 125),
    mm(110, 230),
    inch(31, 60),
    inch(29, 52),
    inch(119, 88),
    inch(68, 96),
    inch(68, 104),
    mm(250, 353),
    mm(100, 148),
];

fn paper(code: u32) -> Option<(u16, u16)> {
    let (width, height) = PAPER.get((code as usize).checked_sub(1)?)?;
    Some((*width, *height))
}

/// A page side in units of 0.025 mm.
fn side(units: u16) -> Option<PositiveLength> {
    PositiveLength::new(Length::emu(u64::from(units) * 900)?)
}

/// A length such as `210mm` or `8.5in` (`ST_PositiveUniversalMeasure`).
fn measure(text: &str) -> Option<PositiveLength> {
    let number = text.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let scale = match text.strip_prefix(number)? {
        "mm" => 72.0 / 25.4,
        "cm" => 72.0 / 2.54,
        "in" => 72.0,
        "pt" => 1.0,
        "pc" | "pi" => 12.0,
        _ => return None,
    };
    PositiveLength::new(points(weavon_data::parse_f64(number)? * scale))
}

#[cold]
#[inline(never)]
fn page_setup(setup: Option<&XmlElement>, margins: PageMargins) -> PageSetup {
    let attr = |name| setup.and_then(|setup| setup.attr_unqualified(name));
    let mut size = PageSetup::default().size();
    let custom = |name| attr(name).and_then(measure);
    let sides = custom("paperWidth").zip(custom("paperHeight")).or_else(|| {
        let (width, height) = paper(attr_u32(setup?, "paperSize")?)?;
        side(width).zip(side(height))
    });
    if let Some((width, height)) = sides {
        size = PageSize::new(width, height);
    }
    let orientation = if attr("orientation") == Some("landscape") {
        size = PageSize::new(size.height, size.width);
        Orientation::Landscape
    } else {
        Orientation::Portrait
    };
    PageSetup::new(size, margins, orientation)
}

#[cold]
#[inline(never)]
fn scaling(setup: Option<&XmlElement>, fits: bool) -> SheetScaling {
    let pages = |name| {
        let count = setup.and_then(|setup| attr_u32(setup, name)).unwrap_or(1);
        NonZeroU16::new(count.min(u32::from(u16::MAX)) as u16)
    };
    if fits {
        return SheetScaling::Fit {
            width: pages("fitToWidth"),
            height: pages("fitToHeight"),
        };
    }
    let percent = setup.and_then(|setup| attr_u32(setup, "scale"));
    SheetScaling::Scale {
        scale: percent
            .filter(|percent| (10..=400).contains(percent))
            .and_then(|percent| Scale::new(percent * 1000))
            .unwrap_or_default(),
    }
}

impl SceneFill {
    #[cold]
    #[inline(never)]
    pub(super) fn page(&mut self, sheet: &Sheet<'_>, section: &mut SheetSection) -> Result<()> {
        let ns = self.ns.clone();
        let child = |name| sheet.root.child(&ns, name);
        let page = &mut section.page;
        let mut margins = *SheetPage::default().setup.margins();
        if let Some(from) = child("pageMargins") {
            let inches = |name| Some(points(attr_f64(from, name)? * 72.0));
            margins.top = inches("top").map_or(margins.top, Into::into);
            margins.bottom = inches("bottom").map_or(margins.bottom, Into::into);
            margins.left = inches("left").unwrap_or(margins.left);
            margins.right = inches("right").unwrap_or(margins.right);
            margins.header = inches("header").unwrap_or(margins.header);
            margins.footer = inches("footer").unwrap_or(margins.footer);
        }
        let setup = child("pageSetup");
        page.setup = page_setup(setup, margins);
        let fits = child("sheetPr")
            .and_then(|properties| properties.child(&ns, "pageSetUpPr"))
            .is_some_and(|properties| flag(properties, "fitToPage"));
        page.scaling = scaling(setup, fits);
        if let Some(setup) = setup {
            if setup.attr_unqualified("pageOrder") == Some("overThenDown") {
                page.order = PageOrder::OverThenDown;
            }
            page.black_and_white = flag(setup, "blackAndWhite");
            page.first_page =
                attr_u32(setup, "firstPageNumber").filter(|_| flag(setup, "useFirstPageNumber"));
        }
        if let Some(options) = child("printOptions") {
            page.center_h = flag(options, "horizontalCentered");
            page.center_v = flag(options, "verticalCentered");
            page.gridlines = flag(options, "gridLines");
            page.headings = flag(options, "headings");
        }
        section.right_to_left = child("sheetViews")
            .and_then(|views| views.child(&ns, "sheetView"))
            .is_some_and(|view| flag(view, "rightToLeft"));
        if let Some(from) = child("headerFooter") {
            page.fixed_headers = from
                .attr_unqualified("scaleWithDoc")
                .and_then(parse_excel_bool)
                == Some(false);
            page.headers = self.headers(from, sheet.name, true)?;
            page.footers = self.headers(from, sheet.name, false)?;
        }
        for name in self.names.iter().filter(|name| name.sheet == sheet.index) {
            // A name with a formula, such as `OFFSET(...)`, has no fixed areas.
            let Some(areas) = areas(&name.text).collect::<Option<Vec<_>>>() else {
                continue;
            };
            self.budget.take(areas.len(), size_of::<CellRange>())?;
            if !name.is_titles {
                section.print_areas = areas;
                continue;
            }
            for area in areas {
                if (area.cols.first().get(), area.cols.last().get()) == (0, LAST_COL) {
                    section.title_rows = Some(area.rows);
                } else if (area.rows.first().get(), area.rows.last().get()) == (0, LAST_ROW) {
                    section.title_cols = Some(area.cols);
                }
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn headers(&mut self, from: &XmlElement, name: &str, top: bool) -> Result<SheetHeaders> {
        let mut headers = SheetHeaders::default();
        for (page, needs) in [
            (if top { "oddHeader" } else { "oddFooter" }, None),
            (
                if top { "firstHeader" } else { "firstFooter" },
                Some("differentFirst"),
            ),
            (
                if top { "evenHeader" } else { "evenFooter" },
                Some("differentOddEven"),
            ),
        ] {
            if needs.is_some_and(|needs| !flag(from, needs)) {
                continue;
            }
            let code = from.child(&self.ns, page).map(XmlElement::text);
            let parts = self.header_parts(code.as_deref().unwrap_or_default(), name)?;
            for (runs, set) in
                parts
                    .into_iter()
                    .zip([&mut headers.left, &mut headers.center, &mut headers.right])
            {
                // An empty first or even part takes the place of the default.
                if runs.is_empty() && needs.is_none() {
                    continue;
                }
                let story = self.header_story(runs, top)?;
                *match needs {
                    None => &mut set.default,
                    Some("differentFirst") => &mut set.first,
                    Some(_) => &mut set.even,
                } = Some(story);
            }
        }
        Ok(headers)
    }

    fn header_story(&mut self, runs: Vec<Run>, top: bool) -> Result<StoryId> {
        let story = if top {
            self.b.header()?
        } else {
            self.b.footer()?
        };
        let defaults = self.b.current_defaults();
        let mut para = Paragraph::new(defaults.para, defaults.run);
        para.runs = runs;
        self.b.para(story, para)?;
        Ok(story)
    }

    /// Reads the left, the centre and the right part of a header
    /// (ECMA-376 18.3.1.46).
    #[cold]
    #[inline(never)]
    fn header_parts(&mut self, code: &str, name: &str) -> Result<[Vec<Run>; 3]> {
        let mut parts = HeaderParts {
            runs: Default::default(),
            part: 1,
            format: self.styles.base_font().clone(),
            text: String::new(),
        };
        let mut rest = code;
        while let Some(c) = rest.chars().next() {
            rest = rest.at(c.len_utf8()..);
            if c == '\n' {
                parts.push(
                    self,
                    Some(RunKind::Break {
                        kind: BreakKind::Line,
                    }),
                )?;
                continue;
            }
            let Some(code) = rest.chars().next().filter(|_| c == '&') else {
                if c != '\r' {
                    parts.text.push(c);
                }
                continue;
            };
            let after = rest.at(code.len_utf8()..);
            let mut next = after;
            let field = match code {
                '&' => {
                    parts.text.push('&');
                    None
                }
                'P' | 'N' => {
                    // The model has no offset for a page number, such as `&P+1`.
                    let digits = after.trim_start_matches(['+', '-']);
                    if digits.len() < after.len()
                        && digits.starts_with(|c: char| c.is_ascii_digit())
                    {
                        next = digits.trim_start_matches(|c: char| c.is_ascii_digit());
                    }
                    Some(if code == 'P' {
                        ("PAGE", FieldKind::Page)
                    } else {
                        ("NUMPAGES", FieldKind::NumPages)
                    })
                }
                'D' => Some(("DATE", FieldKind::Other)),
                'T' => Some(("TIME", FieldKind::Other)),
                'F' => Some(("FILENAME", FieldKind::Other)),
                'Z' => Some(("FILEPATH", FieldKind::Other)),
                'A' => {
                    self.budget.take(1, name.len())?;
                    parts.text.push_str(name);
                    None
                }
                'G' => None,
                _ => {
                    parts.push(self, None)?;
                    next = parts.switch(self, code, rest)?;
                    None
                }
            };
            if let Some((instruction, kind)) = field {
                let instruction = text_from(instruction);
                parts.push(self, Some(RunKind::FieldBegin { instruction, kind }))?;
                parts.push(self, Some(RunKind::FieldEnd))?;
            }
            rest = next;
        }
        parts.push(self, None)?;
        Ok(parts.runs)
    }
}

struct HeaderParts {
    runs: [Vec<Run>; 3],
    part: usize,
    format: RunFormat,
    text: String,
}

impl HeaderParts {
    fn push(&mut self, fill: &mut SceneFill, kind: Option<RunKind>) -> Result<()> {
        let text = std::mem::take(&mut self.text);
        let text = (!text.is_empty()).then(|| RunKind::Text {
            text: text_owned(text),
        });
        for kind in text.into_iter().chain(kind) {
            fill.budget.take(1, size_of::<Run>())?;
            let format = fill.b.run_format(self.format.clone())?;
            self.runs.at_mut(self.part).push(Run::new(kind, format));
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn switch<'c>(&mut self, fill: &mut SceneFill, code: char, rest: &'c str) -> Result<&'c str> {
        let after = rest.at(code.len_utf8()..);
        let format = &mut self.format;
        match code {
            'L' | 'C' | 'R' => {
                self.part = match code {
                    'L' => 0,
                    'C' => 1,
                    _ => 2,
                };
                *format = fill.styles.base_font().clone();
            }
            'B' => format.bold ^= true,
            'I' => format.italic ^= true,
            'S' => {
                format.strike = match format.strike {
                    Strike::None => Strike::Single,
                    _ => Strike::None,
                }
            }
            'U' | 'E' => {
                let mut line = Underline::default();
                if code == 'E' {
                    line.style = UnderlineStyle::Double;
                }
                format.underline = match format.underline {
                    None => Some(line),
                    Some(_) => None,
                };
            }
            'X' | 'Y' => {
                let wanted = if code == 'X' {
                    Baseline::Super
                } else {
                    Baseline::Sub
                };
                format.baseline = if format.baseline == wanted {
                    Baseline::Normal
                } else {
                    wanted
                };
            }
            '"' => {
                let inner = after.split('"').next().unwrap_or_default();
                let (name, style) = inner.split_once(',').unwrap_or((inner, ""));
                if !matches!(name, "" | "-" | "+") {
                    let font = fill.b.font(FontFace::new(text_from(name)))?;
                    all_scripts(&mut format.fonts, font);
                }
                format.bold = style.contains("Bold");
                format.italic = style.contains("Italic") || style.contains("Oblique");
                return Ok(after.get(inner.len() + 1..).unwrap_or_default());
            }
            'K' => {
                if let Some(color) = after.get(..6).and_then(|hex| fill.styles.header_color(hex)) {
                    format.color = color;
                    return Ok(after.at(6..));
                }
            }
            '0'..='9' => {
                let end = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                let digits = rest.strip_suffix(end).unwrap_or_default();
                font_size(format, weavon_data::parse_f64(digits));
                return Ok(end);
            }
            _ => {}
        }
        Ok(after)
    }
}
