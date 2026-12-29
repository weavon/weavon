//! Measures the layout and the content of a DOCX file.

mod story;
mod style;
mod xml;
mod zip;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub use story::{ApplicationPart, DocxTextUse, ParagraphUse, TextLength};
pub use style::{LineSpacing, StyleTypeface, TextLook, TypefaceClass};

use story::{Findings, Kind, Shown, Story, Walker};
use style::{Styles, Theme, font_table, is_on, twips};
use xml::{Namespace, Node};
use zip::Package;

use crate::error::{Budget, InspectError, Limits};
use crate::link;
use crate::role::TextRole;

const MAIN_PART: &str = "word/document.xml";
/// A file of the old binary format, and the container of a DOCX file with a password.
const COMPOUND_FILE: &[u8] = b"\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1";
/// `EncryptedPackage` in UTF-16, the stream that holds a DOCX file with a password.
const ENCRYPTED_PACKAGE: &[u8] = b"E\0n\0c\0r\0y\0p\0t\0e\0d\0P\0a\0c\0k\0a\0g\0e\0";

/// What a DOCX file has.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocxFacts {
    /// The size of the file, or `None` when only its parts are known.
    pub byte_len: Option<u64>,
    /// Whether a password encrypts the file. Then only the size is known too.
    pub is_encrypted: bool,
    /// Whether the settings lock the document against editing.
    pub is_locked: bool,
    /// The sections in reading order.
    pub sections: Vec<DocxSection>,
    /// The visible text by role, typeface, size, look and color.
    pub text: Vec<DocxTextUse>,
    /// The paragraphs by role and line spacing.
    pub paragraphs: Vec<ParagraphUse>,
    /// The typefaces that the styles name, also those of a style that no text uses.
    pub style_typefaces: Vec<StyleTypeface>,
    /// The font table. It can name a typeface that no text uses.
    pub font_table: BTreeMap<String, TypefaceClass>,
    /// The length of the text of each role.
    pub lengths: BTreeMap<TextRole, TextLength>,
    /// The deepest heading level, from 1. A document with no heading has 0.
    pub deepest_heading: u8,
    /// The figures.
    pub figures: usize,
    /// The part name and measured page of each raster picture at its size in the document.
    /// A count below the figure count means that some figures have no measurement.
    pub images: Vec<(String, crate::ImagePage)>,
    /// The tables.
    pub tables: usize,
    /// The footnotes.
    pub footnotes: usize,
    /// The endnotes.
    pub endnotes: usize,
    /// The tracked insertions, deletions, moves and format changes.
    pub tracked_changes: usize,
    /// The comments in the comments part, or `None` when the package has no such part. A part
    /// with no comment gives `Some(0)`.
    pub comments: Option<usize>,
    /// The content controls.
    pub content_controls: usize,
    /// The custom XML parts and the custom XML elements.
    pub custom_xml: usize,
    /// The names of the fields, in capitals.
    pub fields: BTreeSet<String>,
    /// The link targets on a computer or on a local network.
    pub local_links: Vec<String>,
    /// The bookmarks. The bookmark that Word keeps for the last cursor position does not count.
    pub bookmarks: usize,
    /// Whether a run with text has the hidden property.
    pub has_hidden_text: bool,
    /// How often each part of a patent application has its label.
    pub application_parts: BTreeMap<ApplicationPart, usize>,
    /// The language tag of most words, for example `en-US`.
    pub language: Option<String>,
    /// Whether left and right margins change sides on even pages.
    pub has_mirrored_margins: bool,
}

/// One section of a DOCX file. Lengths are in twentieths of a point.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocxSection {
    /// The page width and height, or `None` when the section has no complete `w:pgSz`.
    pub page_size: Option<(f64, f64)>,
    /// The margins, or `None` when the section has no complete `w:pgMar`.
    pub margins: Option<Margins>,
    /// The text columns.
    pub columns: usize,
    /// Whether the lines have numbers.
    pub has_line_numbers: bool,
    /// Whether the line numbers continue from page to page and from section to section.
    pub has_continuous_line_numbers: bool,
    /// Whether a header has text other than a page number.
    pub has_header: bool,
    /// Whether a footer has text other than a page number.
    pub has_footer: bool,
    /// Whether a header or a footer has a page number.
    pub has_page_number: bool,
}

