//! What the commands of the PDF mode do at `\shipout`.

use std::rc::Rc;

use crate::color::number;
use crate::display_list::{Annotation, Area, Destination, View};
use crate::drawing::Matrix;
use crate::engine::{Engine, Run};
use crate::error::{Halt, Problem};
use crate::node::{RUNNING, Rule};
use crate::pdf::document::{Anchor, PdfObject};
use crate::pdf::node::{Action, Identifier, Late, PdfNode, Place as NodePlace, StackAction};
use crate::pdf::node::{LiteralMode, ViewKind};
use crate::pdf::scan::size_of_box;
use crate::pdf::{Entry, ShippedForm};
use crate::primitives::{DimenParam, PdfMode};
use crate::scaled::Scaled;
use crate::ship::{EnclosingBox, Item, Medium, Point, Shipper};
use crate::special::{LinkForm, Place, Target, action_target, border_of, target_of};
use crate::token::TokenList;
use crate::values::{Value, first_value};

#[derive(Debug)]
pub(crate) enum PageMark {
    LinkArea {
        number: u32,
        form: Rc<LinkForm>,
        area: Area,
    },
    Destination(Destination),
    Annotation(Annotation),
}

/// A link that has no `\pdfendlink` yet. It can continue on the next line and
/// on the next page.
#[derive(Debug)]
pub(crate) struct OpenLink {
    number: u32,
    form: Rc<LinkForm>,
    size: Rule,
    box_depth: usize,
    start_on_line: Option<Point>,
}

impl EnclosingBox {
    /// The lower left and the upper right corner of a link or of an annotation
    /// that starts at `at`. A negative size changes their order.
    fn corners(&self, at: Point, size: Rule, right: Scaled) -> [Point; 2] {
        let or = |size: Scaled, given: Scaled, running: Scaled| match size {
            RUNNING => running,
            _ => given,
        };
        let one = Point {
            x: at.x,
            y: or(size.depth, at.y + size.depth, self.at.y + self.size.depth),
        };
        let two = Point {
            x: or(size.width, at.x + size.width, right),
            y: or(
                size.height,
                at.y - size.height,
                self.at.y - self.size.height,
            ),
        };
        [one, two]
    }

    fn right(&self) -> Scaled {
        self.at.x + self.size.width
    }
}

impl Shipper {
    /// Returns the area between two corners on the page. As in pdfTeX, a matrix
    /// does not change the margin, and only a matrix puts the corners in order
    /// before they get it.
    fn on_page(&self, corners: [Point; 2], margin: Scaled) -> Area {
        let [one, two] = match self.mark_map {
            Some(map) => Area::between(corners[0], corners[1]).mapped(&map).corners(),
            None => corners,
        };
        let [one, two] = [(one, margin), (two, -margin)].map(|(corner, margin)| Point {
            x: corner.x - margin,
            y: corner.y + margin,
        });
        Area::between(one, two)
    }
}

