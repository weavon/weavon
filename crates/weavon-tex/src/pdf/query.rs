//! The commands of pdfTeX that give a number, a size or a text to the program.

use crate::engine::{Cmd, Engine, Meaning, Run};
use crate::error::Problem;
use crate::pdf::Entry;
use crate::primitives::{Expand, Primitive, Query};
use crate::scaled::{Scaled, write_scaled};
use crate::token::{Name, Token};

const BANNER: &str = concat!(
    "This is weavon-tex, Version ",
    env!("CARGO_PKG_VERSION"),
    ", with the commands of pdfTeX 1.40"
);

impl Engine<'_> {
    pub(crate) fn pdf_query(&self, query: Query) -> i32 {
        let last = &self.pdf.last;
        match query {
            Query::LastObject => last.object,
            Query::LastForm => last.form,
            Query::LastImage => last.image,
            Query::LastImagePages => last.image_pages,
            Query::LastImageDepth => last.image_depth,
            Query::LastAnnotation => last.annotation,
            Query::LastLink => last.link,
            Query::ReturnValue => last.return_value,
            Query::RandomSeed => self.pdf.random.seed,
            // The result of a run does not depend on the time.
            _ => 0,
        }
    }

    pub(crate) fn run_pdf_expandable(&mut self, code: Expand) -> Run<()> {
        let number = match code {
            Expand::FileDump => return self.push_file_dump(),
            // The host gives no time of a file. This is also the result of
            // pdfTeX for a file that does not exist.
            Expand::FileDate => return self.scan_string().map(drop),
            Expand::Banner => return self.push_string(BANNER),
            Expand::Primitive => return self.run_primitive(),
            Expand::ImageBounds => return self.push_image_bound(),
            Expand::InsertHeight => {
                let class = self.scan_register()?;
                let height = self.page.insert_height(class);
                return self.push_size(height);
            }
            Expand::ColorStackInit => self.add_color_stack()? as i32,
            Expand::PageReference => {
                let page = self.scan_int()?;
                if page <= 0 {
                    self.report(Problem::BadPdfOperand, page.to_string())?;
                }
                self.page_object(page.max(1))?
            }
            Expand::FormName => {
                let number = self.scan_int()?;
                match self.pdf.entry(number) {
                    Some(Entry::Form(form)) => form.name,
                    Some(Entry::ShippedForm(form)) => form.name,
                    _ => {
                        self.report(Problem::MissingObject, number.to_string())?;
                        0
                    }
                }
            }
            Expand::FontResource => self.scan_font()? as i32,
            Expand::FontObject => {
                let font = self.scan_font()?;
                self.font_object(font)?
            }
            Expand::UniformDeviate => {
                let limit = self.scan_int()?;
                self.pdf.random.uniform(limit)
            }
            _ => loop {
                self.charge(1)?;
                if let Some(number) = self.pdf.random.normal() {
                    break number;
                }
            },
        };
        self.push_string(&number.to_string())
    }

    fn push_size(&mut self, size: Scaled) -> Run<()> {
        let mut text = String::new();
        write_scaled(&mut text, size.0, "pt");
        self.push_string(&text)
    }

    /// Runs `\pdffiledump`, which gives a part of a file in hexadecimal digits.
    fn push_file_dump(&mut self) -> Run<()> {
        let mut sizes = [0_usize; 2];
        for (word, size) in ["offset", "length"].into_iter().zip(&mut sizes) {
            if self.keyword(word)? {
                let number = self.scan_int()?;
                *size = usize::try_from(number).unwrap_or(0);
                if number < 0 {
                    self.report(Problem::BadCode, number.to_string())?;
                }
            }
        }
        let [offset, length] = sizes;
        let name = self.scan_string()?;
        let name = self.config.encoding.to_host_text(name);
        let Some(file) = self.open_file(&name)? else {
            return Ok(());
        };
        let bytes = file.into_text();
        let bytes = bytes.get(offset..).unwrap_or_default();
        let bytes = &bytes[..bytes.len().min(length)];
        self.charge(bytes.len())?;
        self.check_pending(2 * bytes.len())?;
        let digits: String = bytes.iter().map(|byte| format!("{byte:02X}")).collect();
        self.push_string(&digits)
    }

    /// Gives one side of the part of a PDF page that an image shows.
    fn push_image_bound(&mut self) -> Run<()> {
        let number = self.scan_int()?;
        let side = self.scan_int()?;
        let index = usize::try_from(side)
            .ok()
            .and_then(|side| side.checked_sub(1));
        let bounds = match self.pdf.entry(number) {
            Some(Entry::Image(image)) => image.0.page_bounds(),
            _ => {
                self.report(Problem::MissingObject, number.to_string())?;
                [Scaled::ZERO; 4]
            }
        };
        let Some(bound) = index.and_then(|index| bounds.get(index)) else {
            self.report(Problem::BadPdfOperand, side.to_string())?;
            return self.push_size(Scaled::ZERO);
        };
        self.push_size(*bound)
    }

    /// Runs `\pdfprimitive`. The next token gets the meaning that it had at the
    /// start of the engine.
    fn run_primitive(&mut self) -> Run<()> {
        let Some(token) = self.fetch()?.map(Token::plain) else {
            return Ok(());
        };
        let Some(primitive) = self.primitive_with_name_of(token)? else {
            return self.back(token);
        };
        if self.cmd(token) == Cmd::Primitive(primitive) {
            return self.back(token);
        }
        let name = self.name_of_primitive(primitive)?;
        self.back(Token::name(name))
    }

    fn primitive_with_name_of(&mut self, token: Token) -> Run<Option<Primitive>> {
        // The search reads the names of all primitives.
        const STEPS: usize = 64;
        self.charge(STEPS)?;
        let name = token.as_name().map(|name| self.spelling(name));
        Ok(match name {
            Some(crate::token::Spelling::Control(text)) => Primitive::with_name(text),
            _ => None,
        })
    }

    /// Returns a name with the meaning of a primitive that no program can
    /// change.
    fn name_of_primitive(&mut self, primitive: Primitive) -> Run<Name> {
        if let Some(name) = self.pdf.primitives.get(&primitive.number()) {
            return Ok(*name);
        }
        let name = self.names.add_hidden(primitive.name())?;
        self.meanings.set(
            0,
            name.index(),
            Meaning::Cmd(Cmd::Primitive(primitive)),
            true,
        )?;
        self.pdf.primitives.insert(primitive.number(), name);
        Ok(name)
    }

    /// Tells for `\ifpdfprimitive` if a token has its first meaning.
    pub(crate) fn is_primitive(&mut self, token: Token) -> Run<bool> {
        let primitive = self.primitive_with_name_of(token)?;
        Ok(primitive.is_some_and(|primitive| self.cmd(token) == Cmd::Primitive(primitive)))
    }
}