/// Page margins in twentieths of a point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Margins {
    /// The top margin.
    pub top: f64,
    /// The bottom margin.
    pub bottom: f64,
    /// The left margin with the gutter. It is the inside margin when the margins are mirrored.
    pub left: f64,
    /// The right margin with the gutter of a right-to-left section.
    pub right: f64,
}

/// Measures a DOCX file.
///
/// # Errors
///
/// Returns [`InspectError`] when the bytes are not a DOCX file, when a part is damaged, or when
/// the file is over a limit.
pub fn inspect_docx(bytes: &[u8], limits: Limits) -> Result<DocxFacts, InspectError> {
    let byte_len = Some(bytes.len() as u64);
    if bytes.starts_with(COMPOUND_FILE) {
        let is_encrypted = bytes
            .windows(ENCRYPTED_PACKAGE.len())
            .any(|window| window == ENCRYPTED_PACKAGE);
        return if is_encrypted {
            Ok(DocxFacts {
                byte_len,
                is_encrypted,
                ..DocxFacts::default()
            })
        } else {
            Err(InspectError::UnknownFormat)
        };
    }
    if !bytes.starts_with(b"PK") {
        return Err(InspectError::UnknownFormat);
    }
    let budget = Budget::new(limits);
    let package = Package::open(bytes, &budget)?;
    let facts = inspect_package(&package, limits, &budget)?;
    Ok(DocxFacts { byte_len, ..facts })
}

/// Measures the parts of a DOCX file that a different reader took from the package. A part name
/// is a path such as `word/document.xml`.
///
/// # Errors
///
/// Returns the errors of [`inspect_docx`].
pub fn inspect_docx_parts<'a>(
    parts: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    limits: Limits,
) -> Result<DocxFacts, InspectError> {
    let budget = Budget::new(limits);
    inspect_package(&Package::from_parts(parts, &budget)?, limits, &budget)
}

/// Whether the bytes are a ZIP package or a compound file.
pub(crate) fn is_docx(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK") || bytes.starts_with(COMPOUND_FILE)
}

struct Relation {
    id: String,
    /// The last segment of the type, for example `hyperlink`.
    kind: String,
    /// The path of a part, or the address of an external target.
    target: String,
    is_external: bool,
}

struct Reader<'p, 'a> {
    package: &'p Package<'a>,
    limits: Limits,
    budget: &'p Budget,
}

impl<'a> Reader<'_, 'a> {
    fn picture(
        &self,
        name: &str,
        picture: &story::Picture,
    ) -> Result<Option<crate::ImagePage>, InspectError> {
        const UNITS_PER_INCH: f64 = 914_400.0;
        let Some(data) = self.package.read(name, self.budget)? else {
            return Ok(None);
        };
        let image = match crate::image_inspect::inspect_with_budget(&data, self.budget) {
            Ok(image) if image.image_count == 1 => image,
            Err(error @ InspectError::OverLimit(_)) => return Err(error),
            _ => return Ok(None),
        };
        let Some(mut page) = image.pages.into_iter().next() else {
            return Ok(None);
        };
        let Some((x, y)) = page.pixels else {
            return Ok(None);
        };
        let width = f64::from(picture.extent.0) / UNITS_PER_INCH;
        let height = f64::from(picture.extent.1) / UNITS_PER_INCH;
        let dpi = (
            f64::from(x) * picture.visible.0 / width,
            f64::from(y) * picture.visible.1 / height,
        );
        if !dpi.0.is_finite() || !dpi.1.is_finite() {
            return Ok(None);
        }
        page.dpi = Some(dpi);
        page.print_size = Some((
            width * crate::geometry::POINTS_PER_INCH,
            height * crate::geometry::POINTS_PER_INCH,
        ));
        Ok(Some(page))
    }

    fn source(&self, name: &str) -> Result<Option<Cow<'a, str>>, InspectError> {
        let Some(bytes) = self.package.read(name, self.budget)? else {
            return Ok(None);
        };
        Ok(Some(match bytes {
            Cow::Borrowed(bytes) => xml::decode(bytes)?,
            Cow::Owned(bytes) => Cow::Owned(xml::decode(&bytes)?.into_owned()),
        }))
    }

    fn with<T>(
        &self,
        name: &str,
        read: impl FnOnce(&Node<'_>) -> T,
    ) -> Result<Option<T>, InspectError> {
        self.source(name)?
            .map(|source| {
                let root = xml::parse(&source, self.limits.depth, self.budget)?;
                Ok(read(&root))
            })
            .transpose()
    }

    /// The relations of a part. The empty name is the package.
    fn relations(&self, part: &str) -> Result<Vec<Relation>, InspectError> {
        let (folder, file) = part.rsplit_once('/').unwrap_or(("", part));
        let separator = if folder.is_empty() { "" } else { "/" };
        let name = format!("{folder}{separator}_rels/{file}.rels");
        let relations = self.with(&name, |root| {
            root.nodes()
                .filter(|node| node.namespace == Namespace::PackageRelationship)
                .map(|node| {
                    let field = |name| node.attribute(Namespace::None, name).unwrap_or_default();
                    let is_external = field("TargetMode") == "External";
                    let target = field("Target");
                    Relation {
                        id: field("Id").to_owned(),
                        kind: field("Type")
                            .rsplit('/')
                            .next()
                            .unwrap_or_default()
                            .to_owned(),
                        target: if is_external {
                            target.to_owned()
                        } else {
                            join(folder, target)
                        },
                        is_external,
                    }
                })
                .collect()
        })?;
        Ok(relations.unwrap_or_default())
    }
}

