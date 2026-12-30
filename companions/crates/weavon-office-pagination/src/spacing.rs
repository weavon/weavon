//! The space between two paragraphs, and the space at the top of a page.

/// The space of `w:beforeAutospacing` and `w:afterAutospacing`, in points.
const AUTO_SPACE: f64 = 14.0;
/// [`AUTO_SPACE`] with `w:doNotUseHTMLParagraphAutoSpacing`.
const FIXED_AUTO_SPACE: f64 = 5.0;

/// The page rules that a document asks for with the `compatibilityMode`
/// setting of `w:compat`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WordMode {
    /// A mode below 15, or a document that names no mode.
    #[default]
    Before2013,
    /// Mode 15 or higher.
    Since2013,
}

/// The settings of `w:compat` that change the page rules.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Compat {
    /// The page rules of the document.
    pub mode: WordMode,
    /// `w:doNotUseHTMLParagraphAutoSpacing`: the space after a paragraph and
    /// the space before the next one add up. Word otherwise uses the larger.
    pub no_html_spacing: bool,
}

impl Compat {
    /// The settings of a document with this `compatibilityMode` and this
    /// value of `w:doNotUseHTMLParagraphAutoSpacing`.
    pub const fn new(compatibility_mode: Option<u32>, no_html_spacing: bool) -> Self {
        let mode = match compatibility_mode {
            Some(15..) => WordMode::Since2013,
            _ => WordMode::Before2013,
        };
        Self {
            mode,
            no_html_spacing,
        }
    }
}

/// The value of `w:before` or `w:after`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Space {
    /// A length in points.
    Points(f64),
    /// `w:beforeAutospacing` or `w:afterAutospacing`.
    Auto,
}

impl Default for Space {
    fn default() -> Self {
        Self::Points(0.0)
    }
}

impl Space {
    fn points(self, compat: Compat) -> f64 {
        match self {
            Self::Points(points) => crate::length(points),
            Self::Auto if compat.no_html_spacing => FIXED_AUTO_SPACE,
            Self::Auto => AUTO_SPACE,
        }
    }
}

/// The paragraph style (`w:pStyle`), as a number that the caller chooses.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct StyleId(pub u32);

/// The list of a paragraph (`w:numId`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListId(pub u32);

/// The settings of a paragraph that set the space around it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ParagraphSpacing {
    /// `w:before`.
    pub before: Space,
    /// `w:after`.
    pub after: Space,
    /// `w:contextualSpacing`: the paragraph has no space of its own next to a
    /// paragraph of the same style.
    pub contextual: bool,
    /// The style that `contextual` compares.
    pub style: StyleId,
    /// The list of the paragraph. Two paragraphs of one list have no
    /// automatic space between them.
    pub list: Option<ListId>,
}

/// The space between a paragraph and what is above it, in points.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Gap {
    /// The part that belongs to the paragraph above. It stays on the page of
    /// that paragraph.
    pub after: f64,
    /// The part that the space before the paragraph adds.
    pub before: f64,
}

impl Gap {
    /// The full space.
    pub fn total(self) -> f64 {
        (crate::length(self.after) + crate::length(self.before)).min(f64::MAX)
    }
}

/// What is above a paragraph.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Above {
    /// The start of the document.
    #[default]
    DocumentStart,
    /// A paragraph on the same page.
    Paragraph(ParagraphSpacing),
    /// A table on the same page. A table has no space below it.
    Table,
    /// The top of a page that starts because the page before it is full.
    FullPage,
    /// The top of a page that `w:br w:type="page"` or `w:pageBreakBefore`
    /// starts, with the paragraph before the break.
    PageBreak(Option<ParagraphSpacing>),
    /// The top of a section, with the last paragraph of the section before it.
    Section(Option<ParagraphSpacing>),
}

impl Above {
    /// The space above the paragraph `next`.
    ///
    /// - Two paragraphs have the larger of the two spaces between them, or
    ///   the sum with [`Compat::no_html_spacing`].
    /// - The first paragraph of the document keeps a written space, and it
    ///   keeps an automatic space only with [`Compat::no_html_spacing`].
    /// - A full page drops the space.
    /// - A page break drops the space in [`WordMode::Since2013`]. In an
    ///   earlier mode, and at the top of a section in each mode, the
    ///   paragraph keeps the part that is larger than the space after the
    ///   paragraph before the break.
    pub fn gap(self, next: &ParagraphSpacing, compat: Compat) -> Gap {
        let own = |previous: Option<ParagraphSpacing>| {
            let before = previous.map_or_else(
                || next.before.points(compat),
                |previous| between(&previous, next, compat).before,
            );
            Gap { after: 0.0, before }
        };
        match self {
            Self::DocumentStart if next.before == Space::Auto && !compat.no_html_spacing => {
                Gap::default()
            }
            Self::DocumentStart | Self::Table => own(None),
            Self::Paragraph(previous) => between(&previous, next, compat),
            Self::FullPage => Gap::default(),
            Self::PageBreak(_) if compat.mode == WordMode::Since2013 => Gap::default(),
            Self::PageBreak(previous) | Self::Section(previous) => own(previous),
        }
    }

    /// The space above a table: the space after the paragraph above it.
    pub fn gap_to_table(self, compat: Compat) -> f64 {
        match self {
            Self::Paragraph(previous) => previous.after.points(compat),
            _ => 0.0,
        }
    }

    pub(crate) fn paragraph(self) -> Option<ParagraphSpacing> {
        match self {
            Self::Paragraph(spacing) => Some(spacing),
            Self::PageBreak(spacing) | Self::Section(spacing) => spacing,
            Self::DocumentStart | Self::Table | Self::FullPage => None,
        }
    }
}

fn between(previous: &ParagraphSpacing, next: &ParagraphSpacing, compat: Compat) -> Gap {
    let same_style = previous.style == next.style;
    let same_list = previous.list.is_some() && previous.list == next.list;
    let drops_auto = |space: Space| same_list && space == Space::Auto && !compat.no_html_spacing;

    let previous_after = previous.after.points(compat);
    let previous_contextual = previous.contextual && same_style;
    let after = if previous_contextual || drops_auto(previous.after) {
        0.0
    } else {
        previous_after
    };
    let before = if (next.contextual && same_style) || drops_auto(next.before) {
        0.0
    } else {
        next.before.points(compat)
    };
    // Contextual spacing removes the space of the paragraph above, but only
    // the part of the next space that is larger than it stays.
    let covered = if previous_contextual {
        previous_after
    } else {
        after
    };
    Gap {
        after,
        before: if compat.no_html_spacing {
            before
        } else {
            (before - covered).max(0.0)
        },
    }
}
