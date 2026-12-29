//! Takes the look of a reference document, and gives it to a document.
//!
//! [`StyleProfile::read`] finds the look that the pages of the reference show: its
//! styles, with the direct formats that most of its text has, its page, its
//! headers and footers, its tables and its lists. [`StyleProfile::apply`] gives
//! this look to a [`SceneDoc`]. The body text of the reference is not a part of
//! the profile.

mod apply;
mod facts;
mod format;
mod import;
mod roles;
mod sheet;
mod story;
mod tables;
mod usage;

use std::error::Error;
use std::fmt;

use crate::model::{
    DocSettings, HeaderSet, List, ListDef, Media, Role, RunProps, SectionProps, Style, StyleId,
    StyleKind, StyleSheet, ThemePart,
};
use crate::xml_read::{Node, Ns, XmlError, document};
use format::ThemeFonts;
use roles::Roles;
use sheet::Lists;
use story::{SectionUse, StoryReader};
use usage::Scanner;

/// The parts of a reference DOCX file. The caller opens the ZIP archive and
/// follows the relationships of the main document.
#[derive(Debug, Clone, Default)]
pub struct LikeSource<'a> {
    /// The part `word/styles.xml`.
    pub styles: &'a str,
    /// The part `word/document.xml`.
    pub document: &'a str,
    /// The part `word/theme/theme1.xml`.
    pub theme: Option<&'a str>,
    /// The part `word/numbering.xml`.
    pub numbering: Option<&'a str>,
    /// The part `word/settings.xml`.
    pub settings: Option<&'a str>,
    /// The headers and the footers.
    pub headers: Vec<StoryPart<'a>>,
}

/// A header or a footer of a reference file.
#[derive(Debug, Clone, Default)]
pub struct StoryPart<'a> {
    /// The relationship of the main document to the part, for example `rId7`.
    pub relationship: &'a str,
    /// The XML of the part.
    pub xml: &'a str,
    /// The images of the part: the relationship of the part to each one, and the
    /// bytes of the file.
    pub images: Vec<(&'a str, &'a [u8])>,
}

/// The look of a reference document.
#[derive(Debug, Clone, PartialEq)]
pub struct StyleProfile {
    /// The styles, with the style of each role that the reference has.
    pub styles: StyleSheet,
    /// The style of the text in the header row of a table, when it is not that of
    /// the other rows.
    pub table_heading: Option<StyleId>,
    /// The lists that the styles refer to, for example for numbered headings.
    pub lists: Vec<List>,
    /// The definitions of `lists`.
    pub list_defs: Vec<ListDef>,
    /// The bullet list that most items are in.
    pub bullets: Option<ListDef>,
    /// The numbered list that most items are in.
    pub numbers: Option<ListDef>,
    /// The page, the margins, the columns, the headers and the footers of the
    /// section with the most text.
    pub section: SectionProps,
    /// The settings.
    pub settings: DocSettings,
    /// The images of the headers and footers.
    pub media: Vec<Media>,
    /// The theme.
    pub theme: Option<ThemePart>,
    /// What the profile does not have.
    pub losses: Vec<LikeLoss>,
}

/// Something of a reference document that its profile does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LikeLoss {
    /// The source has no part for a header or a footer.
    HeaderPartMissing {
        /// The relationship of the document.
        relationship: String,
    },
    /// The source has no image for a picture in a header, or the image has a
    /// format that Word does not show.
    HeaderImageMissing {
        /// The relationship of the header.
        relationship: String,
    },
    /// A drawing in a header that is not a picture, for example a text box.
    HeaderShapeDropped,
    /// A field in a header that reads something the new document does not have.
    HeaderFieldDropped {
        /// The name of the field.
        field: String,
    },
    /// The theme refers to an image.
    ThemeDropped,
    /// A style names a font of the theme, and the theme has no such font.
    ThemeFontMissing,
}

impl fmt::Display for LikeLoss {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::HeaderPartMissing { relationship } => {
                write!(f, "the header or footer {relationship} is missing")
            }
            Self::HeaderImageMissing { relationship } => {
                write!(
                    f,
                    "the image {relationship} of a header or footer is missing"
                )
            }
            Self::HeaderShapeDropped => f.write_str("a shape of a header or footer is left out"),
            Self::HeaderFieldDropped { field } => {
                write!(f, "the field {field} of a header or footer is left out")
            }
            Self::ThemeDropped => f.write_str("the theme is left out, because it has an image"),
            Self::ThemeFontMissing => f.write_str("a font of the theme has no name"),
        }
    }
}

/// A part of a reference document that is not the XML of Word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LikeError {
    part: String,
    source: XmlError,
}

impl LikeError {
    /// The name of the part.
    pub fn part(&self) -> &str {
        &self.part
    }
}

impl fmt::Display for LikeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.part, self.source)
    }
}

impl Error for LikeError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        Some(&self.source)
    }
}

/// Names the part of an error.
fn of_part(part: &str) -> impl Fn(XmlError) -> LikeError + '_ {
    move |source| LikeError {
        part: part.to_owned(),
        source,
    }
}

/// Reads a part of WordprocessingML with its root element.
fn word_part<'a>(xml: &'a str, name: &str) -> Result<Node<'a>, LikeError> {
    let part = format!("word/{name}.xml");
    let root = document(xml).map_err(of_part(&part))?;
    if root.element.is(Ns::Word, name) {
        Ok(root)
    } else {
        let error = XmlError::at_start("the root element is not that of the part");
        Err(of_part(&part)(error))
    }
}