/// Resolves the path of a part against the folder of its source.
fn join(folder: &str, target: &str) -> String {
    let base = if target.starts_with('/') { "" } else { folder };
    let mut path: Vec<&str> = Vec::new();
    for segment in base.split('/').chain(target.split('/')) {
        match segment {
            "" | "." => {}
            ".." => {
                path.pop();
            }
            segment => path.push(segment),
        }
    }
    path.join("/")
}

/// The elements that count wherever they are.
#[derive(Debug, Default)]
struct Census {
    tracked_changes: usize,
    content_controls: usize,
    custom_xml: usize,
    bookmarks: usize,
}

impl Census {
    fn count(&mut self, root: &Node<'_>) {
        root.walk(&mut |node| match node.word() {
            "ins" | "del" | "moveFrom" | "moveTo" | "cellIns" | "cellDel" | "cellMerge"
            | "rPrChange" | "pPrChange" | "sectPrChange" | "tblPrChange" | "tblPrExChange"
            | "tblGridChange" | "trPrChange" | "tcPrChange" | "numberingChange" => {
                self.tracked_changes += 1;
            }
            "sdt" => self.content_controls += 1,
            "customXml" => self.custom_xml += 1,
            "bookmarkStart" if node.get("name") != Some("_GoBack") => self.bookmarks += 1,
            _ => {}
        });
    }
}

