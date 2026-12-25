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
use crate::format::{FormatError, Formatted, Reader, Stored, Writer, require};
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

#[derive(Debug)]
pub(crate) struct Object {
    pub(crate) text: TokenList,
    stream: Option<TokenList>,
    is_file: bool,
}

#[derive(Debug)]
pub(crate) struct Form {
    /// The number that `\pdfxformname` gives.
    name: i32,
    boxed: BoxRef,
    attributes: TokenList,
    resources: TokenList,
}

#[derive(Debug)]
pub(crate) struct ShippedForm {
    pub(crate) items: MeteredVec<Item>,
    pub(crate) size: Rule,
    name: i32,
    level: usize,
    pub(crate) attributes: Rc<str>,
    pub(crate) resources: Rc<str>,
}

#[derive(Debug)]
enum Entry {
    NumberOnly,
    Reserved,
    Object(Held<Object>),
    Form(Held<Form>),
    ShippedForm(Held<ShippedForm>),
    Image(Held<SizedImage>),
}

#[derive(Debug)]
struct SizedImage {
    image: Rc<Image>,
    size: Rule,
}

#[derive(Debug)]
struct ColorStack {
    mode: LiteralMode,
    on_pages: StackValues,
    in_forms: StackValues,
}

impl ColorStack {
    fn new(mode: LiteralMode, first: &TokenList, meter: &Meter) -> Self {
        let values = || StackValues {
            current: first.clone(),
            outer: MeteredVec::new(meter),
        };
        ColorStack {
            mode,
            on_pages: values(),
            in_forms: values(),
        }
    }
}

#[derive(Debug)]
struct StackValues {
    current: TokenList,
    outer: MeteredVec<TokenList>,
}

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
    makes_pdf: Option<bool>,
    entries: MeteredVec<Entry>,
    pub(crate) last: LastNumbers,
    form_count: i32,
    stacks: MeteredVec<ColorStack>,
    /// The numbers of the stacks whose color starts each page.
    page_stacks: MeteredVec<usize>,
    page_objects: BTreeMap<i32, i32>,
    font_objects: BTreeMap<u32, i32>,
    primitives: BTreeMap<u16, Name>,
    waiting_forms: VecDeque<i32>,
    links: MeteredVec<OpenLink>,
    link_count: u32,
    has_running_links: bool,
    destinations: HashSet<Anchor>,
    pub(crate) last_page_height: Scaled,
    pub(crate) random: Random,
    pub(crate) document: Document,
}

impl PdfState {
    pub(crate) fn new(meter: &Meter) -> Run<Self> {
        let black: Vec<Token> = "0 g 0 G".chars().map(Token::of_text).collect();
        let black = TokenList::new(&black, meter)?;
        let mut state = PdfState {
            makes_pdf: None,
            entries: MeteredVec::new(meter),
            last: LastNumbers::default(),
            form_count: 0,
            stacks: MeteredVec::new(meter),
            page_stacks: MeteredVec::new(meter),
            page_objects: BTreeMap::new(),
            font_objects: BTreeMap::new(),
            primitives: BTreeMap::new(),
            waiting_forms: VecDeque::new(),
            links: MeteredVec::new(meter),
            link_count: 0,
            has_running_links: true,
            destinations: HashSet::new(),
            last_page_height: Scaled::ZERO,
            random: Random::new(0),
            document: Document::default(),
        };
        state.add_color_stack(true, LiteralMode::Direct, &black, meter)?;
        Ok(state)
    }

    fn add_color_stack(
        &mut self,
        starts_page: bool,
        mode: LiteralMode,
        first: &TokenList,
        meter: &Meter,
    ) -> Run<usize> {
        let number = self.stacks.len();
        self.stacks.push(ColorStack::new(mode, first, meter))?;
        if starts_page {
            self.page_stacks.push(number)?;
        }
        Ok(number)
    }

    /// Saves the kind of the output and the random numbers. The other parts
    /// belong to a PDF file, and a run that has one of them has no format.
    pub(crate) fn save(&self, out: &mut Writer) -> Formatted<()> {
        let PdfState {
            makes_pdf,
            entries,
            stacks,
            random,
            document,
            // Only an entry changes these fields.
            last: _,
            form_count: _,
            page_objects: _,
            font_objects: _,
            waiting_forms: _,
            // Only a new stack changes this field.
            page_stacks: _,
            // Only a page of a PDF file changes these fields and the first stack.
            links: _,
            link_count: _,
            has_running_links: _,
            destinations: _,
            last_page_height: _,
            // `\pdfprimitive` makes each of these names again.
            primitives: _,
        } = self;
        let is_empty = entries.is_empty() && stacks.len() == 1 && *document == Document::default();
        if !is_empty || *makes_pdf == Some(true) {
            return Err(FormatError::NotComplete);
        }
        makes_pdf.save(out)?;
        random.save(out)
    }

    pub(crate) fn load(&mut self, input: &mut Reader<'_>) -> Formatted<()> {
        self.makes_pdf = Stored::load(input)?;
        self.random = Stored::load(input)?;
        require(self.makes_pdf != Some(true))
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

    pub(crate) fn page_object(&mut self, page: i32) -> Run<i32> {
        if let Some(object) = self.pdf.page_objects.get(&page) {
            return Ok(*object);
        }
        let object = self.pdf.add(Entry::NumberOnly)?;
        self.pdf.page_objects.insert(page, object);
        Ok(object)
    }

    pub(crate) fn font_object(&mut self, font: u32) -> Run<i32> {
        if let Some(object) = self.pdf.font_objects.get(&font) {
            return Ok(*object);
        }
        let object = self.pdf.add(Entry::NumberOnly)?;
        self.pdf.font_objects.insert(font, object);
        Ok(object)
    }

    /// The texts and the outlines of the PDF file that do not belong to a
    /// page. They are complete after the last page.
    pub fn document(&self) -> &Document {
        &self.pdf.document
    }
}