impl StyleProfile {
    /// Finds the look of a reference document.
    ///
    /// # Errors
    ///
    /// Gives an error for a part that is not the XML of Word.
    pub fn read(source: &LikeSource<'_>) -> Result<Self, LikeError> {
        let mut ids = std::collections::BTreeSet::new();
        for part in &source.headers {
            if part.relationship.trim().is_empty() || !ids.insert(part.relationship) {
                return Err(of_part("word/_rels/document.xml.rels")(XmlError::at_start(
                    "missing or duplicate relationship ID",
                )));
            }
        }
        let mut losses = Vec::new();
        let settings = source.settings.map(|xml| word_part(xml, "settings"));
        let settings = settings.transpose()?;
        let languages = settings
            .as_ref()
            .and_then(|root| root.child("themeFontLang"));
        let (doc_settings, gutter_at_top) = match &settings {
            Some(root) => sheet::settings(root),
            None => sheet::settings_of_no_part(),
        };
        let theme_part = "word/theme/theme1.xml";
        let (fonts, theme) = match source.theme {
            Some(xml) => {
                let root = document(xml).map_err(of_part(theme_part))?;
                let theme = ThemePart::new(xml).ok();
                if theme.is_none() {
                    losses.push(LikeLoss::ThemeDropped);
                }
                (
                    ThemeFonts::read(&root, languages.map(|node| &node.element)),
                    theme,
                )
            }
            None => (ThemeFonts::default(), None),
        };
        let lists = match source.numbering {
            Some(xml) => Lists::read(&word_part(xml, "numbering")?, &fonts),
            None => Lists::default(),
        };
        let root = word_part(source.styles, "styles")?;
        let (mut sheet, is_complete) = sheet::styles(&root, &fonts, &lists);
        if !is_complete {
            losses.push(LikeLoss::ThemeFontMissing);
        }
        let default = with_default(&mut sheet);
        let scanner = Scanner {
            sheet: &sheet,
            theme: &fonts,
            lists: &lists,
            default: &default,
        };
        let usage = scanner
            .scan(source.document)
            .map_err(of_part("word/document.xml"))?;

        let main = main_section(&usage.sections);
        let mut section = main.props;
        section.margins.gutter_at_top = gutter_at_top;
        let mut reader = StoryReader {
            parts: &source.headers,
            theme: &fonts,
            media: Vec::new(),
            losses,
            width: section.text_width(),
        };
        for (mut ids, role, set) in [
            (main.headers, Role::Header, &mut section.headers),
            (main.footers, Role::Footer, &mut section.footers),
        ] {
            let [_, first, even] = &mut ids;
            if !section.title_page {
                *first = None;
            }
            if !doc_settings.even_and_odd_headers {
                *even = None;
            }
            *set = reader.set(&ids, role)?;
            for blocks in set.each_mut().into_iter().flatten() {
                facts::state(&sheet, blocks, &RunProps::default());
            }
        }
        let (media, losses) = (reader.media, reader.losses);

        let cells = usage.tables.iter().flat_map(|table| &table.rows).flatten();
        let paragraphs = cells
            .flat_map(|cell| &cell.paragraphs)
            .chain(&usage.paragraphs);
        let mut roles = Roles {
            sheet,
            lists: &lists,
            used: paragraphs
                .map(|paragraph| paragraph.style.clone())
                .collect(),
        };
        roles.find(&usage.paragraphs);
        let table_heading = roles.find_tables(&usage.tables);
        let [bullets, numbers] = roles.find_lists(&usage);
        let mut styles = roles.sheet;
        facts::remove(&mut styles);
        let (mut bullets, mut numbers, mut list_defs) = (bullets, numbers, lists.defs);
        for def in list_defs.iter_mut().chain(&mut bullets).chain(&mut numbers) {
            for level in &mut def.levels {
                facts::clear(&mut level.para, &mut level.run);
            }
        }
        Ok(Self {
            styles,
            table_heading,
            bullets,
            numbers,
            lists: lists.lists,
            list_defs,
            section,
            settings: doc_settings,
            media,
            theme,
            losses,
        })
    }

    /// Whether the reference has a header or a footer.
    fn has_headers(&self) -> bool {
        let has = |set: &HeaderSet| set.each().iter().any(|(_, story)| story.is_some());
        has(&self.section.headers) || has(&self.section.footers)
    }
}

/// The default paragraph style. A sheet that has none gets one.
fn with_default(sheet: &mut StyleSheet) -> StyleId {
    if let Some(style) = sheet.default_style(&StyleKind::PARAGRAPH) {
        return style.id.clone();
    }
    let mut style = match sheet.named(&["Normal"]) {
        Some(style) => style.clone(),
        None => Style::new(
            sheet.free_id("Normal").as_str(),
            "Normal",
            StyleKind::PARAGRAPH,
        ),
    };
    style.default = true;
    let id = style.id.clone();
    match sheet.get_mut(&id) {
        Some(place) => *place = style,
        None => sheet.styles.push(style),
    }
    id
}

/// The section with the most text. A section with no header has the header of the
/// section before it.
fn main_section(sections: &[SectionUse]) -> SectionUse {
    let mut main = SectionUse::default();
    let mut before = SectionUse::default();
    for (at, section) in sections.iter().enumerate() {
        let mut section = section.clone();
        let pairs = section.headers.iter_mut().zip(&before.headers);
        let footers = section.footers.iter_mut().zip(&before.footers);
        for (own, before) in pairs.chain(footers) {
            if own.is_none() {
                own.clone_from(before);
            }
        }
        if at == 0 || section.weight >= main.weight {
            main = section.clone();
        }
        before = section;
    }
    main
}