fn inspect_package(
    package: &Package<'_>,
    limits: Limits,
    budget: &Budget,
) -> Result<DocxFacts, InspectError> {
    let reader = Reader {
        package,
        limits,
        budget,
    };
    let main = reader
        .relations("")?
        .into_iter()
        .find(|relation| relation.kind == "officeDocument")
        .map_or_else(|| MAIN_PART.to_owned(), |relation| relation.target);
    let relations = reader.relations(&main)?;
    let part = |kind: &str, default: &'static str| {
        relations
            .iter()
            .find(|relation| relation.kind == kind && !relation.is_external)
            .map(|relation| relation.target.as_str())
            .or(relations.is_empty().then_some(default))
    };
    let theme = match part("theme", "word/theme/theme1.xml") {
        Some(name) => reader.with(name, Theme::read)?.unwrap_or_default(),
        None => Theme::default(),
    };
    let styles = match part("styles", "word/styles.xml") {
        Some(name) => reader
            .with(name, |root| Styles::read(root, &theme, limits.depth))?
            .transpose()?
            .unwrap_or_default(),
        None => Styles::default(),
    };
    let fonts = match part("fontTable", "word/fontTable.xml") {
        Some(name) => reader.with(name, font_table)?.unwrap_or_default(),
        None => BTreeMap::new(),
    };
    let comments = match part("comments", "word/comments.xml") {
        Some(name) => reader.with(name, |root| {
            root.nodes().filter(|node| node.word() == "comment").count()
        })?,
        None => None,
    };
    let settings = match part("settings", "word/settings.xml") {
        Some(name) => reader.with(name, Settings::read)?.unwrap_or_default(),
        None => Settings::default(),
    };

    let mut findings = Findings::default();
    let mut census = Census::default();
    let mut shown: BTreeMap<&str, Shown> = BTreeMap::new();
    let mut local_links = Vec::new();
    let stories = relations
        .iter()
        .filter(|relation| !relation.is_external)
        .filter_map(|relation| {
            let kind = match relation.kind.as_str() {
                "footnotes" => Kind::Footnotes,
                "endnotes" => Kind::Endnotes,
                "header" | "footer" => Kind::HeaderOrFooter,
                _ => return None,
            };
            let part = relation.target.as_str();
            Some((relation.id.as_str(), Story { kind, part }))
        });
    let body = Story {
        kind: Kind::Body,
        part: &main,
    };
    let mut raw_sections = Vec::new();
    let mut images = Vec::new();
    for (id, story) in [("", body)].into_iter().chain(stories) {
        let seen = reader
            .with(story.part, |root| {
                let content = if story.kind == Kind::Body {
                    if root.word() != "document" {
                        return Err(InspectError::Damaged("the main document root"));
                    }
                    let body = root
                        .child("body")
                        .ok_or(InspectError::Damaged("the document body"))?;
                    current_sections(body, settings.has_top_gutter, &mut raw_sections);
                    body
                } else {
                    root
                };
                census.count(content);
                Ok(Walker::new(&styles, &theme, &mut findings, story).run(content))
            })?
            .transpose()?;
        match seen {
            Some(seen) => {
                shown.insert(id, seen);
            }
            None if story.kind == Kind::Body => {
                return Err(InspectError::Damaged("it has no main document part"));
            }
            None => {}
        }
        let related;
        let links = if story.kind == Kind::Body {
            &relations
        } else {
            related = reader.relations(story.part)?;
            &related
        };
        let targets: BTreeMap<_, _> = links
            .iter()
            .filter(|link| link.kind == "image" && !link.is_external)
            .map(|link| (link.id.as_str(), link.target.as_str()))
            .collect();
        for picture in findings.pictures.drain(..) {
            if let Some(name) = targets.get(picture.id.as_str())
                && let Some(page) = reader.picture(name, &picture)?
            {
                images.push(((*name).to_owned(), page));
            }
        }
        let links = links
            .iter()
            .filter(|link| link.kind == "hyperlink" && link.is_external)
            .map(|link| link.target.clone());
        local_links.extend(links.filter(|target| link::is_local(target)));
    }
    let field_links = findings.field_links.into_iter();
    local_links.extend(field_links.filter(|target| link::is_local(target)));

    let custom_parts = package
        .names()
        .filter(|name| name.starts_with("customxml/") && !name.contains("/_rels/"))
        .count();
    let most_words = findings
        .languages
        .into_iter()
        .max_by_key(|(_, words)| *words);
    Ok(DocxFacts {
        byte_len: None,
        is_encrypted: false,
        is_locked: settings.is_locked,
        sections: sections(raw_sections, &shown),
        text: findings.text.into_iter().collect(),
        paragraphs: findings.paragraphs.into_iter().collect(),
        style_typefaces: styles.typefaces,
        font_table: fonts,
        lengths: findings.lengths,
        deepest_heading: findings.deepest_heading,
        figures: findings.figures,
        images,
        tables: findings.tables,
        footnotes: findings.footnotes.len(),
        endnotes: findings.endnotes.len(),
        tracked_changes: census.tracked_changes,
        comments,
        content_controls: census.content_controls,
        custom_xml: census.custom_xml + custom_parts,
        fields: findings.fields,
        local_links,
        bookmarks: census.bookmarks,
        has_hidden_text: findings.has_hidden_text,
        application_parts: findings.application_parts,
        language: most_words.map(|(language, _)| language),
        has_mirrored_margins: settings.has_mirrored_margins,
    })
}

#[derive(Debug, Default)]
struct Settings {
    is_locked: bool,
    has_mirrored_margins: bool,
    has_top_gutter: bool,
}

