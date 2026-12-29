//! Sections: the size of a page, its body between the header and the footer,
//! and the page where a section starts.

/// Where a section starts (`w:sectPr/w:type`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SectionStart {
    /// On the next page.
    #[default]
    NextPage,
    /// On the same page. A section with another page size starts on the next
    /// page.
    Continuous,
    /// On the next page with an even number.
    EvenPage,
    /// On the next page with an odd number.
    OddPage,
}

/// The header and the footer that a page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageKind {
    /// The first page of a section with `w:titlePg`.
    First,
    /// An even page of a document with `w:evenAndOddHeaders`.
    Even,
    /// Each other page.
    Default,
}

/// How far the headers or the footers of a section reach into the page.
///
/// Each value is the distance from the edge of the page to the inner end of
/// the header or the footer: `w:header` or `w:footer` plus its height. Use
/// zero when there is no header or footer.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct StoryEnds {
    /// The header or the footer of a normal page.
    pub default: f64,
    /// The one of the first page. `None` without `w:titlePg`.
    pub first: Option<f64>,
    /// The one of even pages. `None` without `w:evenAndOddHeaders`.
    pub even: Option<f64>,
}

impl StoryEnds {
    fn of(self, kind: PageKind) -> f64 {
        match kind {
            PageKind::First => self.first,
            PageKind::Even => self.even,
            PageKind::Default => None,
        }
        .unwrap_or(self.default)
    }
}

/// The page of a section (`w:pgSz` and `w:pgMar`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PageSetup {
    /// The width of the page.
    pub width: f64,
    /// The height of the page.
    pub height: f64,
    /// `w:top`. A header that is higher moves the body down. With a negative
    /// value the body starts at this distance and the header does not move it.
    pub top: f64,
    /// `w:bottom`, with the same rules for the footer.
    pub bottom: f64,
    /// The ends of the headers, from the top of the page.
    pub headers: StoryEnds,
    /// The ends of the footers, from the bottom of the page.
    pub footers: StoryEnds,
}

/// The part of a page that holds the text, from the top of the page.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Body {
    /// The top of the body.
    pub top: f64,
    /// The bottom of the body. Footnotes are above it.
    pub bottom: f64,
}

impl PageSetup {
    /// The kind of a page with this number. `first` tells whether it is the
    /// first page of the section.
    pub fn kind(&self, number: u32, first: bool) -> PageKind {
        if first && (self.headers.first.is_some() || self.footers.first.is_some()) {
            PageKind::First
        } else if self.has_even_pages() && number.is_multiple_of(2) {
            PageKind::Even
        } else {
            PageKind::Default
        }
    }

    /// The body of a page of this kind.
    pub fn body(&self, kind: PageKind) -> Body {
        let inset = |margin: f64, story: f64| {
            if margin.is_finite() && margin < 0.0 {
                -margin
            } else {
                crate::length(margin).max(crate::length(story))
            }
        };
        let height = crate::length(self.height);
        let top = inset(self.top, self.headers.of(kind)).min(height);
        Body {
            top,
            bottom: (height - inset(self.bottom, self.footers.of(kind))).max(top),
        }
    }

    pub(crate) fn has_even_pages(&self) -> bool {
        self.headers.even.is_some() || self.footers.even.is_some()
    }

    pub(crate) fn same_size(&self, other: &Self) -> bool {
        crate::length(self.width) == crate::length(other.width)
            && crate::length(self.height) == crate::length(other.height)
    }
}

/// A section of the document.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Section {
    /// Where the section starts. The first section of a document starts on
    /// the first page.
    pub start: SectionStart,
    /// The page of the section.
    pub page: PageSetup,
    /// The number of the first page (`w:pgNumType/@w:start`). `None` when the
    /// numbers continue.
    pub first_number: Option<u32>,
}

impl Section {
    /// Tells whether a blank page comes before a first page with the number
    /// `number`, when `previous` is the number of the page before it.
    pub(crate) fn needs_blank_page(&self, number: u32, previous: u32) -> bool {
        let even = number.is_multiple_of(2);
        let restarts_on_same_side = self.page.has_even_pages()
            && self.first_number.is_some()
            && even == previous.is_multiple_of(2);
        restarts_on_same_side
            || match self.start {
                SectionStart::EvenPage => !even,
                SectionStart::OddPage => even,
                SectionStart::NextPage | SectionStart::Continuous => false,
            }
    }
}
