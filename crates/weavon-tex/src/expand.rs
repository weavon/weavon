use weavon_core::shared::md5_parts;

use crate::engine::{Cmd, Engine, Frame, Meaning, Run, Scanning};
use crate::error::Problem;
use crate::files::BYTES_PER_STEP;
use crate::mouth::{Encoding, Origin, TOKENS_LINE_END};
use crate::primitives::{Action, Expand, IntParam, Primitive};
use crate::scaled::roman;
use crate::store::Value;
use crate::text::escaped;
use crate::token::{Cat, Name, Spelling, Token};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    Input,
    Text,
}

impl Engine<'_> {
    pub(crate) fn is_expandable(&self, token: Token) -> bool {
        matches!(
            self.cmd(token),
            Cmd::Macro
                | Cmd::Undefined
                | Cmd::EndTemplate
                | Cmd::Primitive(Primitive::Expand(_) | Primitive::Test(_))
        )
    }

    pub(crate) fn next_expanded(&mut self) -> Run<Option<Token>> {
        loop {
            let Some(token) = self.fetch()? else {
                return Ok(None);
            };
            if !self.is_expandable(token) {
                return Ok(Some(token));
            }
            self.expand(token)?;
        }
    }

    pub(crate) fn expand(&mut self, token: Token) -> Run<()> {
        match self.meaning(token) {
            Meaning::Macro(code) => self.call_macro(token, code),
            Meaning::Cmd(Cmd::Primitive(Primitive::Expand(code))) => {
                self.nested(|engine| engine.run_expandable(token, code))
            }
            Meaning::Cmd(Cmd::Primitive(Primitive::Test(test))) => {
                self.nested(|engine| engine.run_conditional(test, false))
            }
            Meaning::Cmd(Cmd::EndTemplate) => self.back(Token::name(Name::END_CELL)),
            Meaning::Cmd(_) => self.report_token(Problem::UndefinedControlSequence, Some(token)),
        }
    }

    fn run_expandable(&mut self, token: Token, code: Expand) -> Run<()> {
        match code {
            Expand::ExpandAfter => self.expand_after(),
            Expand::NoExpand => match self.fetch_any()?.map(Token::plain) {
                Some(next) if self.is_expandable(next) => self.push_pending(next.frozen()),
                Some(next) => self.back(next),
                None => Ok(()),
            },
            Expand::CsName => {
                let base = self.scratch.len();
                self.scan_csname()?;
                self.push_csname(base)
            }
            Expand::String | Expand::Meaning => match self.fetch_any()? {
                Some(next) => self.push_spelling(code, next),
                None => Ok(()),
            },
            Expand::The | Expand::Unexpanded | Expand::Detokenize => {
                self.copy_text(code, Place::Input)
            }
            Expand::Number => {
                let number = self.scan_int()?;
                self.push_string(&number.to_string())
            }
            Expand::RomanNumeral => {
                let number = self.scan_int()?;
                self.push_roman(number)
            }
            Expand::JobName => {
                let name = self.config.job_name.clone();
                self.push_string(&name)
            }
            Expand::FontName | Expand::FontSize => {
                let font = self.scan_font()?;
                self.push_font_text(code, font)
            }
            Expand::Input => self.run_input(),
            Expand::EndInput => {
                if let Some(source) = self.top_source()? {
                    source.ended = true;
                }
                Ok(())
            }
            Expand::Unless => {
                let next = self.fetch()?;
                match next.map(|next| self.cmd(next)) {
                    Some(Cmd::Primitive(Primitive::Test(test))) if test.is_boolean() => {
                        self.run_conditional(test, true)
                    }
                    _ => {
                        self.report_token(Problem::BadUnless, next)?;
                        next.map_or(Ok(()), |next| self.back(next))
                    }
                }
            }
            Expand::ScanTokens => self.scan_tokens(),
            Expand::Expanded => {
                let list = self.scan_text(true)?;
                self.push_list(list)
            }
            Expand::StringCompare => {
                let left = self.scan_string()?;
                let right = self.scan_string()?;
                self.push_string(match left.cmp(&right) {
                    std::cmp::Ordering::Less => "-1",
                    std::cmp::Ordering::Equal => "0",
                    std::cmp::Ordering::Greater => "1",
                })
            }
            Expand::PatternMatch => self.run_match(),
            Expand::LastMatch => {
                let number = self.scan_int()?;
                self.write_last_match(number)
            }
            Expand::MdFiveSum => {
                let is_file = self.keyword("file")?;
                let text = self.scan_string()?;
                self.write_digest(text, is_file)
            }
            Expand::LeftMarginKern | Expand::RightMarginKern => {
                let register = self.scan_register()?;
                self.write_margin_kern(code, register)
            }
            Expand::EscapeString | Expand::EscapeName | Expand::EscapeHex | Expand::UnescapeHex => {
                let text = self.scan_string()?;
                self.push_escaped(code, text)
            }
            Expand::FileSize => {
                let name = self.scan_string()?;
                self.push_file_size(name)
            }
            Expand::CreationDate => {
                let date = self.creation_date();
                self.push_string(&date)
            }
            Expand::Revision => self.push_string(".6"),
            Expand::FileDump
            | Expand::FileDate
            | Expand::Banner
            | Expand::Primitive
            | Expand::ImageBounds
            | Expand::InsertHeight
            | Expand::ColorStackInit
            | Expand::PageReference
            | Expand::FormName
            | Expand::FontResource
            | Expand::FontObject
            | Expand::UniformDeviate
            | Expand::NormalDeviate => self.run_pdf_expandable(code),
            Expand::PdfTexRevision => self.push_string("29"),
            Expand::Else | Expand::Or | Expand::Fi => self.end_branch(token, code),
            Expand::TopMarks
            | Expand::FirstMarks
            | Expand::BotMarks
            | Expand::SplitFirstMarks
            | Expand::SplitBotMarks => {
                let class = self.scan_register()?;
                self.push_list(self.mark_text(code, class))
            }
            Expand::TopMark
            | Expand::FirstMark
            | Expand::BotMark
            | Expand::SplitFirstMark
            | Expand::SplitBotMark => self.push_list(self.mark_text(code, 0)),
        }
    }

    fn fetch_any(&mut self) -> Run<Option<Token>> {
        let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
        let next = self.fetch()?;
        self.scanning = outer;
        Ok(next)
    }

    fn push_spelling(&mut self, code: Expand, token: Token) -> Run<()> {
        if code == Expand::Meaning {
            let mut text = self.empty_text();
            self.write_meaning(&mut text, token)?;
            return self.push_string(&text.into_string());
        }
        let mut text = String::new();
        if let Some(name) = token.as_name() {
            let _ = self.write_name(&mut text, name);
        } else if let Some((ch, _)) = token.as_char() {
            text.push(ch);
        }
        self.push_string(&text)
    }

    fn push_roman(&mut self, number: i32) -> Run<()> {
        let base = self.scratch.len();
        for digit in roman(number) {
            self.charge(1)?;
            self.push_scratch(Token::other(digit))?;
        }
        let list = self.take_scratch(base)?;
        self.push_list(list)
    }

    fn push_escaped(&mut self, code: Expand, text: String) -> Run<()> {
        let bytes = self.config.encoding.to_file_bytes(text);
        self.charge(bytes.len())?;
        self.push_string(&escaped(code, &bytes))
    }

    /// Gives no text for a file that does not exist.
    fn push_file_size(&mut self, name: String) -> Run<()> {
        let name = self.config.encoding.to_host_text(name);
        let size = self.open_file(&name)?.map(|source| source.size());
        self.push_string(&size.map(|size| size.to_string()).unwrap_or_default())
    }

    fn expand_after(&mut self) -> Run<()> {
        let base = self.scratch.len();
        loop {
            if let Some(first) = self.fetch()? {
                self.push_scratch(first)?;
            }
            let Some(second) = self.fetch()? else { break };
            match self.cmd(second) {
                Cmd::Primitive(Primitive::Expand(Expand::ExpandAfter)) => continue,
                _ if self.is_expandable(second) => self.expand(second)?,
                _ => self.back(second)?,
            }
            break;
        }
        while self.scratch.len() > base
            && let Some(token) = self.scratch.pop()
        {
            self.back(token)?;
        }
        Ok(())
    }

    pub(crate) fn scan_csname(&mut self) -> Run<()> {
        self.in_csname += 1;
        loop {
            let next = self.next_expanded()?;
            match next {
                Some(token) if token.as_char().is_some() => self.push_scratch(token)?,
                Some(token)
                    if self.cmd(token) == Cmd::Primitive(Primitive::Action(Action::EndCsName)) =>
                {
                    break;
                }
                _ => {
                    self.report_token(Problem::MissingEndCsName, next)?;
                    if let Some(token) = next {
                        self.back(token)?;
                    }
                    break;
                }
            }
        }
        self.in_csname -= 1;
        Ok(())
    }

    /// Puts the control sequence with the name after `base` before the input. A
    /// name that has no meaning gets the meaning of `\relax`.
    fn push_csname(&mut self, base: usize) -> Run<()> {
        let text = self.take_text(base);
        let name = self.names.intern(&text)?;
        if matches!(self.cmd(Token::name(name)), Cmd::Undefined) {
            let relax = Cmd::Primitive(Primitive::Action(Action::Relax));
            self.define(name, relax, false)?;
        }
        self.back(Token::name(name))
    }

    pub(crate) fn take_text(&mut self, base: usize) -> String {
        self.scratch
            .drain(base..)
            .filter_map(|token| token.as_char())
            .map(|(ch, _)| ch)
            .collect()
    }

    pub(crate) fn copy_text(&mut self, code: Expand, place: Place) -> Run<()> {
        let mut text = String::new();
        match code {
            Expand::The => match self.scan_the()? {
                Value::Toks(list) => {
                    if place == Place::Input {
                        return self.push_list(list);
                    }
                    self.charge(list.tokens().len())?;
                    return list
                        .tokens()
                        .iter()
                        .try_for_each(|token| self.push_scratch(*token));
                }
                Value::Font(font) => {
                    let token = Token::name(self.fonts[font as usize].identifier);
                    return match place {
                        Place::Input => self.back(token),
                        Place::Text => self.push_scratch(token),
                    };
                }
                value => self.write_value(&mut text, &value),
            },
            Expand::Unexpanded if place == Place::Text => {
                return self.scan_text_to_scratch(false);
            }
            Expand::Unexpanded => {
                let list = self.scan_text(false)?;
                return self.push_list(list);
            }
            _ => {
                let list = self.scan_text(false)?;
                text = self.text_of(list.tokens())?;
            }
        }
        if place == Place::Input {
            return self.push_string(&text);
        }
        self.charge(text.len())?;
        text.chars()
            .try_for_each(|ch| self.push_scratch(Token::of_text(ch)))
    }

    pub(crate) fn scan_string(&mut self) -> Run<String> {
        let list = self.scan_text(true)?;
        self.text_of(list.tokens())
    }

    /// Runs `\pdfmdfivesum`. A file that does not exist has no digest.
    fn write_digest(&mut self, text: String, is_file: bool) -> Run<()> {
        let bytes = if is_file {
            let name = self.config.encoding.to_host_text(text);
            match self.open_file(&name)? {
                Some(source) => source.into_text(),
                None => return Ok(()),
            }
        } else {
            self.config.encoding.to_file_bytes(text).into()
        };
        self.charge(bytes.len() / BYTES_PER_STEP)?;
        let digest = md5_parts(&[&bytes]);
        let digits: String = digest.iter().map(|byte| format!("{byte:02X}")).collect();
        self.push_string(&digits)
    }

    fn scan_tokens(&mut self) -> Run<()> {
        let list = self.scan_text(false)?;
        let text = self.text_of(list.tokens())?;
        self.charge(text.len())?;
        let mut bytes = Vec::with_capacity(text.len());
        let newline = self.char_param(IntParam::NewLineChar);
        for (index, line) in text.split(|ch| Some(ch) == newline).enumerate() {
            if index > 0 {
                bytes.push(TOKENS_LINE_END);
            }
            bytes.extend_from_slice(line.as_bytes());
        }
        let source = self.source("", Origin::Tokens, bytes.into(), Encoding::Utf8)?;
        self.push_frame(Frame::Source(Box::new(source)))
    }

    pub(crate) fn char_of(&self, token: Token) -> Option<char> {
        let Some(name) = token.as_name() else {
            return token.as_char().map(|(ch, _)| ch);
        };
        match self.spelling(name) {
            Spelling::Active(ch) => Some(*ch),
            Spelling::Control(text) => {
                let mut chars = text.chars();
                chars.next().filter(|_| chars.next().is_none())
            }
            Spelling::Hidden(_) => None,
        }
    }

    /// Reads an operand of `\if` or `\ifcat`. A control sequence that is not a
    /// character gives `None`.
    pub(crate) fn next_character(&mut self) -> Run<Option<(char, Cat)>> {
        let Some(token) = self.next_expanded()? else {
            return Ok(None);
        };
        if token.is_frozen() {
            return Ok(match token.as_name().map(|name| self.spelling(name)) {
                Some(Spelling::Active(ch)) => Some((*ch, Cat::Active)),
                _ => None,
            });
        }
        Ok(match self.cmd(token) {
            Cmd::Char(ch, cat) => Some((ch, cat)),
            _ => None,
        })
    }
}
