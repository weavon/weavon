use std::fmt::Write;

use crate::engine::{Cmd, Engine, Meaning, Run};
use crate::primitives::{Expand, IntParam, Primitive};
use crate::scaled::write_scaled;
use crate::store::{Glues, Kind, Lists, Scalars, Value, Var};
use crate::token::{Cat, Macro, Name, Op, Spelling, Token};

impl Engine<'_> {
    pub(crate) fn write_escape(&self, out: &mut String) {
        out.extend(self.char_param(IntParam::EscapeChar));
    }

    pub(crate) fn write_name(&self, out: &mut String, name: Name) {
        match self.spelling(name) {
            Spelling::Active(ch) => out.push(*ch),
            Spelling::Control(text) if text.is_empty() => {
                self.write_escape(out);
                out.push_str("csname");
                self.write_escape(out);
                out.push_str("endcsname");
            }
            Spelling::Control(text) => {
                self.write_escape(out);
                out.push_str(text);
            }
        }
    }

    /// Writes a token as TeX shows it in a token list. A space follows each name,
    /// but not a name of one character that is not a letter.
    pub(crate) fn write_token(&self, out: &mut String, token: Token) {
        let Some(name) = token.as_name() else {
            if let Some((ch, cat)) = token.as_char() {
                out.push(ch);
                if cat == Cat::Parameter {
                    out.push(ch);
                }
            }
            return;
        };
        self.write_name(out, name);
        if let Spelling::Control(text) = self.spelling(name) {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(ch), None) if self.vars.cat(ch) != Cat::Letter => {}
                _ => out.push(' '),
            }
        }
    }

    pub(crate) fn write_tokens(&mut self, out: &mut String, tokens: &[Token]) -> Run<()> {
        for token in tokens {
            let start = out.len();
            self.write_token(out, *token);
            self.check_pending(out.len())?;
            self.charge(out.len() - start)?;
        }
        Ok(())
    }

    fn write_macro(&self, out: &mut String, code: &Macro) -> Run<()> {
        for (set, word) in [
            (code.prefixes.protected, "protected"),
            (code.prefixes.long, "long"),
            (code.prefixes.outer, "outer"),
        ] {
            if set {
                self.write_escape(out);
                out.push_str(word);
            }
        }
        if code.prefixes != Default::default() {
            out.push(' ');
        }
        out.push_str("macro:");
        let mut parameter = 0;
        let mut sign = '#';
        for (index, word) in code.code.iter().enumerate() {
            if index == code.replacement_start {
                out.push_str("->");
            }
            match word.op() {
                Op::Token(token) => self.write_token(out, token),
                Op::Argument(number) => {
                    let _ = write!(out, "{sign}{}", number + 1);
                }
                Op::Undelimited | Op::Delimited(_) => {
                    parameter += 1;
                    let _ = write!(out, "{sign}{parameter}");
                }
                Op::Sign(ch) => sign = ch,
            }
            self.check_pending(out.len())?;
        }
        if code.replacement_start == code.code.len() {
            out.push_str("->");
        }
        Ok(())
    }

    pub(crate) fn write_meaning(&mut self, out: &mut String, token: Token) -> Run<()> {
        let cmd = match self.meaning(token) {
            Meaning::Macro(code) => {
                self.charge(code.code.len())?;
                return self.write_macro(out, &code);
            }
            Meaning::Cmd(cmd) => cmd,
        };
        match cmd {
            Cmd::Undefined | Cmd::Macro => out.push_str("undefined"),
            Cmd::Frozen => {
                self.write_escape(out);
                out.push_str("relax");
            }
            Cmd::Char(ch, cat) => {
                out.push_str(match cat {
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
                });
                out.push(ch);
            }
            Cmd::Primitive(primitive) => {
                self.write_escape(out);
                out.push_str(primitive.name());
                // The text of the mark follows the colon, and the engine has
                // no marks.
                if let Primitive::Expand(
                    Expand::TopMark
                    | Expand::FirstMark
                    | Expand::BotMark
                    | Expand::SplitFirstMark
                    | Expand::SplitBotMark,
                ) = primitive
                {
                    out.push(':');
                }
            }
            Cmd::CharDef(ch) => {
                self.write_escape(out);
                let _ = write!(out, "char\"{:X}", ch as u32);
            }
            Cmd::MathCharDef(code) => {
                self.write_escape(out);
                let _ = write!(out, "mathchar\"{code:X}");
            }
            Cmd::Var(var) => {
                self.write_escape(out);
                let (name, index) = match var {
                    Var::Scalar(Scalars::Dimen, index) => ("dimen", index),
                    Var::Scalar(_, index) => ("count", index),
                    Var::Glue(Glues::MuSkip, index) => ("muskip", index),
                    Var::Glue(_, index) => ("skip", index),
                    Var::Toks(Lists::Param | Lists::Toks, index) => ("toks", index),
                };
                let _ = write!(out, "{name}{index}");
            }
            Cmd::Font(font) => {
                out.push_str("select font ");
                self.write_font_name(out, font);
            }
        }
        Ok(())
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