impl Settings {
    fn read(root: &Node<'_>) -> Self {
        let is_set = |name: &str| root.child(name).is_some_and(is_on);
        let is_enforced = root
            .child("documentProtection")
            .and_then(|protection| protection.get("enforcement"))
            .is_some_and(|value| matches!(value, "1" | "true" | "on"));
        Self {
            is_locked: is_enforced || root.child("writeProtection").is_some(),
            has_mirrored_margins: is_set("mirrorMargins"),
            has_top_gutter: is_set("gutterAtTop"),
        }
    }
}

/// A section with the identifiers of its own headers and footers.
#[derive(Debug, Default)]
struct RawSection {
    section: DocxSection,
    /// The identifiers by element name and type, for example `headerReference` and `first`.
    references: Vec<((bool, String), String)>,
}

fn current_sections(node: &Node<'_>, top: bool, out: &mut Vec<RawSection>) {
    for child in node.nodes() {
        match child.word() {
            "sectPr" => out.push(RawSection::read(child, top)),
            "del" | "moveFrom" | "pPrChange" | "sectPrChange" => {}
            _ if child.namespace == Namespace::Compatibility && child.name == "Fallback" => {}
            _ => current_sections(child, top, out),
        }
    }
}

impl RawSection {
    fn read(node: &Node<'_>, has_top_gutter: bool) -> Self {
        let length = |node: &Node<'_>, name: &str| node.get(name).and_then(twips);
        let mut raw = Self::default();
        raw.section.columns = 1;
        let is_right_to_left = node.child("bidi").is_some_and(is_on);
        for child in node.nodes() {
            match child.word() {
                "pgSz" => {
                    raw.section.page_size = length(child, "w")
                        .zip(length(child, "h"))
                        .filter(|(width, height)| *width > 0.0 && *height > 0.0);
                }
                "pgMar" => {
                    let gutter = match child.get("gutter") {
                        Some(value) => {
                            let Some(gutter) = twips(value) else {
                                continue;
                            };
                            gutter
                        }
                        None => 0.0,
                    };
                    let edges = ["top", "bottom", "left", "right"].map(|edge| length(child, edge));
                    if let [Some(top), Some(bottom), Some(left), Some(right)] = edges
                        && left >= 0.0
                        && right >= 0.0
                        && gutter >= 0.0
                        && (top.abs().max(left).max(right) + gutter).is_finite()
                    {
                        let at = |is_here: bool| if is_here { gutter } else { 0.0 };
                        raw.section.margins = Some(Margins {
                            // A negative top or bottom margin is exact, and its size counts.
                            top: top.abs() + at(has_top_gutter),
                            bottom: bottom.abs(),
                            left: left + at(!has_top_gutter && !is_right_to_left),
                            right: right + at(!has_top_gutter && is_right_to_left),
                        });
                    }
                }
                "cols" => {
                    let own = child.nodes().filter(|node| node.word() == "col").count();
                    let count = child.get("num").and_then(|count| count.parse().ok());
                    raw.section.columns = count.unwrap_or(1).max(own).max(1);
                }
                "lnNumType" => {
                    raw.section.has_line_numbers =
                        child.get("countBy").is_some_and(|count| count != "0");
                    raw.section.has_continuous_line_numbers =
                        raw.section.has_line_numbers && child.get("restart") == Some("continuous");
                }
                name @ ("headerReference" | "footerReference") => {
                    let kind = child.get("type").unwrap_or("default").to_owned();
                    let id = child.attribute(Namespace::Relationship, "id");
                    raw.references.push((
                        (name == "headerReference", kind),
                        id.unwrap_or_default().to_owned(),
                    ));
                }
                _ => {}
            }
        }
        raw
    }
}

/// Gives each section its headers and footers. A section with none takes those of the section
/// before it.
fn sections(raw: Vec<RawSection>, shown: &BTreeMap<&str, Shown>) -> Vec<DocxSection> {
    let mut current: BTreeMap<(bool, String), String> = BTreeMap::new();
    raw.into_iter()
        .map(|raw| {
            current.extend(raw.references);
            let mut section = raw.section;
            for ((is_header, _), id) in &current {
                let seen = shown.get(id.as_str()).copied().unwrap_or_default();
                if *is_header {
                    section.has_header |= seen.has_text;
                } else {
                    section.has_footer |= seen.has_text;
                }
                section.has_page_number |= seen.has_page_number;
            }
            section
        })
        .collect()
}
