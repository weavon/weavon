use std::fmt::{self, Write};

use crate::engine::{Cmd, Engine, Meaning, Run};
use crate::error::{ClippedDetail, Halt, Limit, Problem};
use crate::primitives::{Expand, IntParam, Primitive};
use crate::scaled::write_scaled;
use crate::store::{Glues, Kind, Lists, Scalars, Value, Var};
use crate::token::{Cat, Macro, Name, Op, Spelling, Token};

#[derive(Debug)]
pub(crate) struct LimitedText {
    text: String,
    size: usize,
    limit: Limit,
}

impl LimitedText {
    pub(crate) fn into_string(self) -> String {
        self.text
    }
}

impl Write for LimitedText {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if text.len() > self.size - self.text.len() {
            return Err(fmt::Error);
        }
        self.text.push_str(text);
        Ok(())
    }
}

struct Printed<'a, W> {
    out: &'a mut W,
    newline: Option<char>,
}

impl<W: Write> Write for Printed<'_, W> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.chars().try_for_each(|ch| self.write_char(ch))
    }

    fn write_char(&mut self, ch: char) -> fmt::Result {
        if Some(ch) == self.newline {
            self.out.write_char('\n')
        } else if ch.is_ascii_control() {
            write!(self.out, "^^{}", char::from(ch as u8 ^ 0x40))
        } else {
            self.out.write_char(ch)
        }
    }
}

impl Engine<'_> {
    pub(crate) fn write_command(&self, out: &mut impl Write, name: &str) -> fmt::Result {
        if let Some(escape) = self.char_param(IntParam::EscapeChar) {
            out.write_char(escape)?;
        }
        out.write_str(name)
    }

    pub(crate) fn write_name(&self, out: &mut impl Write, name: Name) -> fmt::Result {
        match self.spelling(name) {
            Spelling::Active(ch) => out.write_char(*ch),
            Spelling::Control(text) if text.is_empty() => {
                self.write_command(out, "csname")?;
                self.write_command(out, "endcsname")
            }
            Spelling::Control(text) | Spelling::Hidden(text) => self.write_command(out, text),
        }
    }

    /// Writes a token as TeX shows it in a token list. A space follows each name,
    /// but not a name of one character that is not a letter.
    pub(crate) fn write_token(&self, out: &mut impl Write, token: Token) -> fmt::Result {
        let Some(name) = token.as_name() else {
            if let Some((ch, cat)) = token.as_char() {
                out.write_char(ch)?;
                if cat == Cat::Parameter {
                    out.write_char(ch)?;
                }
            }
            return Ok(());
        };
        self.write_name(out, name)?;
        match self.spelling(name) {
            Spelling::Active(_) => Ok(()),
            Spelling::Control(text) if self.is_symbol(text) => Ok(()),
            Spelling::Control(_) | Spelling::Hidden(_) => out.write_char(' '),
        }
    }

    fn is_symbol(&self, text: &str) -> bool {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(ch), None) => self.vars.cat(ch) != Cat::Letter,
            _ => false,
        }
    }

    pub(crate) fn empty_text(&self) -> LimitedText {
        LimitedText {
            text: String::new(),
            size: self.config.limits.pending_tokens.saturating_sub(1),
            limit: Limit::PendingTokens,
        }
    }

    pub(crate) fn empty_output(&self) -> LimitedText {
        let text = self.empty_text();
        let limits = self.config.limits;
        let size = limits.output_bytes.saturating_sub(self.output_bytes);
        if size > text.size {
            return text;
        }
        LimitedText {
            size,
            limit: Limit::OutputBytes,
            ..text
        }
    }

    pub(crate) fn write_paid(
        &mut self,
        out: &mut LimitedText,
        write: impl FnOnce(&Self, &mut LimitedText) -> fmt::Result,
    ) -> Run<()> {
        let start = out.text.len();
        let written = write(self, out);
        self.charge(out.text.len() - start)?;
        written.map_err(|_| Halt::Limit(out.limit))
    }

    pub(crate) fn write_tokens(&mut self, out: &mut LimitedText, tokens: &[Token]) -> Run<()> {
        tokens.iter().try_for_each(|token| {
            self.write_paid(out, |engine, out| engine.write_token(out, *token))
        })
    }

    pub(crate) fn text_of(&mut self, tokens: &[Token]) -> Run<String> {
        let mut text = self.empty_text();
        self.write_tokens(&mut text, tokens)?;
        Ok(text.into_string())
    }

    pub(crate) fn output_text(&mut self, tokens: &[Token]) -> Run<String> {
        let newline = self.char_param(IntParam::NewLineChar);
        let mut text = self.empty_output();
        for token in tokens {
            self.write_paid(&mut text, |engine, out| {
                engine.write_token(&mut Printed { out, newline }, *token)
            })?;
        }
        Ok(text.into_string())
    }

    pub(crate) fn report_message(&mut self, tokens: &[Token]) -> Run<()> {
        let mut detail = ClippedDetail::new();
        let mut out = Printed {
            out: &mut detail,
            newline: self.char_param(IntParam::NewLineChar),
        };
        let _ = tokens
            .iter()
            .try_for_each(|token| self.write_token(&mut out, *token));
        self.add_diagnostic(Problem::ErrorMessage, detail)
    }

    fn write_macro(&mut self, out: &mut LimitedText, code: &Macro) -> Run<()> {
        self.write_paid(out, |engine, out| {
            for (set, word) in [
                (code.prefixes.protected, "protected"),
                (code.prefixes.long, "long"),
                (code.prefixes.outer, "outer"),
            ] {
                if set {
                    engine.write_command(out, word)?;
                }
            }
            if code.prefixes != Default::default() {
                out.write_char(' ')?;
            }
            out.write_str("macro:")
        })?;
        let mut parameter = 0;
        let mut sign = '#';
        for (index, word) in code.code.iter().enumerate() {
            self.write_paid(out, |engine, out| {
                if index == code.replacement_start {
                    out.write_str("->")?;
                }
                match word.op() {
                    Op::Token(token) => engine.write_token(out, token),
                    Op::Argument(number) => write!(out, "{sign}{}", number + 1),
                    Op::Undelimited | Op::Delimited(_) => {
                        parameter += 1;
                        write!(out, "{sign}{parameter}")
                    }
                    Op::Sign(ch) => {
                        sign = ch;
                        Ok(())
                    }
                }
            })?;
        }
        if code.replacement_start == code.code.len() {
            self.write_paid(out, |_, out| out.write_str("->"))?;
        }
        Ok(())
    }

    pub(crate) fn write_meaning(&mut self, out: &mut LimitedText, token: Token) -> Run<()> {
        match self.meaning(token) {
            Meaning::Macro(code) => self.write_macro(out, &code),
            Meaning::Cmd(Cmd::Primitive(Primitive::Expand(
                mark @ (Expand::TopMark
                | Expand::FirstMark
                | Expand::BotMark
                | Expand::SplitFirstMark
                | Expand::SplitBotMark),
            ))) => {
                self.write_paid(out, |engine, out| {
                    engine.write_command(out, mark.name())?;
                    out.write_char(':')
                })?;
                let text = self.mark_text(mark, 0);
                self.write_tokens(out, text.tokens())
            }
            Meaning::Cmd(cmd) => self.write_paid(out, |engine, out| engine.write_cmd(out, cmd)),
        }
    }

    fn write_cmd(&self, out: &mut impl Write, cmd: Cmd) -> fmt::Result {
        match cmd {
            Cmd::Undefined | Cmd::Macro => out.write_str("undefined"),
            Cmd::Frozen => self.write_command(out, "relax"),
            Cmd::Char(ch, cat) => {
                out.write_str(match cat {
                    Cat::BeginGroup => "begin-group character ",
                    Cat::EndGroup => "end-group character ",
                    Cat::MathShift => "math shift character ",
                    Cat::AlignmentTab => "alignment tab character ",
                    Cat::Parameter => "macro parameter character ",
                    Cat::Superscript => "superscript character ",
                    Cat::Subscript => "subscript character ",
                    Cat::Space => "blank space ",
                    Cat::Letter => "the letter ",
                    _ => "the character ",
                })?;
                out.write_char(ch)
            }
            Cmd::Primitive(primitive) => self.write_command(out, primitive.name()),
            Cmd::EndTemplate => {
                self.write_command(out, "outer ")?;
                out.write_str("endtemplate")
            }
            Cmd::EndCell => out.write_str("end of alignment template"),
            Cmd::CharDef(ch) => {
                self.write_command(out, "char")?;
                write!(out, "\"{:X}", ch as u32)
            }
            Cmd::MathCharDef(code) => {
                self.write_command(out, "mathchar")?;
                write!(out, "\"{code:X}")
            }
            Cmd::Var(var) => {
                let (name, index) = match var {
                    Var::Scalar(Scalars::Dimen, index) => ("dimen", index),
                    Var::Scalar(_, index) => ("count", index),
                    Var::Glue(Glues::MuSkip, index) => ("muskip", index),
                    Var::Glue(_, index) => ("skip", index),
                    Var::Toks(Lists::Param | Lists::Toks, index) => ("toks", index),
                };
                self.write_command(out, name)?;
                write!(out, "{index}")
            }
            Cmd::Font(font) => {
                out.write_str("select font ")?;
                self.write_font_name(out, font)
            }
        }
    }

    pub(crate) fn write_value(&self, out: &mut String, value: &Value) {
        match value {
            Value::Int(number) => {
                let _ = write!(out, "{number}");
            }
            Value::Dimen(size) => write_scaled(out, *size, "pt"),
            Value::Glue(glue) => glue.write(out, "pt"),
            Value::MuGlue(glue) => glue.write(out, "mu"),
            Value::Toks(_) | Value::Font(_) => {}
        }
    }
}

