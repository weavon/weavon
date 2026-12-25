//! The commands of the PDF mode, as the pdfTeX manual describes them.

use std::rc::Rc;

use crate::engine::{Engine, Run};
use crate::error::{Halt, Problem};
use crate::node::{BoxNode, RUNNING, Rule, Whatsit};
use crate::pdf::image::{ImageBox, ImageRequest, PageChoice};
use crate::pdf::node::{
    Action, Identifier, Late, LiteralMode, PdfNode, Place, StackAction, ViewKind,
};
use crate::pdf::{ColorStack, Entry, Form, Object};
use crate::primitives::PdfMode;
use crate::token::{Token, TokenList};

/// What a command of the PDF mode makes.
enum Made {
    Nothing,
    Node(PdfNode),
    Object(i32),
    Form(i32),
}

const ALL_RUNNING: Rule = Rule {
    width: RUNNING,
    height: RUNNING,
    depth: RUNNING,
};

impl Engine<'_> {
    /// Runs a command of the PDF mode. As in pdfTeX, the command stops the run
    /// when `\pdfoutput` is zero.
    pub(crate) fn run_pdf_command(&mut self, token: Token, command: PdfMode) -> Run<()> {
        if !self.makes_pdf() {
            self.report_token(Problem::NeedsPdfMode, Some(token))?;
            return Err(Halt::PdfMode);
        }
        match self.scan_pdf_command(token, command)? {
            Made::Node(node) => self.append_pdf_node(node),
            _ => Ok(()),
        }
    }

    /// Runs the command after `\immediate`. The object or the form then is in
    /// the file before the next page.
    pub(crate) fn run_pdf_immediate(&mut self, token: Token, command: PdfMode) -> Run<()> {
        if !self.makes_pdf() {
            return self.run_pdf_command(token, command);
        }
        match self.scan_pdf_command(token, command)? {
            Made::Object(number) => self.write_object(number),
            Made::Form(number) => {
                self.use_form(number);
                self.ship_forms()
            }
            Made::Node(node) => self.append_pdf_node(node),
            Made::Nothing => Ok(()),
        }
    }

    fn append_pdf_node(&mut self, node: PdfNode) -> Run<()> {
        let node = self.hold(node)?;
        self.append_whatsit(Whatsit::Pdf(node))
    }

    fn scan_pdf_command(&mut self, token: Token, command: PdfMode) -> Run<Made> {
        let node = match command {
            PdfMode::Literal => {
                let at_ship_out = self.keyword("shipout")?;
                let mode = if self.keyword("direct")? {
                    LiteralMode::Direct
                } else if self.keyword("page")? {
                    LiteralMode::Page
                } else {
                    LiteralMode::Here
                };
                let text = self.scan_text(!at_ship_out)?;
                PdfNode::Literal(mode, Late { at_ship_out, text })
            }
            PdfMode::ColorStack => match self.scan_stack_action()? {
                Some((stack, action)) => PdfNode::ColorStack(stack, action),
                None => return Ok(Made::Nothing),
            },
            PdfMode::SetMatrix => PdfNode::Matrix(self.scan_text(true)?),
            PdfMode::Save => PdfNode::Save,
            PdfMode::Restore => PdfNode::Restore,
            PdfMode::Object => return self.scan_object(),
            PdfMode::RefObject => {
                let number = self.scan_int()?;
                if self.pdf.object(number).is_none() {
                    return self.report_missing_object(number);
                }
                PdfNode::Object(number)
            }
            PdfMode::Form => return self.scan_form(token),
            PdfMode::RefForm => {
                let number = self.scan_int()?;
                let (size, level) = match self.pdf.entry(number) {
                    Some(Entry::Form(form)) => (size_of_box(&form.boxed), form.boxed.list.level()),
                    Some(Entry::ShippedForm(form)) => (form.size, form.level),
                    _ => return self.report_missing_object(number),
                };
                let level = level + 1;
                PdfNode::Form {
                    number,
                    size,
                    level,
                }
            }
            PdfMode::Image => return self.scan_image(),
            PdfMode::RefImage => {
                let number = self.scan_int()?;
                let Some(Entry::Image(image)) = self.pdf.entry(number) else {
                    return self.report_missing_object(number);
                };
                let size = image.1;
                PdfNode::Image { number, size }
            }
            PdfMode::Annotation => {
                if self.keyword("reserveobjnum")? {
                    self.pdf.last.annotation = self.pdf.add(Entry::Reserved)?;
                    self.skip_space()?;
                    return Ok(Made::Nothing);
                }
                self.pdf.last.annotation = self.scan_object_number()?;
                let size = self.scan_running_size()?;
                let entries = self.scan_text(true)?;
                PdfNode::Annotation { size, entries }
            }
            PdfMode::StartLink => {
                self.pdf.last.link = self.pdf.add(Entry::Other)?;
                let size = self.scan_running_size()?;
                let attributes = self.scan_attributes("attr")?;
                let Some(action) = self.scan_action()? else {
                    return Ok(Made::Nothing);
                };
                if self.list.mode.is_vertical() {
                    self.report_token(Problem::NotAllowed, Some(token))?;
                    return Ok(Made::Nothing);
                }
                PdfNode::StartLink {
                    size,
                    attributes,
                    action,
                }
            }
            PdfMode::EndLink if self.list.mode.is_vertical() => {
                self.report_token(Problem::NotAllowed, Some(token))?;
                return Ok(Made::Nothing);
            }
            PdfMode::EndLink => PdfNode::EndLink,
            PdfMode::Outline => {
                let attributes = self.scan_attributes("attr")?;
                let Some(action) = self.scan_action()? else {
                    return Ok(Made::Nothing);
                };
                let count = match self.keyword("count")? {
                    true => self.scan_int()?,
                    false => 0,
                };
                let title = self.scan_text(true)?;
                self.add_outline(&attributes, &action, count, &title)?;
                return Ok(Made::Nothing);
            }
            PdfMode::Destination => {
                let Some(name) = self.scan_identifier()? else {
                    return Ok(Made::Nothing);
                };
                let Some(view) = self.scan_view()? else {
                    return Ok(Made::Nothing);
                };
                PdfNode::Destination { name, view }
            }
            PdfMode::Thread | PdfMode::StartThread => {
                let size = self.scan_running_size()?;
                let attributes = self.scan_attributes("attr")?;
                let Some(thread) = self.scan_identifier()? else {
                    return Ok(Made::Nothing);
                };
                PdfNode::Thread {
                    command,
                    size,
                    attributes,
                    thread,
                }
            }
            PdfMode::EndThread
            | PdfMode::InterwordSpaceOn
            | PdfMode::InterwordSpaceOff
            | PdfMode::FakeSpace
            | PdfMode::RunningLinkOn
            | PdfMode::RunningLinkOff
            | PdfMode::SnapRefPoint => PdfNode::Marker(command),
            PdfMode::SnapY => PdfNode::SnapY(self.scan_glue(false)?),
            PdfMode::SnapYComp => PdfNode::SnapYComp(self.scan_int()?.clamp(0, 1000)),
            PdfMode::Info
            | PdfMode::Catalog
            | PdfMode::Names
            | PdfMode::Trailer
            | PdfMode::TrailerId
            | PdfMode::MapFile
            | PdfMode::MapLine
            | PdfMode::SpaceFont => {
                let text = self.scan_host_string()?;
                self.add_document_text(command, text)?;
                if command == PdfMode::Catalog
                    && self.keyword("openaction")?
                    && let Some(action) = self.scan_action()?
                {
                    let target = self.link_form(&TokenList::default(), &action)?.target;
                    self.pdf.document.open_action = Some(target);
                }
                return Ok(Made::Nothing);
            }
            PdfMode::FontAttr | PdfMode::IncludeChars => {
                self.scan_font()?;
                self.scan_text(true)?;
                return Ok(Made::Nothing);
            }
            PdfMode::NoBuiltinToUnicode => {
                self.scan_font()?;
                return Ok(Made::Nothing);
            }
        };
        Ok(Made::Node(node))
    }

    fn report_missing_object(&mut self, number: i32) -> Run<Made> {
        self.report(Problem::MissingObject, number.to_string())?;
        Ok(Made::Nothing)
    }

    pub(super) fn scan_host_string(&mut self) -> Run<Rc<str>> {
        let text = self.scan_string()?;
        self.add_output(text.len())?;
        Ok(self.config.encoding.to_host_text(text).into())
    }

    fn scan_attributes(&mut self, word: &str) -> Run<TokenList> {
        match self.keyword(word)? {
            true => self.scan_text(true),
            false => Ok(TokenList::default()),
        }
    }

    fn scan_running_size(&mut self) -> Run<Rule> {
        self.scan_rule_sizes(ALL_RUNNING)
    }

    /// Reads `useobjnum` and a number that `reserveobjnum` made. Returns a new
    /// number when it is not there.
    fn scan_object_number(&mut self) -> Run<i32> {
        if !self.keyword("useobjnum")? {
            return self.pdf.add(Entry::Reserved);
        }
        let number = self.scan_int()?;
        if matches!(self.pdf.entry(number), Some(Entry::Reserved)) {
            return Ok(number);
        }
        self.report(Problem::MissingObject, number.to_string())?;
        self.pdf.last.return_value = -1;
        self.pdf.add(Entry::Reserved)
    }

    fn scan_object(&mut self) -> Run<Made> {
        if self.keyword("reserveobjnum")? {
            self.pdf.last.object = self.pdf.add(Entry::Reserved)?;
            self.skip_space()?;
            return Ok(Made::Nothing);
        }
        let number = self.scan_object_number()?;
        self.pdf.last.object = number;
        let stream = match self.keyword("stream")? {
            true => Some(self.scan_attributes("attr")?),
            false => None,
        };
        let is_file = self.keyword("file")?;
        let text = self.scan_text(true)?;
        let object = self.hold(Object {
            text,
            stream,
            is_file,
        })?;
        self.pdf.replace(number, Entry::Object(object));
        Ok(Made::Object(number))
    }

    fn scan_form(&mut self, token: Token) -> Run<Made> {
        let attributes = self.scan_attributes("attr")?;
        let resources = self.scan_attributes("resources")?;
        let register = self.scan_register()?;
        let Some(boxed) = self.vars.replace_box(register, None)? else {
            self.report_token(Problem::MissingBox, Some(token))?;
            return Ok(Made::Nothing);
        };
        self.pdf.form_count += 1;
        let form = self.hold(Form {
            name: self.pdf.form_count,
            boxed,
            attributes,
            resources,
        })?;
        let number = self.pdf.add(Entry::Form(form))?;
        self.pdf.last.form = number;
        Ok(Made::Form(number))
    }

    fn scan_image(&mut self) -> Run<Made> {
        let size = self.scan_running_size()?;
        let attributes = self.scan_attributes("attr")?;
        let page = if self.keyword("named")? {
            self.scan_string()?;
            PageChoice::Named
        } else if self.keyword("page")? {
            PageChoice::Number(self.scan_int()?)
        } else {
            PageChoice::Number(1)
        };
        if self.keyword("colorspace")? {
            self.scan_int()?;
        }
        let mut page_box = None;
        for (word, kind) in ImageBox::WORDS {
            if self.keyword(word)? {
                page_box = Some(kind);
                break;
            }
        }
        let path = self.scan_host_string()?;
        let attributes = self.text_of(attributes.tokens())?;
        self.add_output(attributes.len())?;
        let request = ImageRequest {
            path,
            page,
            page_box,
            attributes: self.config.encoding.to_host_text(attributes).into(),
        };
        let Some(image) = self.read_image(request)? else {
            self.pdf.last.image = self.pdf.add(Entry::Other)?;
            return Ok(Made::Nothing);
        };
        self.pdf.last.image_pages = image.pages as i32;
        self.pdf.last.image_depth = i32::from(image.color_depth);
        let size = image.scaled_size(size);
        let image = self.hold((Rc::new(image), size))?;
        self.pdf.last.image = self.pdf.add(Entry::Image(image))?;
        Ok(Made::Nothing)
    }

    fn scan_stack_action(&mut self) -> Run<Option<(usize, StackAction)>> {
        let number = self.scan_int()?;
        let stack = usize::try_from(number).ok();
        let stack = stack.filter(|stack| *stack < self.pdf.stacks.len());
        if stack.is_none() {
            self.report(Problem::BadColorStack, number.to_string())?;
        }
        let action = if self.keyword("set")? {
            StackAction::Set(self.scan_text(true)?)
        } else if self.keyword("push")? {
            StackAction::Push(self.scan_text(true)?)
        } else if self.keyword("pop")? {
            StackAction::Pop
        } else if self.keyword("current")? {
            StackAction::Current
        } else {
            self.report(Problem::BadColorStack, "")?;
            return Ok(None);
        };
        Ok(Some((stack.unwrap_or(0), action)))
    }

    /// Runs `\pdfcolorstackinit` and returns the number of the new stack.
    pub(crate) fn add_color_stack(&mut self) -> Run<usize> {
        let starts_page = self.keyword("page")?;
        let mode = if self.keyword("direct")? {
            LiteralMode::Direct
        } else if self.keyword("page")? {
            LiteralMode::Page
        } else {
            LiteralMode::Here
        };
        let first = self.scan_text(true)?;
        let stack = ColorStack::new(starts_page, mode, &first, &self.meter);
        self.pdf.stacks.push(stack)?;
        Ok(self.pdf.stacks.len() - 1)
    }

    fn scan_identifier(&mut self) -> Run<Option<Identifier>> {
        if self.keyword("num")? {
            let number = self.scan_int()?;
            if number > 0 {
                return Ok(Some(Identifier::Number(number)));
            }
            self.report(Problem::BadPdfOperand, number.to_string())?;
        } else if self.keyword("name")? {
            return Ok(Some(Identifier::Name(self.scan_text(true)?)));
        } else {
            self.report(Problem::BadPdfOperand, "num, name")?;
        }
        Ok(None)
    }

    fn scan_action(&mut self) -> Run<Option<Action>> {
        if self.keyword("user")? {
            return Ok(Some(Action::User(self.scan_text(true)?)));
        }
        let goes_to = self.keyword("goto")?;
        if !goes_to && !self.keyword("thread")? {
            self.report(Problem::BadPdfOperand, "user, goto, thread")?;
            return Ok(None);
        }
        let file = match self.keyword("file")? {
            true => Some(self.scan_text(true)?),
            false => None,
        };
        let place = if goes_to && self.keyword("page")? {
            let page = self.scan_int()?;
            if page <= 0 {
                self.report(Problem::BadPdfOperand, page.to_string())?;
            }
            Place::Page(page.max(1), self.scan_text(true)?)
        } else {
            match self.scan_identifier()? {
                Some(name) => Place::At(name),
                None => return Ok(None),
            }
        };
        let new_window = if self.keyword("newwindow")? {
            Some(true)
        } else if self.keyword("nonewwindow")? {
            Some(false)
        } else {
            None
        };
        if new_window.is_some() && (file.is_none() || !goes_to) {
            self.report(Problem::BadPdfOperand, "newwindow, nonewwindow")?;
        }
        self.skip_space()?;
        Ok(Some(match place {
            Place::At(thread) if !goes_to => Action::Thread { file, thread },
            place => Action::GoTo {
                file,
                place,
                new_window,
            },
        }))
    }

    fn scan_view(&mut self) -> Run<Option<ViewKind>> {
        const WORDS: [(&str, ViewKind); 7] = [
            ("fitbh", ViewKind::FitBH),
            ("fitbv", ViewKind::FitBV),
            ("fitb", ViewKind::FitB),
            ("fith", ViewKind::FitH),
            ("fitv", ViewKind::FitV),
            ("fitr", ViewKind::FitR(ALL_RUNNING)),
            ("fit", ViewKind::Fit),
        ];
        if self.keyword("xyz")? {
            let zoom = match self.keyword("zoom")? {
                true => Some(self.scan_int()?.max(0)),
                false => None,
            };
            self.skip_space()?;
            return Ok(Some(ViewKind::Xyz(zoom)));
        }
        for (word, view) in WORDS {
            if self.keyword(word)? {
                let view = match view {
                    ViewKind::FitR(_) => ViewKind::FitR(self.scan_running_size()?),
                    view => view,
                };
                self.skip_space()?;
                return Ok(Some(view));
            }
        }
        self.report(Problem::BadPdfOperand, "xyz, fit")?;
        Ok(None)
    }
}

pub(crate) fn size_of_box(boxed: &BoxNode) -> Rule {
    Rule {
        width: boxed.width,
        height: boxed.height,
        depth: boxed.depth,
    }
}
