//! The PDF mode of pdfTeX, which a positive `\pdfoutput` selects. The commands
//! make nodes and objects ([`scan`]), and `\shipout` changes the nodes into the
//! parts of a page ([`ship`]).

mod document;
mod image;
mod literal;
mod node;
mod pages;
mod query;
mod random;
mod scan;
mod ship;

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::rc::Rc;

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::node::{BoxRef, Held, Rule};
use crate::primitives::IntParam;
use crate::scaled::Scaled;
use crate::ship::Item;
use crate::store::Value;
use crate::token::{Name, Token, TokenList};

pub use document::{Anchor, Document, Outline, PdfObject};
pub(crate) use image::BIG_POINT;
pub use image::{Image, ImageKind};
pub(crate) use node::{Late, LiteralMode, PdfNode};
pub(crate) use random::Random;
pub(crate) use scan::size_of_box;
pub(crate) use ship::{OpenLink, PageMark};

/// The contents of `\pdfobj`.
#[derive(Debug)]
pub(crate) struct Object {
    pub(crate) text: TokenList,
    /// The entries of the dictionary when the object is a stream.
    stream: Option<TokenList>,
    is_file: bool,
}

#[derive(Debug)]
pub(crate) struct Form {
    /// The number of the form in the order of the program.
    name: i32,
    boxed: BoxRef,
    attributes: TokenList,
    resources: TokenList,
}

/// A form after its first use on a page.
#[derive(Debug)]
pub(crate) struct ShippedForm {
    pub(crate) items: MeteredVec<Item>,
    pub(crate) size: Rule,
    name: i32,
    level: usize,
    pub(crate) attributes: Rc<str>,
    pub(crate) resources: Rc<str>,
}

/// What an object number of the PDF file names.
#[derive(Debug)]
enum Entry {
    /// An object with no contents that a command can use.
    Other,
    Reserved,
    Object(Held<Object>),
    Form(Held<Form>),
    ShippedForm(Held<ShippedForm>),
    /// An image, and its size on a page.
    Image(Held<(Rc<Image>, Rule)>),
}

#[derive(Debug)]
struct ColorStack {
    starts_page: bool,
    mode: LiteralMode,
    /// The values of the pages and the values of the forms.
    values: [StackValues; 2],
}

impl ColorStack {
    fn new(starts_page: bool, mode: LiteralMode, first: &TokenList, meter: &Meter) -> Self {
        let values = || StackValues {
            current: first.clone(),
            outer: MeteredVec::new(meter),
        };
        ColorStack {
            starts_page,
            mode,
            values: [values(), values()],
        }
    }
}

#[derive(Debug)]
struct StackValues {
    current: TokenList,
    outer: MeteredVec<TokenList>,
}

/// The values of the queries such as `\pdflastximage`.
#[derive(Debug, Default)]
pub(crate) struct LastNumbers {
    pub(crate) object: i32,
    pub(crate) form: i32,
    pub(crate) image: i32,
    pub(crate) image_pages: i32,
    pub(crate) image_depth: i32,
    pub(crate) annotation: i32,
    pub(crate) link: i32,
    pub(crate) return_value: i32,
}

#[derive(Debug)]
pub(crate) struct PdfState {
    /// The first page fixes the kind of the output.
    makes_pdf: Option<bool>,
    /// The entry at the index 0 has the number 1.
    entries: MeteredVec<Entry>,
    pub(crate) last: LastNumbers,
    form_count: i32,
    stacks: MeteredVec<ColorStack>,
    /// The objects of the pages that `\pdfpageref` names.
    page_objects: BTreeMap<i32, i32>,
    font_objects: BTreeMap<u32, i32>,
    /// The names that `\pdfprimitive` made, by the number of the primitive.
    primitives: BTreeMap<u16, Name>,
    /// The forms that a page or a form uses and that have no contents yet.
    waiting_forms: VecDeque<i32>,
    links: MeteredVec<OpenLink>,
    link_count: u32,
    has_running_links: bool,
    destinations: HashSet<Anchor>,
    /// The height of the last page.
    pub(crate) page_height: Scaled,
    pub(crate) random: Random,
    pub(crate) document: Document,
}

