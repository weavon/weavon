//! The parts of a PDF file that do not belong to one page.

use std::collections::BTreeMap;
use std::rc::Rc;

use crate::engine::{Engine, Run};
use crate::pdf::node::Action;
use crate::primitives::PdfMode;
use crate::special::Target;
use crate::token::TokenList;
use crate::values::{Value, all_values, entry, first_value, text_of};

/// The identifier of a destination or of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Anchor {
    /// A name.
    Name(Rc<str>),
    /// A number, which is larger than zero.
    Number(i32),
}

impl From<&str> for Anchor {
    fn from(name: &str) -> Self {
        Anchor::Name(name.into())
    }
}

/// One entry of the outline tree, which a viewer shows at the side of the
/// pages.
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    /// The text of the entry.
    pub title: Rc<str>,
    /// The place that the entry opens.
    pub target: Target,
    /// The number of entries around this entry.
    pub level: usize,
    /// Tells if a viewer shows the entries of this entry at the start.
    pub is_open: bool,
    /// The entries that the program adds to the dictionary.
    pub attributes: Rc<str>,
}

/// An object that the program writes itself, with `\pdfobj`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfObject {
    /// The value, the data of the stream, or the name of a file with them.
    pub contents: Rc<str>,
    /// The entries of the dictionary when the object is a stream.
    pub stream: Option<Rc<str>>,
    /// Tells if `contents` is the name of a file.
    pub is_file: bool,
}

/// The parts of a PDF file that do not belong to one page.
///
/// A text has entries of a PDF dictionary, as the program wrote them. In the
/// DVI mode, [`Engine::display_pages`] finds the outlines, the information and
/// the catalog in the specials of hyperref.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Document {
    /// The entries of the information dictionary, from `\pdfinfo`.
    pub info: String,
    /// The entries of the catalog, from `\pdfcatalog`.
    pub catalog: String,
    /// The entries of the name dictionary, from `\pdfnames`.
    pub names: String,
    /// The entries of the trailer, from `\pdftrailer`.
    pub trailer: String,
    /// The seed of the file identifier, from `\pdftrailerid`.
    pub trailer_id: Option<Rc<str>>,
    /// The place that a viewer shows first.
    pub open_action: Option<Target>,
    /// The outlines in the order of the program. The entries of an outline
    /// follow it.
    pub outlines: Vec<Outline>,
    /// The objects that a page or `\immediate` used, by number. The texts of
    /// the program name an object with the reference `7 0 R`.
    pub objects: BTreeMap<i32, PdfObject>,
    /// The font map files, from `\pdfmapfile`.
    pub map_files: Vec<Rc<str>>,
    /// The lines for the font map, from `\pdfmapline`.
    pub map_lines: Vec<Rc<str>>,
    /// The numbers of entries that the open outlines still need.
    open_outlines: Vec<u32>,
}

impl Document {
    /// Returns a text of the information dictionary, for example of `Title`.
    pub fn info_text(&self, name: &str) -> Option<Rc<str>> {
        let values = all_values(&self.info)?;
        entry(&values, &[name])?.to_text()
    }

    pub(crate) fn push_outline(
        &mut self,
        title: Rc<str>,
        target: Target,
        count: i32,
        attributes: Rc<str>,
    ) {
        while let Some(0) = self.open_outlines.last() {
            self.open_outlines.pop();
        }
        if let Some(left) = self.open_outlines.last_mut() {
            *left -= 1;
        }
        self.outlines.push(Outline {
            title,
            target,
            level: self.open_outlines.len(),
            is_open: count >= 0,
            attributes,
        });
        self.open_outlines.push(count.unsigned_abs());
    }
}

/// Reads a title, which has the escapes of a PDF string.
fn title_of(text: &str) -> Rc<str> {
    match first_value(&format!("({text})")) {
        Some(Value::Text(title)) => title.into(),
        _ => text_of(text.as_bytes().to_vec()).into(),
    }
}

impl Engine<'_> {
    pub(crate) fn add_document_text(&mut self, command: PdfMode, text: Rc<str>) -> Run<()> {
        let document = &mut self.pdf.document;
        let entries = match command {
            PdfMode::Info => &mut document.info,
            PdfMode::Catalog => &mut document.catalog,
            PdfMode::Names => &mut document.names,
            PdfMode::Trailer => &mut document.trailer,
            PdfMode::TrailerId => {
                document.trailer_id = Some(text);
                return Ok(());
            }
            PdfMode::MapFile => {
                document.map_files.push(text);
                return self.add_output(size_of::<Rc<str>>());
            }
            PdfMode::MapLine => {
                document.map_lines.push(text);
                return self.add_output(size_of::<Rc<str>>());
            }
            _ => return Ok(()),
        };
        entries.push_str(&text);
        entries.push('\n');
        self.add_output(1)
    }

    pub(super) fn add_outline(
        &mut self,
        attributes: &TokenList,
        action: &Action,
        count: i32,
        title: &TokenList,
    ) -> Run<()> {
        let target = self.link_form(&TokenList::default(), action)?.target;
        let title = self.host_text(title)?;
        let attributes = self.host_text(attributes)?;
        self.push_outline(title_of(&title), target, count, attributes)
    }

    pub(crate) fn push_outline(
        &mut self,
        title: Rc<str>,
        target: Target,
        count: i32,
        attributes: Rc<str>,
    ) -> Run<()> {
        self.add_output(size_of::<Outline>() + title.len() + attributes.len())?;
        let document = &mut self.pdf.document;
        document.push_outline(title, target, count, attributes);
        Ok(())
    }
}
