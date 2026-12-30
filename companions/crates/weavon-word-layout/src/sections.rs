use super::*;
use crate::xml::{El, Parts};
use weavon_office_layout_rules::{
    numbers::NumberFormat,
    sections_headers::{
        ColumnSpec, Columns, GutterSide, HeaderKind, PageSetup, SectionPage, SectionStart,
        header_kind, section_page_with_facing_pages,
    },
    units::Twips,
};

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Area {
    pub left: i64,
    pub right: i64,
    /// The top in points. A scaled point is too coarse for the 600 dpi grid.
    pub top: f64,
    /// The bottom in points.
    pub bottom: f64,
    pub page_width: i64,
    pub page_height: i64,
}
impl Area {
    pub fn width(self) -> i64 {
        (self.right - self.left).max(1)
    }
}
#[derive(Default)]
pub(crate) struct Section<'a> {
    pub setup: PageSetup,
    pub first: bool,
    count: usize,
    space: Twips,
    cols: BoundedVec<ColumnSpec>,
    title: bool,
    even: bool,
    rtl: bool,
    refs: [[Option<&'a str>; 3]; 2],
    kind: SectionStart,
    pub restart: Option<i64>,
    pub format: NumberFormat,
}
/// The `w:sectPr` of each section of the body in document order.
pub(crate) fn sections<'a>(body: El<'a>, f: &mut Fuel) -> Result<Vec<El<'a>>> {
    fn collect<'a>(parent: El<'a>, out: &mut BoundedVec<El<'a>>, f: &mut Fuel) -> Result<()> {
        nested(f, |f| {
            for e in parent.children() {
                f.step(1)?;
                match e.name() {
                    "p" if e.child("pPr").child("sectPr").present() => {
                        out.push(e.child("pPr").child("sectPr"), f)?
                    }
                    "sdt" | "sdtContent" | "customXml" | "ins" | "moveTo" => collect(e, out, f)?,
                    "AlternateContent" => collect(e.alternate(f)?, out, f)?,
                    _ => {}
                }
            }
            Ok(())
        })
    }
    let mut out = BoundedVec::new();
    collect(body, &mut out, f)?;
    out.push(body.child("sectPr"), f)?;
    Ok(out.into_vec())
}
impl<'a> Section<'a> {
    pub fn set(&mut self, e: El<'a>, parts: &'a Parts<'a>, f: &mut Fuel) -> Result<()> {
        let m = e.child("pgMar");
        let size = e.child("pgSz");
        let settings = parts.shared("settings");
        let length = |e: El<'_>, key, default| Twips(e.twips(key).unwrap_or(default));
        self.setup = PageSetup {
            width: length(size, "w", 12240),
            height: length(size, "h", 15840),
            left: length(m, "left", 1440),
            right: length(m, "right", 1440),
            top: length(m, "top", 1440),
            bottom: length(m, "bottom", 1440),
            header: length(m, "header", 720),
            footer: length(m, "footer", 720),
            gutter: length(m, "gutter", 0),
            gutter_side: if settings.child("gutterAtTop").on() {
                GutterSide::Top
            } else if e.child("rtlGutter").on() {
                GutterSide::Right
            } else {
                GutterSide::default()
            },
            mirrored: settings.child("mirrorMargins").on(),
        };
        if self.setup.width.0 <= 0 || self.setup.height.0 <= 0 {
            return Err(WordLayoutError::Invalid("page size"));
        }
        self.first = true;
        self.title = e.child("titlePg").on();
        self.even = settings.child("evenAndOddHeaders").on();
        self.rtl = e.child("bidi").on();
        let numbers = e.child("pgNumType");
        self.restart = numbers
            .attr("start")
            .and_then(|v| v.parse::<i32>().ok())
            .map(i64::from);
        self.format = numbers
            .attr("fmt")
            .and_then(NumberFormat::from_name)
            .unwrap_or_default();
        self.kind = match e.child("type").val() {
            Some("continuous") => SectionStart::Continuous,
            Some("evenPage") => SectionStart::EvenPage,
            Some("oddPage") => SectionStart::OddPage,
            Some("nextColumn") => SectionStart::NextColumn,
            _ => SectionStart::NextPage,
        };
        let cols = e.child("cols");
        self.count = cols.num("num", 1).clamp(1, 45) as usize;
        self.space = length(cols, "space", 720);
        self.cols = BoundedVec::new();
        if !cols.flag("equalWidth", true) {
            for col in cols.children().take(45) {
                f.step(1)?;
                self.cols.push(
                    ColumnSpec {
                        width: length(col, "w", 0),
                        space: length(col, "space", 0),
                    },
                    f,
                )?;
            }
            if !self.cols.is_empty() {
                self.count = self.cols.len();
            }
        }
        for link in e.children() {
            f.step(1)?;
            let dest = match link.name() {
                "headerReference" => 0,
                "footerReference" => 1,
                _ => continue,
            };
            let slot = match link.attr("type") {
                Some("first") => 1,
                Some("even") => 2,
                _ => 0,
            };
            if let Some(id) = link.attr("id") {
                self.refs[dest][slot] = parts.target(parts.main, id);
            }
        }
        Ok(())
    }
    /// The parts of the header and the footer of the page with this number.
    pub fn stories(&self, number: i64) -> [Option<&'a str>; 2] {
        let slot = match header_kind(self.title, self.even, self.first, number) {
            HeaderKind::First => 1,
            HeaderKind::Even => 2,
            HeaderKind::Default => 0,
        };
        [self.refs[0][slot], self.refs[1][slot]]
    }
    /// Where the section starts after a page with the number `last` and the size `old`.
    pub fn first_page(&self, last: i64, old: (Twips, Twips)) -> SectionPage {
        let same_size = old == (self.setup.width, self.setup.height);
        let facing = self.even || self.setup.mirrored;
        section_page_with_facing_pages(self.kind, last, self.restart, same_size, facing)
    }
    pub fn starts_in_column(&self) -> bool {
        self.kind == SectionStart::NextColumn
    }
    /// The number of columns when they have one width.
    pub fn equal_columns(&self) -> usize {
        if self.cols.is_empty() { self.count } else { 1 }
    }
    pub fn column(&self, index: usize, number: i64, heights: [i64; 2]) -> Option<Area> {
        if index >= self.count {
            return None;
        }
        let body = self
            .setup
            .body(number % 2 == 0, as_tw(heights[0]), as_tw(heights[1]));
        let cols = if self.cols.is_empty() {
            Columns::Equal {
                count: self.count,
                space: self.space,
            }
        } else {
            Columns::Own(&self.cols)
        };
        let col = cols.column(index, body.width(), self.rtl)?;
        let left = tw((body.left + col.left).0);
        Some(Area {
            left,
            right: left + tw(col.width.0),
            top: exact_pts(body.top),
            bottom: exact_pts(body.bottom),
            page_width: tw(self.setup.width.0),
            page_height: tw(self.setup.height.0),
        })
    }
}