impl PdfState {
    pub(crate) fn new(meter: &Meter) -> Run<Self> {
        let black: Vec<Token> = "0 g 0 G".chars().map(Token::of_text).collect();
        let black = TokenList::new(&black, meter)?;
        let mut stacks = MeteredVec::new(meter);
        stacks.push(ColorStack::new(true, LiteralMode::Direct, &black, meter))?;
        Ok(PdfState {
            makes_pdf: None,
            entries: MeteredVec::new(meter),
            last: LastNumbers::default(),
            form_count: 0,
            stacks,
            page_objects: BTreeMap::new(),
            font_objects: BTreeMap::new(),
            primitives: BTreeMap::new(),
            waiting_forms: VecDeque::new(),
            links: MeteredVec::new(meter),
            link_count: 0,
            has_running_links: true,
            destinations: HashSet::new(),
            page_height: Scaled::ZERO,
            random: Random::new(0),
            document: Document::default(),
        })
    }

    /// Tells if a format can leave out the state.
    pub(crate) fn is_new(&self) -> bool {
        self.entries.is_empty() && self.stacks.len() == 1 && self.document == Document::default()
    }

    fn entry(&self, number: i32) -> Option<&Entry> {
        self.entries.get(index_of(number)?)
    }

    pub(crate) fn object(&self, number: i32) -> Option<&Object> {
        match self.entry(number)? {
            Entry::Object(object) => Some(object),
            _ => None,
        }
    }

    pub(crate) fn form(&self, number: i32) -> Option<&Held<ShippedForm>> {
        match self.entry(number)? {
            Entry::ShippedForm(form) => Some(form),
            _ => None,
        }
    }

    fn add(&mut self, entry: Entry) -> Run<i32> {
        self.entries.push(entry)?;
        Ok(self.entries.len() as i32)
    }

    fn replace(&mut self, number: i32, entry: Entry) {
        if let Some(old) = index_of(number).and_then(|index| self.entries.get_mut(index)) {
            *old = entry;
        }
    }
}

fn index_of(number: i32) -> Option<usize> {
    usize::try_from(number).ok()?.checked_sub(1)
}

impl Engine<'_> {
    pub(crate) fn makes_pdf(&self) -> bool {
        let asked = self.vars.int(IntParam::PdfOutput) > 0;
        self.pdf.makes_pdf.unwrap_or(asked)
    }

    /// Fixes the kind of the output. A later change of `\pdfoutput` has no
    /// effect.
    pub(crate) fn fix_output(&mut self) -> Run<bool> {
        let asked = self.vars.int(IntParam::PdfOutput);
        let fixed = *self.pdf.makes_pdf.get_or_insert(asked > 0);
        if fixed != (asked > 0) {
            self.report(Problem::LatePdfOutput, asked.to_string())?;
            let value = Value::Int(i32::from(fixed));
            self.vars.set(IntParam::PdfOutput.into(), value, true)?;
        }
        Ok(fixed)
    }

    /// Returns the object of a page for `\pdfpageref`.
    pub(crate) fn page_object(&mut self, page: i32) -> Run<i32> {
        if let Some(object) = self.pdf.page_objects.get(&page) {
            return Ok(*object);
        }
        let object = self.pdf.add(Entry::Other)?;
        self.pdf.page_objects.insert(page, object);
        Ok(object)
    }

    pub(crate) fn font_object(&mut self, font: u32) -> Run<i32> {
        if let Some(object) = self.pdf.font_objects.get(&font) {
            return Ok(*object);
        }
        let object = self.pdf.add(Entry::Other)?;
        self.pdf.font_objects.insert(font, object);
        Ok(object)
    }

    /// The texts and the outlines of the PDF file that do not belong to a
    /// page. They are complete after the last page.
    pub fn document(&self) -> &Document {
        &self.pdf.document
    }
}
