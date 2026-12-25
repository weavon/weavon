//! The parts of a list that only the PDF mode has, and their text for
//! `\showbox`.

use std::fmt::{self, Write};

use crate::engine::Engine;
use crate::node::Rule;
use crate::primitives::PdfMode;
use crate::scaled::Glue;
use crate::show::{glue_text, rule_sizes};
use crate::text::LimitedText;
use crate::token::TokenList;

/// Where the point (0, 0) of a literal is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LiteralMode {
    /// At the current point of TeX.
    Here,
    /// Where the last literal or glyph left it. The mode ends the text object
    /// of the PDF page, which has no effect on the place.
    Page,
    /// Where the last literal or glyph left it.
    Direct,
}

/// A text that expands at the command or at `\shipout`.
#[derive(Debug, Clone)]
pub(crate) struct Late {
    pub(crate) at_ship_out: bool,
    pub(crate) text: TokenList,
}

#[derive(Debug, Clone)]
pub(crate) enum StackAction {
    Set(TokenList),
    Push(TokenList),
    Pop,
    Current,
}

#[derive(Debug, Clone)]
pub(crate) enum Identifier {
    Number(i32),
    Name(TokenList),
}

#[derive(Debug, Clone)]
pub(crate) enum Place {
    Page(i32, TokenList),
    At(Identifier),
}

/// The action of a link or of an outline.
#[derive(Debug, Clone)]
pub(crate) enum Action {
    User(TokenList),
    GoTo {
        file: Option<TokenList>,
        place: Place,
        new_window: Option<bool>,
    },
    Thread {
        file: Option<TokenList>,
        thread: Identifier,
    },
}

/// The kind of view and, for `xyz`, the zoom in thousandths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ViewKind {
    Xyz(Option<i32>),
    Fit,
    FitH,
    FitV,
    FitB,
    FitBH,
    FitBV,
    FitR(Rule),
}

#[derive(Debug, Clone)]
pub(crate) enum PdfNode {
    Literal(LiteralMode, Late),
    ColorStack(usize, StackAction),
    Matrix(TokenList),
    Save,
    Restore,
    Object(i32),
    Form {
        number: i32,
        size: Rule,
        level: usize,
    },
    Image {
        number: i32,
        size: Rule,
    },
    Annotation {
        size: Rule,
        entries: TokenList,
    },
    StartLink {
        size: Rule,
        attributes: TokenList,
        action: Action,
    },
    EndLink,
    Destination {
        name: Identifier,
        view: ViewKind,
    },
    Thread {
        command: PdfMode,
        size: Rule,
        attributes: TokenList,
        thread: Identifier,
    },
    SnapY(Glue),
    SnapYComp(i32),
    /// A command with no operand, for example `\pdfrunninglinkoff`.
    Marker(PdfMode),
}

impl PdfNode {
    pub(crate) fn size(&self) -> Option<Rule> {
        match self {
            PdfNode::Form { size, .. } | PdfNode::Image { size, .. } => Some(*size),
            _ => None,
        }
    }

    /// The number of lists in each other that the node has. The box of a form
    /// counts, so the forms in each other have a limit too.
    pub(crate) fn level(&self) -> usize {
        match self {
            PdfNode::Form { level, .. } => *level,
            _ => 0,
        }
    }
}