impl Engine<'_> {
    pub(crate) fn host_text(&mut self, text: &TokenList) -> Run<Rc<str>> {
        let text = self.text_of(text.tokens())?;
        Ok(self.config.encoding.to_host_text(text).into())
    }

    pub(crate) fn late_text(&mut self, late: &Late) -> Run<Rc<str>> {
        match late.at_ship_out {
            true => {
                let text = self.expand_at_ship_out(late.text.clone())?;
                self.host_text(&text)
            }
            false => self.host_text(&late.text),
        }
    }

    pub(crate) fn ship_pdf_node(
        &mut self,
        ship: &mut Shipper,
        node: &PdfNode,
        around: EnclosingBox,
    ) -> Run<()> {
        if !self.fix_output()? {
            self.report(Problem::NeedsPdfMode, "")?;
            return Err(Halt::PdfMode);
        }
        let is_mark = matches!(
            node,
            PdfNode::StartLink { .. }
                | PdfNode::EndLink
                | PdfNode::Destination { .. }
                | PdfNode::Annotation { .. }
        );
        if ship.medium == Medium::PdfForm && is_mark {
            return self.report(Problem::MarkInForm, "");
        }
        let at = ship.at;
        match node {
            PdfNode::Literal(mode, late) => {
                let text = self.late_text(late)?;
                self.ship_literal(ship, *mode, &text)
            }
            PdfNode::ColorStack(stack, action) => self.ship_color(ship, *stack, action),
            PdfNode::Matrix(text) => {
                let text = self.host_text(text)?;
                let numbers: Vec<f64> = text.split_ascii_whitespace().filter_map(number).collect();
                let &[a, b, c, d] = &numbers[..] else {
                    return self.report(Problem::BadPdfOperand, &*text);
                };
                let numbers = [a, b, c, d, 0.0, 0.0];
                let Some(matrix) = Matrix::upward(numbers, at) else {
                    return self.report(Problem::BadPdfOperand, &*text);
                };
                let map = ship.mark_map.unwrap_or(Matrix::IDENTITY);
                ship.mark_map = Some(map.after(&matrix));
                ship.canvas.set_literal_origin(at);
                self.draw_operation(&mut ship.canvas, at, "cm", &numbers)
                    .map(drop)
            }
            PdfNode::Save => {
                ship.outer_mark_maps.push(ship.mark_map)?;
                ship.canvas.set_literal_origin(at);
                ship.canvas.save()
            }
            PdfNode::Restore => {
                ship.mark_map = ship.outer_mark_maps.pop().unwrap_or(ship.mark_map);
                ship.canvas.set_literal_origin(at);
                self.end_scope(&mut ship.canvas).map(drop)
            }
            PdfNode::Object(number) => self.write_object(*number),
            PdfNode::Form { number, .. } => {
                self.use_form(*number);
                let number = *number;
                ship.canvas.items.push(Item::Form { number, at })
            }
            PdfNode::Image { number, size } => {
                let height = size.height + size.depth;
                let Some(Entry::Image(sized)) = self.pdf.entry(*number) else {
                    return Ok(());
                };
                if size.width <= Scaled::ZERO || height <= Scaled::ZERO {
                    return Ok(());
                }
                ship.canvas.items.push(Item::Image {
                    image: sized.image.clone(),
                    at: Point {
                        x: at.x,
                        y: at.y + size.depth,
                    },
                    width: size.width,
                    height,
                })
            }
            PdfNode::Annotation { size, entries } => {
                let corners = around.corners(at, *size, around.right());
                let area = ship.on_page(corners, Scaled::ZERO);
                let entries = self.host_text(entries)?;
                self.add_output(entries.len())?;
                ship.marks
                    .push(PageMark::Annotation(Annotation { area, entries }))
            }
            PdfNode::StartLink {
                size,
                attributes,
                action,
            } => {
                let form = Rc::new(self.link_form(attributes, action)?);
                self.pdf.link_count += 1;
                let number = self.pdf.link_count;
                self.pdf.links.push(OpenLink {
                    number,
                    form,
                    size: *size,
                    box_depth: ship.box_depth,
                    start_on_line: Some(at),
                })
            }
            PdfNode::EndLink => self.end_link(ship, around),
            PdfNode::Destination { name, view } => self.ship_destination(ship, name, *view, around),
            PdfNode::Marker(PdfMode::RunningLinkOn) => {
                self.pdf.has_running_links = true;
                Ok(())
            }
            PdfNode::Marker(PdfMode::RunningLinkOff) => {
                self.pdf.has_running_links = false;
                Ok(())
            }
            PdfNode::Thread { .. }
            | PdfNode::SnapY(_)
            | PdfNode::SnapYComp(_)
            | PdfNode::Marker(_) => Ok(()),
        }
    }

    pub(crate) fn ship_literal(
        &mut self,
        ship: &mut Shipper,
        mode: LiteralMode,
        text: &str,
    ) -> Run<()> {
        if mode == LiteralMode::Here {
            ship.canvas.set_literal_origin(ship.at);
        }
        self.draw_literal(&mut ship.canvas, text)
    }

    fn ship_color(&mut self, ship: &mut Shipper, stack: usize, action: &StackAction) -> Run<()> {
        let number = stack;
        let Some(stack) = self.pdf.stacks.get_mut(number) else {
            return Ok(());
        };
        let mode = stack.mode;
        let values = match ship.medium {
            Medium::PdfForm => &mut stack.in_forms,
            _ => &mut stack.on_pages,
        };
        match action {
            StackAction::Set(text) => values.current = text.clone(),
            StackAction::Push(text) => {
                let outer = std::mem::replace(&mut values.current, text.clone());
                values.outer.push(outer)?;
            }
            StackAction::Pop => match values.outer.pop() {
                Some(outer) => values.current = outer,
                None => return self.report(Problem::EmptyColorStack, number.to_string()),
            },
            StackAction::Current => {}
        }
        let current = values.current.clone();
        let text = self.host_text(&current)?;
        self.ship_literal(ship, mode, &text)
    }

    /// The colors of the page before continue on the next page.
    pub(crate) fn ship_page_colors(&mut self, ship: &mut Shipper) -> Run<()> {
        for stack in 0..self.pdf.stacks.len() {
            if self.pdf.stacks[stack].starts_page {
                self.ship_color(ship, stack, &StackAction::Current)?;
            }
        }
        Ok(())
    }

    fn ship_destination(
        &mut self,
        ship: &mut Shipper,
        name: &Identifier,
        view: ViewKind,
        around: EnclosingBox,
    ) -> Run<()> {
        let name = self.anchor_of(name)?;
        self.add_output(match &name {
            Anchor::Name(name) => size_of::<Anchor>() + name.len(),
            Anchor::Number(_) => size_of::<Anchor>(),
        })?;
        // As in pdfTeX, the first destination with a name is the correct one.
        if !self.pdf.destinations.insert(name.clone()) {
            return Ok(());
        }
        let margin = self.vars.size(DimenParam::PdfDestMargin);
        let view = match view {
            ViewKind::Xyz(zoom) => View::Place {
                zoom: zoom.map(|zoom| zoom as f32 / 1000.0),
            },
            ViewKind::Fit => View::Page,
            ViewKind::FitH => View::PageWidth,
            ViewKind::FitV => View::PageHeight,
            ViewKind::FitB => View::Contents,
            ViewKind::FitBH => View::ContentsWidth,
            ViewKind::FitBV => View::ContentsHeight,
            ViewKind::FitR(size) => {
                let corners = around.corners(ship.at, size, around.right());
                View::Rectangle(ship.on_page(corners, margin))
            }
        };
        // As in pdfTeX, a point has the margin only when there is a matrix.
        let at = ship.mark_map.map_or(ship.at, |map| {
            let at = map.apply(ship.at);
            Point {
                x: at.x - margin,
                y: at.y - margin,
            }
        });
        ship.marks
            .push(PageMark::Destination(Destination { name, at, view }))
    }

    pub(super) fn write_object(&mut self, number: i32) -> Run<()> {
        if self.pdf.document.objects.contains_key(&number) {
            return Ok(());
        }
        let Some(Entry::Object(object)) = self.pdf.entry(number) else {
            return Ok(());
        };
        let object = object.clone();
        let contents = self.host_text(&object.text)?;
        let stream = match &object.stream {
            Some(entries) => Some(self.host_text(entries)?),
            None => None,
        };
        let entries = stream.as_ref().map_or(0, |entries| entries.len());
        self.add_output(size_of::<PdfObject>() + contents.len() + entries)?;
        let object = PdfObject {
            contents,
            stream,
            is_file: object.is_file,
        };
        self.pdf.document.objects.insert(number, object);
        Ok(())
    }

    pub(super) fn use_form(&mut self, number: i32) {
        if matches!(self.pdf.entry(number), Some(Entry::Form(_))) {
            self.pdf.waiting_forms.push_back(number);
        }
    }

    pub(crate) fn ship_forms(&mut self) -> Run<()> {
        while let Some(number) = self.pdf.waiting_forms.pop_front() {
            let Some(Entry::Form(form)) = self.pdf.entry(number) else {
                continue;
            };
            let form = form.clone();
            let size = size_of_box(&form.boxed);
            let resources = self.host_text(&form.resources)?;
            let attributes = self.host_text(&form.attributes)?;
            self.add_output(resources.len() + attributes.len())?;
            let lower_left = Point {
                x: Scaled::ZERO,
                y: size.depth,
            };
            let start = Point::default();
            let own = resources.clone();
            let mut ship = Shipper::new(Medium::PdfForm, start, lower_left, own, &self.meter);
            // pdfTeX starts the text of a form at the lower left corner of a page
            // that has the same upper side. The literals after a glyph use it.
            ship.canvas.set_text_origin(Point {
                x: Scaled::ZERO,
                y: self.pdf.last_page_height - size.height,
            });
            self.ship_box(&mut ship, &form.boxed)?;
            self.finish_canvas(&mut ship.canvas)?;
            let shipped = self.hold(ShippedForm {
                items: ship.canvas.items,
                size,
                name: form.name,
                level: form.boxed.list.level(),
                attributes,
                resources,
            })?;
            self.pdf.replace(number, Entry::ShippedForm(shipped));
        }
        Ok(())
    }

    pub(crate) fn start_line_of_links(&mut self, ship: &Shipper) -> Run<()> {
        let is_page = ship.medium == Medium::PdfPage;
        if self.pdf.links.is_empty() || !self.pdf.has_running_links || !is_page {
            return Ok(());
        }
        self.charge(self.pdf.links.len())?;
        for link in &mut *self.pdf.links {
            if link.box_depth == ship.box_depth && link.start_on_line.is_none() {
                link.start_on_line = Some(ship.at);
            }
        }
        Ok(())
    }

    pub(crate) fn end_line_of_links(
        &mut self,
        ship: &mut Shipper,
        around: EnclosingBox,
    ) -> Run<()> {
        if self.pdf.links.is_empty() || ship.medium != Medium::PdfPage {
            return Ok(());
        }
        self.charge(self.pdf.links.len())?;
        let margin = self.vars.size(DimenParam::PdfLinkMargin);
        for link in &mut *self.pdf.links {
            if link.box_depth == ship.box_depth
                && let Some(start) = link.start_on_line.take()
            {
                let corners = around.corners(start, link.size, around.right());
                let area = ship.on_page(corners, margin);
                let form = link.form.clone();
                ship.marks.push(PageMark::LinkArea {
                    number: link.number,
                    form,
                    area,
                })?;
            }
        }
        Ok(())
    }

    fn end_link(&mut self, ship: &mut Shipper, around: EnclosingBox) -> Run<()> {
        let Some(link) = self.pdf.links.pop() else {
            return self.report(Problem::UnbalancedLink, "");
        };
        if let Some(start) = link.start_on_line {
            let margin = self.vars.size(DimenParam::PdfLinkMargin);
            // As in pdfTeX, a matrix adds the margin to the end one more time.
            let end = ship.mark_map.map_or(ship.at.x, |_| ship.at.x + margin);
            let area = ship.on_page(around.corners(start, link.size, end), margin);
            ship.marks.push(PageMark::LinkArea {
                number: link.number,
                form: link.form,
                area,
            })?;
        }
        Ok(())
    }

    fn anchor_of(&mut self, name: &Identifier) -> Run<Anchor> {
        Ok(match name {
            Identifier::Number(number) => Anchor::Number(*number),
            Identifier::Name(name) => {
                let name = self.host_text(name)?;
                // The name has the escapes of a PDF string.
                match first_value(&format!("({name})")) {
                    Some(Value::Text(name)) => Anchor::Name(name.into()),
                    _ => Anchor::Name(name),
                }
            }
        })
    }

    pub(super) fn link_form(&mut self, attributes: &TokenList, action: &Action) -> Run<LinkForm> {
        let attributes = self.host_text(attributes)?;
        let mut values = self.values_of(&attributes)?;
        let user;
        let target = match action {
            Action::User(text) => {
                user = self.host_text(text)?;
                self.add_output(user.len())?;
                let own = self.values_of(&user)?;
                let target = match &own[..] {
                    [Value::Dictionary(action)] => action_target(action),
                    entries => target_of(entries),
                };
                values.extend(own);
                target.unwrap_or_else(|| Target::Action(user.clone()))
            }
            Action::GoTo {
                file,
                place,
                new_window,
            } => {
                let place = match place {
                    NodePlace::Page(number, view) => Place::Page {
                        number: *number,
                        view: self.host_text(view)?,
                    },
                    NodePlace::At(name) => Place::Anchor(self.anchor_of(name)?),
                };
                match file {
                    Some(path) => Target::File {
                        path: self.host_text(path)?,
                        place: Some(place),
                        new_window: *new_window,
                    },
                    None => Target::Destination(place),
                }
            }
            Action::Thread { file, thread } => Target::Thread {
                file: match file {
                    Some(file) => Some(self.host_text(file)?),
                    None => None,
                },
                thread: self.anchor_of(thread)?,
            },
        };
        Ok(LinkForm {
            target,
            border: border_of(&values),
        })
    }
}