impl Value {
    pub(crate) fn kind(&self) -> Kind {
        match self {
            Value::Int(_) => Kind::Int,
            Value::Dimen(_) => Kind::Dimen,
            Value::Glue(_) => Kind::Glue,
            Value::MuGlue(_) => Kind::MuGlue,
            Value::Toks(_) | Value::Font(_) => Kind::Toks,
        }
    }
}

/// The text of `\\pdfescapestring` and of the similar commands, as the pdfTeX
/// manual defines them.
pub(crate) fn escaped(command: Expand, bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    if command == Expand::UnescapeHex {
        let mut high = None;
        let digits = bytes
            .iter()
            .filter_map(|byte| char::from(*byte).to_digit(16));
        for digit in digits.map(|digit| digit as u8) {
            match high.take() {
                Some(high) => text.push(char::from(high << 4 | digit)),
                None => high = Some(digit),
            }
        }
        text.extend(high.map(|high| char::from(high << 4)));
        return text;
    }
    for byte in bytes {
        let is_visible = byte.is_ascii_graphic();
        text += &match command {
            Expand::EscapeHex => format!("{byte:02X}"),
            Expand::EscapeString if !is_visible => format!("\\{byte:03o}"),
            Expand::EscapeString if b"()\\".contains(byte) => format!("\\{}", char::from(*byte)),
            Expand::EscapeName if *byte == 0 => continue,
            Expand::EscapeName if !is_visible || b"#%()/<>[]{}".contains(byte) => {
                format!("#{byte:02X}")
            }
            _ => char::from(*byte).to_string(),
        };
    }
    text
}