impl Engine<'_> {
    fn write_text(&self, out: &mut LimitedText, text: &TokenList) -> fmt::Result {
        out.write_char('{')?;
        for token in text.tokens() {
            self.write_token(out, *token)?;
        }
        out.write_char('}')
    }

    fn write_identifier(&self, out: &mut LimitedText, name: &Identifier) -> fmt::Result {
        match name {
            Identifier::Number(number) => write!(out, " num{number}"),
            Identifier::Name(name) => {
                out.write_str(" name")?;
                self.write_text(out, name)
            }
        }
    }

    fn write_action(&self, out: &mut LimitedText, action: &Action) -> fmt::Result {
        let (file, word, name) = match action {
            Action::User(text) => {
                out.write_str(" user")?;
                return self.write_text(out, text);
            }
            Action::GoTo { file, place, .. } => match place {
                Place::Page(number, view) => {
                    self.write_file(out, file.as_ref())?;
                    write!(out, " page{number}")?;
                    return self.write_text(out, view);
                }
                Place::At(name) => (file, " goto", name),
            },
            Action::Thread { file, thread } => (file, " thread", thread),
        };
        self.write_file(out, file.as_ref())?;
        out.write_str(word)?;
        self.write_identifier(out, name)
    }

    fn write_file(&self, out: &mut LimitedText, file: Option<&TokenList>) -> fmt::Result {
        let Some(file) = file else { return Ok(()) };
        out.write_str(" file")?;
        self.write_text(out, file)
    }

    pub(crate) fn write_pdf_node(&self, out: &mut LimitedText, node: &PdfNode) -> fmt::Result {
        let command = match node {
            PdfNode::Literal(..) => PdfMode::Literal,
            PdfNode::ColorStack(..) => PdfMode::ColorStack,
            PdfNode::Matrix(_) => PdfMode::SetMatrix,
            PdfNode::Save => PdfMode::Save,
            PdfNode::Restore => PdfMode::Restore,
            PdfNode::Object(_) => PdfMode::RefObject,
            PdfNode::Form { .. } => PdfMode::RefForm,
            PdfNode::Image { .. } => PdfMode::RefImage,
            PdfNode::Annotation { .. } => PdfMode::Annotation,
            PdfNode::StartLink { .. } => PdfMode::StartLink,
            PdfNode::EndLink => PdfMode::EndLink,
            PdfNode::Destination { .. } => PdfMode::Destination,
            PdfNode::Thread { command, .. } | PdfNode::Marker(command) => *command,
            PdfNode::SnapY(_) => PdfMode::SnapY,
            PdfNode::SnapYComp(_) => PdfMode::SnapYComp,
        };
        self.write_command(out, command.name())?;
        match node {
            PdfNode::Literal(mode, late) => {
                if late.at_ship_out {
                    out.write_str(" shipout")?;
                }
                out.write_str(match mode {
                    LiteralMode::Here => "",
                    LiteralMode::Page => " page",
                    LiteralMode::Direct => " direct",
                })?;
                self.write_text(out, &late.text)
            }
            PdfNode::ColorStack(stack, action) => {
                write!(out, " {stack} ")?;
                let (word, text) = match action {
                    StackAction::Set(text) => ("set ", Some(text)),
                    StackAction::Push(text) => ("push ", Some(text)),
                    StackAction::Pop => ("pop", None),
                    StackAction::Current => ("current", None),
                };
                out.write_str(word)?;
                text.map_or(Ok(()), |text| self.write_text(out, text))
            }
            PdfNode::Matrix(text) => self.write_text(out, text),
            PdfNode::Form { size, .. } | PdfNode::Image { size, .. } => {
                out.write_str(&rule_sizes(*size))
            }
            PdfNode::Object(number) => match self.pdf.object(*number) {
                Some(object) => self.write_text(out, &object.text),
                None => Ok(()),
            },
            PdfNode::Annotation { size, entries } => {
                out.write_str(&rule_sizes(*size))?;
                self.write_text(out, entries)
            }
            PdfNode::StartLink {
                size,
                attributes,
                action,
            } => {
                out.write_str(&rule_sizes(*size))?;
                self.write_attributes(out, attributes)?;
                out.write_str(" action")?;
                self.write_action(out, action)
            }
            PdfNode::Destination { name, view } => {
                self.write_identifier(out, name)?;
                match view {
                    ViewKind::Xyz(None) => out.write_str(" xyz"),
                    ViewKind::Xyz(Some(zoom)) => write!(out, " xyz zoom{zoom}"),
                    ViewKind::Fit => out.write_str(" fit"),
                    ViewKind::FitH => out.write_str(" fith"),
                    ViewKind::FitV => out.write_str(" fitv"),
                    ViewKind::FitB => out.write_str(" fitb"),
                    ViewKind::FitBH => out.write_str(" fitbh"),
                    ViewKind::FitBV => out.write_str(" fitbv"),
                    ViewKind::FitR(size) => write!(out, " fitr{}", rule_sizes(*size)),
                }
            }
            PdfNode::Thread {
                size,
                attributes,
                thread,
                ..
            } => {
                out.write_str(&rule_sizes(*size))?;
                self.write_attributes(out, attributes)?;
                self.write_identifier(out, thread)
            }
            PdfNode::SnapY(glue) => write!(out, " {}", glue_text(*glue, "")),
            PdfNode::SnapYComp(ratio) => write!(out, " {ratio}"),
            PdfNode::Save | PdfNode::Restore | PdfNode::EndLink | PdfNode::Marker(_) => Ok(()),
        }
    }

    fn write_attributes(&self, out: &mut LimitedText, attributes: &TokenList) -> fmt::Result {
        if attributes.tokens().is_empty() {
            return Ok(());
        }
        out.write_str(" attr")?;
        self.write_text(out, attributes)
    }
}
